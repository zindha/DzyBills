//! GSTR-2A/2B purchase-register reconciliation.

use core::fmt::Write as _;
use std::collections::HashMap;

use dzybills_domain::{
    BusinessDate, GstReturnError, Gstr2DocumentKind, Gstr2Statement, Money, gst_period,
};
use sqlx::Row;

use super::{Database, StorageError};

/// The match result for one purchase or portal document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gstr2MatchStatus {
    /// The supplier GSTIN, invoice number, taxable value and tax all agree.
    Matched,
    /// The invoice exists on both sides but a monetary value differs.
    AmountMismatch,
    /// The portal has an invoice that is absent from the purchase register.
    MissingInBooks,
    /// The purchase register has an invoice that is absent from the portal.
    MissingInPortal,
    /// The local bill has no supplier GSTIN, so it cannot be matched.
    GstinMissing,
    /// A supplier credit/debit note; the register has no purchase-note table.
    PortalNote,
}

impl Gstr2MatchStatus {
    /// Returns the label shown in the UI and CSV.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Matched => "Matched",
            Self::AmountMismatch => "Mismatch",
            Self::MissingInBooks => "Missing in books",
            Self::MissingInPortal => "Missing in portal",
            Self::GstinMissing => "Supplier GSTIN missing",
            Self::PortalNote => "Portal note",
        }
    }
}

/// One reconciliation row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2ReconcileRow {
    /// The document kind.
    pub kind: Gstr2DocumentKind,
    /// The match result.
    pub status: Gstr2MatchStatus,
    /// The supplier GSTIN, empty when the local bill has none.
    pub supplier_gstin: String,
    /// The supplier name.
    pub supplier_name: String,
    /// The invoice or note number.
    pub invoice_number: String,
    /// The invoice or note date in `YYYY-MM-DD` form.
    pub invoice_date: String,
    /// The purchase-register taxable value.
    pub book_taxable: Money,
    /// The purchase-register input CGST.
    pub book_cgst: Money,
    /// The purchase-register input SGST.
    pub book_sgst: Money,
    /// The purchase-register input IGST.
    pub book_igst: Money,
    /// The purchase-register invoice value including tax.
    pub book_total: Money,
    /// The portal taxable value.
    pub portal_taxable: Money,
    /// The portal input CGST.
    pub portal_cgst: Money,
    /// The portal input SGST.
    pub portal_sgst: Money,
    /// The portal input IGST.
    pub portal_igst: Money,
    /// The portal invoice or note value including tax.
    pub portal_total: Money,
    /// Whether the portal marks ITC as available.
    pub itc_available: bool,
    /// Whether the portal marks reverse charge.
    pub reverse_charge: bool,
    /// Mismatch fields or the portal's ITC reason.
    pub note: String,
}

impl Gstr2ReconcileRow {
    /// The signed difference between portal and book invoice values.
    #[must_use]
    pub fn difference(&self) -> Money {
        Money::from_paise(self.portal_total.paise() - self.book_total.paise())
    }

    /// Whether ITC should be held for review.
    #[must_use]
    pub fn itc_blocked(&self) -> bool {
        match self.status {
            Gstr2MatchStatus::MissingInPortal | Gstr2MatchStatus::GstinMissing => false,
            Gstr2MatchStatus::Matched => !self.itc_available || self.reverse_charge,
            Gstr2MatchStatus::AmountMismatch
            | Gstr2MatchStatus::MissingInBooks
            | Gstr2MatchStatus::PortalNote => true,
        }
    }
}

/// Counts and totals for a reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2Summary {
    /// Fully matched invoices.
    pub matched: usize,
    /// Matched invoice numbers with a value difference.
    pub mismatched: usize,
    /// Portal invoices absent from the purchase register.
    pub missing_in_books: usize,
    /// Purchase-register invoices absent from the portal.
    pub missing_in_portal: usize,
    /// Local bills with no supplier GSTIN.
    pub gstin_missing: usize,
    /// Supplier notes shown separately.
    pub notes: usize,
    /// Portal documents whose ITC needs review.
    pub itc_blocked: usize,
    /// Purchase-register taxable value.
    pub book_taxable: Money,
    /// Purchase-register input CGST.
    pub book_cgst: Money,
    /// Purchase-register input SGST.
    pub book_sgst: Money,
    /// Purchase-register input IGST.
    pub book_igst: Money,
    /// Portal taxable value.
    pub portal_taxable: Money,
    /// Portal input CGST.
    pub portal_cgst: Money,
    /// Portal input SGST.
    pub portal_sgst: Money,
    /// Portal input IGST.
    pub portal_igst: Money,
}

/// A reconciliation of one GSTR-2A/2B statement against the purchase register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2Reconciliation {
    /// The statement kind, `GSTR-2A` or `GSTR-2B`.
    pub source: String,
    /// The first date covered, in `YYYY-MM-DD` form.
    pub from: String,
    /// The last date covered, in `YYYY-MM-DD` form.
    pub to: String,
    /// The return period in `MMYYYY` form.
    pub period: String,
    /// The statement recipient GSTIN.
    pub gstin: Option<String>,
    /// Counts and totals.
    pub summary: Gstr2Summary,
    /// One row per matched, unmatched or note document.
    pub rows: Vec<Gstr2ReconcileRow>,
}

impl Database {
    /// Reconciles one imported GSTR-2A/2B statement against posted purchase bills.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Gstr2PeriodMismatch`] for a different month,
    /// [`StorageError::Gstr2GstinMismatch`] for another recipient, or a database
    /// error.
    #[expect(
        clippy::too_many_lines,
        reason = "matching, cross-period filtering, rows and summary share one pass"
    )]
    pub async fn gstr2_reconciliation(
        &self,
        from: BusinessDate,
        to: BusinessDate,
        statement: &Gstr2Statement,
    ) -> Result<Gstr2Reconciliation, StorageError> {
        if gst_period(from) != gst_period(to) {
            return Err(GstReturnError::PeriodRange.into());
        }
        let period = gst_period(from);
        if statement
            .period
            .as_deref()
            .is_some_and(|value| value != period)
        {
            return Err(StorageError::Gstr2PeriodMismatch);
        }
        let context = self.branch_context().await?;
        let branch_gstin: Option<String> =
            sqlx::query_scalar("SELECT gstin FROM branches WHERE id = ?")
                .bind(&context.branch_id)
                .fetch_one(&self.pool)
                .await?;
        let branch_gstin = branch_gstin
            .map(|value| value.trim().to_uppercase())
            .filter(|value| !value.is_empty());
        if let (Some(branch), Some(statement_gstin)) = (&branch_gstin, &statement.gstin)
            && !statement_gstin.eq_ignore_ascii_case(branch)
        {
            return Err(StorageError::Gstr2GstinMismatch);
        }

        let rows = sqlx::query(
            "SELECT b.id, b.invoice_number, b.invoice_date, b.supplier_gstin,
                    s.name AS supplier_name, b.grand_total_paise,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM purchase_bills b
             JOIN suppliers s ON s.id = b.supplier_id
             JOIN purchase_bill_lines l ON l.purchase_bill_id = b.id
             WHERE b.branch_id = ?
             GROUP BY b.id
             ORDER BY b.invoice_date, b.created_at, b.id",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        let mut local = Vec::with_capacity(rows.len());
        for row in &rows {
            let supplier_gstin: Option<String> = row.try_get("supplier_gstin")?;
            local.push(LocalInvoice {
                supplier_gstin: supplier_gstin.unwrap_or_default().trim().to_uppercase(),
                supplier_name: row.try_get("supplier_name")?,
                invoice_number: row.try_get("invoice_number")?,
                invoice_date: row.try_get("invoice_date")?,
                taxable: Money::from_paise(row.try_get("taxable")?),
                cgst: Money::from_paise(row.try_get("cgst")?),
                sgst: Money::from_paise(row.try_get("sgst")?),
                igst: Money::from_paise(row.try_get("igst")?),
                total: Money::from_paise(row.try_get("grand_total_paise")?),
                in_period: {
                    let invoice_date: String = row.try_get("invoice_date")?;
                    invoice_date.as_str() >= from.to_iso().as_str()
                        && invoice_date.as_str() <= to.to_iso().as_str()
                },
            });
        }

        let mut by_key = HashMap::<String, Vec<usize>>::new();
        for (index, invoice) in local.iter().enumerate() {
            if invoice.supplier_gstin.is_empty() {
                continue;
            }
            by_key
                .entry(match_key(&invoice.supplier_gstin, &invoice.invoice_number))
                .or_default()
                .push(index);
        }
        let mut used = vec![false; local.len()];
        let mut out = Vec::new();
        for portal in &statement.invoices {
            let portal_total = portal.invoice_value;
            if matches!(
                portal.kind,
                Gstr2DocumentKind::CreditNote | Gstr2DocumentKind::DebitNote
            ) {
                out.push(Gstr2ReconcileRow {
                    kind: portal.kind,
                    status: Gstr2MatchStatus::PortalNote,
                    supplier_gstin: portal.supplier_gstin.clone(),
                    supplier_name: portal.supplier_name.clone(),
                    invoice_number: portal.invoice_number.clone(),
                    invoice_date: portal.invoice_date.clone(),
                    book_taxable: Money::ZERO,
                    book_cgst: Money::ZERO,
                    book_sgst: Money::ZERO,
                    book_igst: Money::ZERO,
                    book_total: Money::ZERO,
                    portal_taxable: portal.taxable,
                    portal_cgst: portal.cgst,
                    portal_sgst: portal.sgst,
                    portal_igst: portal.igst,
                    portal_total,
                    itc_available: portal.itc_available,
                    reverse_charge: portal.reverse_charge,
                    note: portal.reason.clone(),
                });
                continue;
            }
            let key = match_key(&portal.supplier_gstin, &portal.invoice_number);
            let matched_index = by_key
                .get(&key)
                .and_then(|indices| indices.iter().copied().find(|index| !used[*index]));
            let Some(index) = matched_index else {
                out.push(portal_only_row(portal, portal_total));
                continue;
            };
            used[index] = true;
            let book = &local[index];
            let mut mismatch = Vec::new();
            if book.taxable != portal.taxable {
                mismatch.push("taxable");
            }
            if book.cgst != portal.cgst {
                mismatch.push("CGST");
            }
            if book.sgst != portal.sgst {
                mismatch.push("SGST");
            }
            if book.igst != portal.igst {
                mismatch.push("IGST");
            }
            if book.total != portal_total {
                mismatch.push("invoice value");
            }
            if portal.cess != Money::ZERO {
                mismatch.push("cess");
            }
            let mut note_parts = Vec::new();
            if !mismatch.is_empty() {
                note_parts.push(format!("Differs: {}", mismatch.join(", ")));
            }
            if !book.in_period {
                note_parts.push("Booked outside selected period".to_owned());
            }
            if portal.reverse_charge {
                note_parts.push("Reverse charge".to_owned());
            }
            if !portal.reason.is_empty() {
                note_parts.push(portal.reason.clone());
            }
            out.push(Gstr2ReconcileRow {
                kind: portal.kind,
                status: if mismatch.is_empty() {
                    Gstr2MatchStatus::Matched
                } else {
                    Gstr2MatchStatus::AmountMismatch
                },
                supplier_gstin: book.supplier_gstin.clone(),
                supplier_name: book.supplier_name.clone(),
                invoice_number: book.invoice_number.clone(),
                invoice_date: book.invoice_date.clone(),
                book_taxable: book.taxable,
                book_cgst: book.cgst,
                book_sgst: book.sgst,
                book_igst: book.igst,
                book_total: book.total,
                portal_taxable: portal.taxable,
                portal_cgst: portal.cgst,
                portal_sgst: portal.sgst,
                portal_igst: portal.igst,
                portal_total,
                itc_available: portal.itc_available,
                reverse_charge: portal.reverse_charge,
                note: note_parts.join(" · "),
            });
        }
        for (index, book) in local.iter().enumerate() {
            if used[index] || !book.in_period {
                continue;
            }
            let status = if book.supplier_gstin.is_empty() {
                Gstr2MatchStatus::GstinMissing
            } else {
                Gstr2MatchStatus::MissingInPortal
            };
            out.push(Gstr2ReconcileRow {
                kind: Gstr2DocumentKind::Invoice,
                status,
                supplier_gstin: book.supplier_gstin.clone(),
                supplier_name: book.supplier_name.clone(),
                invoice_number: book.invoice_number.clone(),
                invoice_date: book.invoice_date.clone(),
                book_taxable: book.taxable,
                book_cgst: book.cgst,
                book_sgst: book.sgst,
                book_igst: book.igst,
                book_total: book.total,
                portal_taxable: Money::ZERO,
                portal_cgst: Money::ZERO,
                portal_sgst: Money::ZERO,
                portal_igst: Money::ZERO,
                portal_total: Money::ZERO,
                itc_available: false,
                reverse_charge: false,
                note: if status == Gstr2MatchStatus::GstinMissing {
                    "Add the supplier GSTIN to reconcile this bill.".to_owned()
                } else {
                    "Not present in the portal statement.".to_owned()
                },
            });
        }

        Ok(Gstr2Reconciliation {
            source: statement.source.clone(),
            from: from.to_iso(),
            to: to.to_iso(),
            period: period.clone(),
            gstin: statement.gstin.clone(),
            summary: summarize(&out, statement),
            rows: out,
        })
    }
}

struct LocalInvoice {
    supplier_gstin: String,
    supplier_name: String,
    invoice_number: String,
    invoice_date: String,
    taxable: Money,
    cgst: Money,
    sgst: Money,
    igst: Money,
    total: Money,
    in_period: bool,
}

fn match_key(gstin: &str, invoice_number: &str) -> String {
    format!(
        "{}|{}",
        gstin.trim().to_uppercase(),
        invoice_number.trim().to_uppercase()
    )
}

fn portal_only_row(
    portal: &dzybills_domain::Gstr2Invoice,
    portal_total: Money,
) -> Gstr2ReconcileRow {
    Gstr2ReconcileRow {
        kind: portal.kind,
        status: Gstr2MatchStatus::MissingInBooks,
        supplier_gstin: portal.supplier_gstin.clone(),
        supplier_name: portal.supplier_name.clone(),
        invoice_number: portal.invoice_number.clone(),
        invoice_date: portal.invoice_date.clone(),
        book_taxable: Money::ZERO,
        book_cgst: Money::ZERO,
        book_sgst: Money::ZERO,
        book_igst: Money::ZERO,
        book_total: Money::ZERO,
        portal_taxable: portal.taxable,
        portal_cgst: portal.cgst,
        portal_sgst: portal.sgst,
        portal_igst: portal.igst,
        portal_total,
        itc_available: portal.itc_available,
        reverse_charge: portal.reverse_charge,
        note: if portal.reason.is_empty() {
            "Not present in the purchase register.".to_owned()
        } else {
            portal.reason.clone()
        },
    }
}

fn summarize(rows: &[Gstr2ReconcileRow], statement: &Gstr2Statement) -> Gstr2Summary {
    let mut summary = Gstr2Summary {
        matched: 0,
        mismatched: 0,
        missing_in_books: 0,
        missing_in_portal: 0,
        gstin_missing: 0,
        notes: 0,
        itc_blocked: 0,
        book_taxable: Money::ZERO,
        book_cgst: Money::ZERO,
        book_sgst: Money::ZERO,
        book_igst: Money::ZERO,
        portal_taxable: Money::ZERO,
        portal_cgst: Money::ZERO,
        portal_sgst: Money::ZERO,
        portal_igst: Money::ZERO,
    };
    for row in rows {
        match row.status {
            Gstr2MatchStatus::Matched => summary.matched += 1,
            Gstr2MatchStatus::AmountMismatch => summary.mismatched += 1,
            Gstr2MatchStatus::MissingInBooks => summary.missing_in_books += 1,
            Gstr2MatchStatus::MissingInPortal => summary.missing_in_portal += 1,
            Gstr2MatchStatus::GstinMissing => summary.gstin_missing += 1,
            Gstr2MatchStatus::PortalNote => summary.notes += 1,
        }
        if row.itc_blocked() {
            summary.itc_blocked += 1;
        }
    }
    for row in rows {
        summary.book_taxable =
            Money::from_paise(summary.book_taxable.paise() + row.book_taxable.paise());
        summary.book_cgst = Money::from_paise(summary.book_cgst.paise() + row.book_cgst.paise());
        summary.book_sgst = Money::from_paise(summary.book_sgst.paise() + row.book_sgst.paise());
        summary.book_igst = Money::from_paise(summary.book_igst.paise() + row.book_igst.paise());
    }
    for invoice in &statement.invoices {
        let sign = if invoice.kind == Gstr2DocumentKind::CreditNote {
            -1
        } else {
            1
        };
        summary.portal_taxable =
            Money::from_paise(summary.portal_taxable.paise() + sign * invoice.taxable.paise());
        summary.portal_cgst =
            Money::from_paise(summary.portal_cgst.paise() + sign * invoice.cgst.paise());
        summary.portal_sgst =
            Money::from_paise(summary.portal_sgst.paise() + sign * invoice.sgst.paise());
        summary.portal_igst =
            Money::from_paise(summary.portal_igst.paise() + sign * invoice.igst.paise());
    }
    summary
}

/// Renders a reconciliation as CSV.
#[must_use]
pub fn gstr2_csv(report: &Gstr2Reconciliation) -> String {
    let mut csv = String::new();
    let _ = writeln!(
        csv,
        "Status,Kind,Supplier GSTIN,Supplier,Invoice,Date,ITC available,Book taxable,Book CGST,Book SGST,Book IGST,Book total,Portal taxable,Portal CGST,Portal SGST,Portal IGST,Portal total,Note"
    );
    for row in &report.rows {
        let _ = writeln!(
            csv,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            csv_field(row.status.label()),
            csv_field(row.kind.label()),
            csv_field(&row.supplier_gstin),
            csv_field(&row.supplier_name),
            csv_field(&row.invoice_number),
            row.invoice_date,
            if row.itc_available { "Y" } else { "N" },
            row.book_taxable,
            row.book_cgst,
            row.book_sgst,
            row.book_igst,
            row.book_total,
            row.portal_taxable,
            row.portal_cgst,
            row.portal_sgst,
            row.portal_igst,
            row.portal_total,
            csv_field(&row.note)
        );
    }
    csv
}

fn csv_field(value: &str) -> String {
    if value.contains(',') || value.contains('"') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}
