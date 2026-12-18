//! GSTR-1/3B data and e-invoice inputs.

use std::collections::{BTreeMap, HashMap};

use dzybills_domain::{
    BusinessDate, EInvoiceData, EInvoiceLine, EwayTransport, GstReturnError, Gstr1CreditNote,
    Gstr1Hsn, Gstr1Invoice, Gstr1Line, Gstr1Report, Gstr3bReport, Gstr9MonthRow, Gstr9RateRow,
    Gstr9Report, Gstr9cAmounts, Gstr9cReport, Money, Permission, SupplyType, fiscal_year_label,
    fiscal_year_start, gst_period, state_code_from_gstin,
};
use sqlx::Row;

use super::{Database, StorageError, current_timestamp};

/// Audited book figures supplied for GSTR-9C reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gstr9cInput {
    /// Audited turnover before tax.
    pub turnover: Money,
    /// Audited central GST.
    pub cgst: Money,
    /// Audited state GST.
    pub sgst: Money,
    /// Audited integrated GST.
    pub igst: Money,
    /// Audited input CGST.
    pub itc_cgst: Money,
    /// Audited input SGST.
    pub itc_sgst: Money,
    /// Audited input IGST.
    pub itc_igst: Money,
}

impl Gstr9cInput {
    const fn zero() -> Self {
        Self {
            turnover: Money::ZERO,
            cgst: Money::ZERO,
            sgst: Money::ZERO,
            igst: Money::ZERO,
            itc_cgst: Money::ZERO,
            itc_sgst: Money::ZERO,
            itc_igst: Money::ZERO,
        }
    }

    const fn amounts(self) -> Gstr9cAmounts {
        Gstr9cAmounts {
            turnover: self.turnover,
            cgst: self.cgst,
            sgst: self.sgst,
            igst: self.igst,
            itc_cgst: self.itc_cgst,
            itc_sgst: self.itc_sgst,
            itc_igst: self.itc_igst,
        }
    }
}

#[derive(Default)]
struct Gstr3bOutward {
    invoice_count: i64,
    credit_note_count: i64,
    taxable: i64,
    cgst: i64,
    sgst: i64,
    igst: i64,
    total: i64,
    zero_rated_taxable: i64,
    zero_rated_igst: i64,
}

#[derive(Default)]
struct Gstr3bItc {
    taxable: i64,
    cgst: i64,
    sgst: i64,
    igst: i64,
}

#[derive(Default)]
struct Gstr3bSplit {
    taxable: i64,
    cgst: i64,
    sgst: i64,
    igst: i64,
}

async fn gstr3b_books(
    database: &Database,
    branch_id: &str,
    from: &str,
    to: &str,
) -> Result<(Gstr3bOutward, Gstr3bItc), StorageError> {
    let sales = sqlx::query(
        "SELECT CASE WHEN supply_type = 'regular' THEN 0 ELSE 1 END AS zero_rated,
                COUNT(*) AS invoice_count,
                COALESCE(SUM(taxable_paise), 0) AS taxable,
                COALESCE(SUM(cgst_paise), 0) AS cgst,
                COALESCE(SUM(sgst_paise), 0) AS sgst,
                COALESCE(SUM(igst_paise), 0) AS igst,
                COALESCE(SUM(total_paise), 0) AS total
         FROM invoices
         WHERE branch_id = ? AND status = 'completed'
           AND invoice_date BETWEEN ? AND ?
         GROUP BY zero_rated",
    )
    .bind(branch_id)
    .bind(from)
    .bind(to)
    .fetch_all(database.pool())
    .await?;
    let itc = sqlx::query(
        "SELECT COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                COALESCE(SUM(l.igst_paise), 0) AS igst
         FROM purchase_bill_lines l
         JOIN purchase_bills b ON b.id = l.purchase_bill_id
         WHERE b.branch_id = ? AND b.invoice_date BETWEEN ? AND ?",
    )
    .bind(branch_id)
    .bind(from)
    .bind(to)
    .fetch_one(database.pool())
    .await?;
    let returns = sqlx::query(
        "SELECT CASE WHEN COALESCE(i.supply_type, 'regular') = 'regular' THEN 0 ELSE 1 END AS zero_rated,
                COUNT(*) AS credit_note_count,
                COALESCE(SUM(sr.taxable_paise), 0) AS taxable,
                COALESCE(SUM(sr.cgst_paise), 0) AS cgst,
                COALESCE(SUM(sr.sgst_paise), 0) AS sgst,
                COALESCE(SUM(sr.igst_paise), 0) AS igst,
                COALESCE(SUM(sr.total_paise), 0) AS total
         FROM sales_returns sr
         LEFT JOIN invoices i ON i.id = sr.invoice_id
         WHERE sr.branch_id = ?
           AND date(sr.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
         GROUP BY zero_rated",
    )
    .bind(branch_id)
    .bind(from)
    .bind(to)
    .fetch_all(database.pool())
    .await?;
    let mut outward = Gstr3bOutward::default();
    for row in &sales {
        let zero_rated: i64 = row.try_get("zero_rated")?;
        outward.invoice_count += row.try_get::<i64, _>("invoice_count")?;
        if zero_rated == 0 {
            outward.taxable += row.try_get::<i64, _>("taxable")?;
            outward.cgst += row.try_get::<i64, _>("cgst")?;
            outward.sgst += row.try_get::<i64, _>("sgst")?;
            outward.igst += row.try_get::<i64, _>("igst")?;
            outward.total += row.try_get::<i64, _>("total")?;
        } else {
            outward.zero_rated_taxable += row.try_get::<i64, _>("taxable")?;
            outward.zero_rated_igst += row.try_get::<i64, _>("igst")?;
        }
    }
    for row in &returns {
        let zero_rated: i64 = row.try_get("zero_rated")?;
        outward.credit_note_count += row.try_get::<i64, _>("credit_note_count")?;
        if zero_rated == 0 {
            outward.taxable -= row.try_get::<i64, _>("taxable")?;
            outward.cgst -= row.try_get::<i64, _>("cgst")?;
            outward.sgst -= row.try_get::<i64, _>("sgst")?;
            outward.igst -= row.try_get::<i64, _>("igst")?;
            outward.total -= row.try_get::<i64, _>("total")?;
        } else {
            outward.zero_rated_taxable -= row.try_get::<i64, _>("taxable")?;
            outward.zero_rated_igst -= row.try_get::<i64, _>("igst")?;
        }
    }
    Ok((
        outward,
        Gstr3bItc {
            taxable: itc.try_get("taxable")?,
            cgst: itc.try_get("cgst")?,
            sgst: itc.try_get("sgst")?,
            igst: itc.try_get("igst")?,
        },
    ))
}

async fn gstr3b_place_split(
    pool: &sqlx::SqlitePool,
    branch_id: &str,
    seller_state: &str,
    from: &str,
    to: &str,
) -> Result<(Gstr3bSplit, Gstr3bSplit), StorageError> {
    let mut inter = Gstr3bSplit::default();
    let mut intra = Gstr3bSplit::default();
    let sales = sqlx::query(
        "SELECT CASE WHEN place_of_supply = ? THEN 0 ELSE 1 END AS inter,
                COALESCE(SUM(taxable_paise), 0) AS taxable,
                COALESCE(SUM(cgst_paise), 0) AS cgst,
                COALESCE(SUM(sgst_paise), 0) AS sgst,
                COALESCE(SUM(igst_paise), 0) AS igst
         FROM invoices
         WHERE branch_id = ? AND status = 'completed' AND supply_type = 'regular'
           AND invoice_date BETWEEN ? AND ?
         GROUP BY inter",
    )
    .bind(seller_state)
    .bind(branch_id)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    accumulate_split(&mut inter, &mut intra, &sales, 1)?;
    let returns = sqlx::query(
        "SELECT CASE WHEN COALESCE(i.place_of_supply, ?) = ? THEN 0 ELSE 1 END AS inter,
                COALESCE(SUM(r.taxable_paise), 0) AS taxable,
                COALESCE(SUM(r.cgst_paise), 0) AS cgst,
                COALESCE(SUM(r.sgst_paise), 0) AS sgst,
                COALESCE(SUM(r.igst_paise), 0) AS igst
         FROM sales_returns r
         LEFT JOIN invoices i ON i.id = r.invoice_id
         WHERE r.branch_id = ?
           AND COALESCE(i.supply_type, 'regular') = 'regular'
           AND date(r.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
         GROUP BY inter",
    )
    .bind(seller_state)
    .bind(seller_state)
    .bind(branch_id)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    accumulate_split(&mut inter, &mut intra, &returns, -1)?;
    Ok((inter, intra))
}

fn accumulate_split(
    inter: &mut Gstr3bSplit,
    intra: &mut Gstr3bSplit,
    rows: &[sqlx::sqlite::SqliteRow],
    sign: i64,
) -> Result<(), StorageError> {
    for row in rows {
        let is_inter: i64 = row.try_get("inter")?;
        let target = if is_inter == 0 {
            &mut *intra
        } else {
            &mut *inter
        };
        target.taxable += sign * row.try_get::<i64, _>("taxable")?;
        target.cgst += sign * row.try_get::<i64, _>("cgst")?;
        target.sgst += sign * row.try_get::<i64, _>("sgst")?;
        target.igst += sign * row.try_get::<i64, _>("igst")?;
    }
    Ok(())
}

#[derive(Default)]
struct RateTotals {
    outward_taxable: i64,
    outward_cgst: i64,
    outward_sgst: i64,
    outward_igst: i64,
    credit_taxable: i64,
    credit_cgst: i64,
    credit_sgst: i64,
    credit_igst: i64,
    itc_taxable: i64,
    itc_cgst: i64,
    itc_sgst: i64,
    itc_igst: i64,
}

impl Database {
    /// Builds the working GSTR-1 data for completed bills in a date range.
    ///
    /// # Errors
    ///
    /// Returns [`GstReturnError::MissingGstin`] when the branch GSTIN is not
    /// registered, or a database error.
    #[expect(
        clippy::too_many_lines,
        reason = "invoice, credit-note and HSN sections are built together for one return"
    )]
    pub async fn gstr1_report(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<Gstr1Report, StorageError> {
        let context = self.branch_context().await?;
        if gst_period(from) != gst_period(to) {
            return Err(GstReturnError::PeriodRange.into());
        }
        let gstin: Option<String> = sqlx::query_scalar("SELECT gstin FROM branches WHERE id = ?")
            .bind(&context.branch_id)
            .fetch_one(&self.pool)
            .await?;
        let gstin = gstin
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or(GstReturnError::MissingGstin)?;
        let from_text = from.to_iso();
        let to_text = to.to_iso();
        let rows = sqlx::query(
            "SELECT i.id, i.invoice_number,
                    strftime('%d-%m-%Y', i.invoice_date) AS invoice_date,
                    i.customer_gstin, i.customer_name, i.place_of_supply, i.total_paise,
                    i.supply_type, i.ship_to_gstin, i.ship_to_name, i.ship_to_address,
                    l.gst_rate,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM invoices i
             JOIN invoice_lines l ON l.invoice_id = i.id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?
             GROUP BY i.id, l.gst_rate
             ORDER BY i.created_at, i.id, l.gst_rate",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;

        let mut invoices = Vec::<Gstr1Invoice>::new();
        let mut invoice_index = HashMap::<String, usize>::new();
        for row in &rows {
            let id: String = row.try_get("id")?;
            let line = Gstr1Line {
                rate_percent: row.try_get("gst_rate")?,
                taxable: Money::from_paise(row.try_get("taxable")?),
                cgst: Money::from_paise(row.try_get("cgst")?),
                sgst: Money::from_paise(row.try_get("sgst")?),
                igst: Money::from_paise(row.try_get("igst")?),
            };
            if let Some(index) = invoice_index.get(&id).copied() {
                invoices[index].lines.push(line);
            } else {
                invoice_index.insert(id, invoices.len());
                let supply_type: String = row.try_get("supply_type")?;
                invoices.push(Gstr1Invoice {
                    invoice_number: row.try_get("invoice_number")?,
                    invoice_date: row.try_get("invoice_date")?,
                    buyer_gstin: row.try_get("customer_gstin")?,
                    buyer_name: row.try_get("customer_name")?,
                    place_of_supply: row.try_get("place_of_supply")?,
                    invoice_value: Money::from_paise(row.try_get("total_paise")?),
                    lines: vec![line],
                    supply_type: SupplyType::from_code(&supply_type).unwrap_or_default(),
                    ship_to_gstin: row.try_get("ship_to_gstin")?,
                    ship_to_name: row.try_get("ship_to_name")?,
                    ship_to_address: row.try_get("ship_to_address")?,
                });
            }
        }

        let credit_rows = sqlx::query(
            "SELECT sr.id, sr.credit_note_number, sr.total_paise,
                    strftime('%d-%m-%Y', date(sr.created_at, 'unixepoch', '+5 hours', '+30 minutes'))
                        AS credit_note_date,
                    i.invoice_number, i.customer_gstin, i.customer_name,
                    i.place_of_supply, l.gst_rate,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM sales_returns sr
             JOIN invoices i ON i.id = sr.invoice_id
             JOIN sales_return_lines l ON l.sales_return_id = sr.id
             WHERE sr.branch_id = ?
                   AND date(sr.created_at, 'unixepoch', '+5 hours', '+30 minutes') BETWEEN ? AND ?
             GROUP BY sr.id, l.gst_rate
             ORDER BY sr.created_at, sr.id, l.gst_rate",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        let mut credit_notes = Vec::<Gstr1CreditNote>::new();
        let mut credit_index = HashMap::<String, usize>::new();
        for row in &credit_rows {
            let id: String = row.try_get("id")?;
            let line = Gstr1Line {
                rate_percent: row.try_get("gst_rate")?,
                taxable: Money::from_paise(row.try_get("taxable")?),
                cgst: Money::from_paise(row.try_get("cgst")?),
                sgst: Money::from_paise(row.try_get("sgst")?),
                igst: Money::from_paise(row.try_get("igst")?),
            };
            if let Some(index) = credit_index.get(&id).copied() {
                credit_notes[index].lines.push(line);
            } else {
                credit_index.insert(id, credit_notes.len());
                credit_notes.push(Gstr1CreditNote {
                    credit_note_number: row.try_get("credit_note_number")?,
                    credit_note_date: row.try_get("credit_note_date")?,
                    invoice_number: row.try_get("invoice_number")?,
                    buyer_gstin: row.try_get("customer_gstin")?,
                    buyer_name: row.try_get("customer_name")?,
                    place_of_supply: row.try_get("place_of_supply")?,
                    credit_note_value: Money::from_paise(row.try_get("total_paise")?),
                    lines: vec![line],
                });
            }
        }

        let hsn_rows = sqlx::query(
            "SELECT l.hsn_code, l.gst_rate,
                    CASE WHEN i.customer_gstin IS NULL AND i.supply_type = 'regular'
                         THEN 0 ELSE 1 END AS b2b,
                    COALESCE(SUM(l.units), 0) AS units,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?
             GROUP BY l.hsn_code, l.gst_rate, b2b
             ORDER BY l.hsn_code, l.gst_rate, b2b",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        let hsn = hsn_rows
            .iter()
            .map(|row| {
                Ok(Gstr1Hsn {
                    hsn_code: row.try_get("hsn_code")?,
                    rate_percent: row.try_get("gst_rate")?,
                    units: row.try_get("units")?,
                    taxable: Money::from_paise(row.try_get("taxable")?),
                    cgst: Money::from_paise(row.try_get("cgst")?),
                    sgst: Money::from_paise(row.try_get("sgst")?),
                    igst: Money::from_paise(row.try_get("igst")?),
                    b2b: row.try_get::<i64, _>("b2b")? == 1,
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;

        Ok(Gstr1Report {
            gstin,
            from: from_text,
            to: to_text,
            period: gst_period(from),
            invoices,
            credit_notes,
            hsn,
        })
    }

    /// Builds the outward-supply GSTR-3B working summary.
    ///
    /// # Errors
    ///
    /// Returns [`GstReturnError::MissingGstin`] when the branch GSTIN is not
    /// registered, or a database error.
    /// Saves audited book figures for a financial year.
    ///
    /// # Errors
    ///
    /// Returns permission or database errors.
    pub async fn save_gstr9c_inputs(
        &self,
        financial_year: &str,
        input: Gstr9cInput,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let financial_year = financial_year.trim();
        if financial_year.is_empty() {
            return Err(StorageError::GstReturn(GstReturnError::PeriodRange));
        }
        sqlx::query(
            "INSERT INTO gstr9c_inputs
                (branch_id, financial_year, audited_turnover_paise, audited_cgst_paise,
                 audited_sgst_paise, audited_igst_paise, audited_itc_cgst_paise,
                 audited_itc_sgst_paise, audited_itc_igst_paise, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(branch_id, financial_year) DO UPDATE SET
                audited_turnover_paise = excluded.audited_turnover_paise,
                audited_cgst_paise = excluded.audited_cgst_paise,
                audited_sgst_paise = excluded.audited_sgst_paise,
                audited_igst_paise = excluded.audited_igst_paise,
                audited_itc_cgst_paise = excluded.audited_itc_cgst_paise,
                audited_itc_sgst_paise = excluded.audited_itc_sgst_paise,
                audited_itc_igst_paise = excluded.audited_itc_igst_paise,
                updated_at = excluded.updated_at",
        )
        .bind(&context.branch_id)
        .bind(financial_year)
        .bind(input.turnover.paise())
        .bind(input.cgst.paise())
        .bind(input.sgst.paise())
        .bind(input.igst.paise())
        .bind(input.itc_cgst.paise())
        .bind(input.itc_sgst.paise())
        .bind(input.itc_igst.paise())
        .bind(current_timestamp()?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Builds a working GSTR-9C reconciliation for one financial year.
    ///
    /// # Errors
    ///
    /// Returns range, permission or database errors.
    pub async fn gstr9c_report(
        &self,
        from: BusinessDate,
        to: BusinessDate,
        actor_user_id: Option<&str>,
    ) -> Result<Gstr9cReport, StorageError> {
        let gstr9 = self.gstr9_report(from, to).await?;
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT audited_turnover_paise, audited_cgst_paise, audited_sgst_paise,
                    audited_igst_paise, audited_itc_cgst_paise, audited_itc_sgst_paise,
                    audited_itc_igst_paise
             FROM gstr9c_inputs WHERE branch_id = ? AND financial_year = ?",
        )
        .bind(&context.branch_id)
        .bind(&gstr9.financial_year)
        .fetch_optional(&self.pool)
        .await?;
        let audited = row.is_some();
        let books = if let Some(row) = &row {
            Gstr9cInput {
                turnover: Money::from_paise(row.try_get("audited_turnover_paise")?),
                cgst: Money::from_paise(row.try_get("audited_cgst_paise")?),
                sgst: Money::from_paise(row.try_get("audited_sgst_paise")?),
                igst: Money::from_paise(row.try_get("audited_igst_paise")?),
                itc_cgst: Money::from_paise(row.try_get("audited_itc_cgst_paise")?),
                itc_sgst: Money::from_paise(row.try_get("audited_itc_sgst_paise")?),
                itc_igst: Money::from_paise(row.try_get("audited_itc_igst_paise")?),
            }
        } else {
            Gstr9cInput::zero()
        };
        let gstr9_amounts = Gstr9cAmounts {
            turnover: gstr9.net_taxable,
            cgst: gstr9.net_cgst,
            sgst: gstr9.net_sgst,
            igst: gstr9.net_igst,
            itc_cgst: gstr9.itc_cgst,
            itc_sgst: gstr9.itc_sgst,
            itc_igst: gstr9.itc_igst,
        };
        Ok(Gstr9cReport {
            gstin: gstr9.gstin.clone(),
            financial_year: gstr9.financial_year.clone(),
            from: gstr9.from.clone(),
            to: gstr9.to.clone(),
            audited,
            books: books.amounts(),
            difference: books.amounts().difference(gstr9_amounts),
            gstr9: gstr9_amounts,
        })
    }

    /// Builds the GSTR-3B summary for a period, including the 3.2 inter/intra
    /// split and the 4(B)/4(D) ITC reversal and net figures.
    ///
    /// # Errors
    ///
    /// Returns range, missing-GSTIN or database errors.
    pub async fn gstr3b_report(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<Gstr3bReport, StorageError> {
        let context = self.branch_context().await?;
        if gst_period(from) != gst_period(to) {
            return Err(GstReturnError::PeriodRange.into());
        }
        let gstin: Option<String> = sqlx::query_scalar("SELECT gstin FROM branches WHERE id = ?")
            .bind(&context.branch_id)
            .fetch_one(&self.pool)
            .await?;
        let gstin = gstin
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or(GstReturnError::MissingGstin)?;
        let period = gst_period(from);
        let from_iso = from.to_iso();
        let to_iso = to.to_iso();
        let (outward, itc) = gstr3b_books(self, &context.branch_id, &from_iso, &to_iso).await?;
        let seller_state = state_code_from_gstin(Some(gstin.as_str()));
        let (inter, intra) = gstr3b_place_split(
            self.pool(),
            &context.branch_id,
            &seller_state,
            &from_iso,
            &to_iso,
        )
        .await?;
        let manual = self.itc_reversal_totals(&period).await?;
        let blocked = self.gstr2_blocked_unreversed(&period).await?;
        let reversed_central = manual.cgst.paise() + blocked.cgst.paise();
        let reversed_state = manual.sgst.paise() + blocked.sgst.paise();
        let reversed_integrated = manual.igst.paise() + blocked.igst.paise();
        Ok(Gstr3bReport {
            gstin,
            period,
            invoice_count: outward.invoice_count,
            credit_note_count: outward.credit_note_count,
            taxable: Money::from_paise(outward.taxable),
            cgst: Money::from_paise(outward.cgst),
            sgst: Money::from_paise(outward.sgst),
            igst: Money::from_paise(outward.igst),
            total: Money::from_paise(outward.total),
            itc_taxable: Money::from_paise(itc.taxable),
            itc_cgst: Money::from_paise(itc.cgst),
            itc_sgst: Money::from_paise(itc.sgst),
            itc_igst: Money::from_paise(itc.igst),
            inter_state_taxable: Money::from_paise(inter.taxable),
            inter_state_cgst: Money::from_paise(inter.cgst),
            inter_state_sgst: Money::from_paise(inter.sgst),
            inter_state_igst: Money::from_paise(inter.igst),
            intra_state_taxable: Money::from_paise(intra.taxable),
            intra_state_cgst: Money::from_paise(intra.cgst),
            intra_state_sgst: Money::from_paise(intra.sgst),
            intra_state_igst: Money::from_paise(intra.igst),
            itc_reversed_cgst: Money::from_paise(reversed_central),
            itc_reversed_sgst: Money::from_paise(reversed_state),
            itc_reversed_igst: Money::from_paise(reversed_integrated),
            itc_net_cgst: Money::from_paise(itc.cgst - reversed_central),
            itc_net_sgst: Money::from_paise(itc.sgst - reversed_state),
            itc_net_igst: Money::from_paise(itc.igst - reversed_integrated),
            zero_rated_taxable: Money::from_paise(outward.zero_rated_taxable),
            zero_rated_igst: Money::from_paise(outward.zero_rated_igst),
        })
    }

    /// Builds a working annual GSTR-9 summary for one branch and financial year.
    ///
    /// Any date in the range selects its financial year; the export always covers
    /// 1 April through 31 March.
    ///
    /// # Errors
    ///
    /// Returns [`GstReturnError::FiscalYearRange`] when the range crosses years,
    /// [`GstReturnError::MissingGstin`] when the branch has no GSTIN, or a
    /// database error.
    #[expect(
        clippy::too_many_lines,
        reason = "outward, credit-note, ITC, rate and month sections share one annual pass"
    )]
    #[expect(
        clippy::similar_names,
        reason = "CGST, SGST and IGST share the outward/credit/ITC prefix"
    )]
    pub async fn gstr9_report(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<Gstr9Report, StorageError> {
        let start_year = fiscal_year_start(from);
        if fiscal_year_start(to) != start_year {
            return Err(GstReturnError::FiscalYearRange.into());
        }
        let context = self.branch_context().await?;
        let gstin: Option<String> = sqlx::query_scalar("SELECT gstin FROM branches WHERE id = ?")
            .bind(&context.branch_id)
            .fetch_one(&self.pool)
            .await?;
        let gstin = gstin
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or(GstReturnError::MissingGstin)?;
        let from_text = format!("{start_year}-04-01");
        let to_text = format!("{}-03-31", start_year + 1);
        let outward = sqlx::query(
            "SELECT COUNT(*) AS invoice_count,
                    COALESCE(SUM(taxable_paise), 0) AS taxable,
                    COALESCE(SUM(cgst_paise), 0) AS cgst,
                    COALESCE(SUM(sgst_paise), 0) AS sgst,
                    COALESCE(SUM(igst_paise), 0) AS igst,
                    COALESCE(SUM(total_paise), 0) AS total
             FROM invoices
             WHERE branch_id = ? AND status = 'completed'
               AND invoice_date BETWEEN ? AND ?",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_one(&self.pool)
        .await?;
        let credits = sqlx::query(
            "SELECT COUNT(*) AS credit_note_count,
                    COALESCE(SUM(taxable_paise), 0) AS taxable,
                    COALESCE(SUM(cgst_paise), 0) AS cgst,
                    COALESCE(SUM(sgst_paise), 0) AS sgst,
                    COALESCE(SUM(igst_paise), 0) AS igst,
                    COALESCE(SUM(total_paise), 0) AS total
             FROM sales_returns
             WHERE branch_id = ?
               AND date(created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_one(&self.pool)
        .await?;
        let itc = sqlx::query(
            "SELECT COUNT(DISTINCT b.id) AS bill_count,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM purchase_bills b
             JOIN purchase_bill_lines l ON l.purchase_bill_id = b.id
             WHERE b.branch_id = ? AND b.invoice_date BETWEEN ? AND ?",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_one(&self.pool)
        .await?;
        let money = |row: &sqlx::sqlite::SqliteRow, key: &str| -> Result<Money, StorageError> {
            Ok(Money::from_paise(row.try_get(key)?))
        };
        let outward_taxable = money(&outward, "taxable")?;
        let outward_cgst = money(&outward, "cgst")?;
        let outward_sgst = money(&outward, "sgst")?;
        let outward_igst = money(&outward, "igst")?;
        let outward_total = money(&outward, "total")?;
        let credit_taxable = money(&credits, "taxable")?;
        let credit_cgst = money(&credits, "cgst")?;
        let credit_sgst = money(&credits, "sgst")?;
        let credit_igst = money(&credits, "igst")?;
        let credit_total = money(&credits, "total")?;
        let itc_taxable = money(&itc, "taxable")?;
        let itc_cgst = money(&itc, "cgst")?;
        let itc_sgst = money(&itc, "sgst")?;
        let itc_igst = money(&itc, "igst")?;

        let mut rates = BTreeMap::<i64, RateTotals>::new();
        let rate_queries = [
            (
                "SELECT l.gst_rate AS rate,
                        COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                        COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                        COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                        COALESCE(SUM(l.igst_paise), 0) AS igst
                 FROM invoice_lines l
                 JOIN invoices i ON i.id = l.invoice_id
                 WHERE i.branch_id = ? AND i.status = 'completed'
                   AND i.invoice_date BETWEEN ? AND ?
                 GROUP BY l.gst_rate",
                false,
            ),
            (
                "SELECT l.gst_rate AS rate,
                        COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                        COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                        COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                        COALESCE(SUM(l.igst_paise), 0) AS igst
                 FROM sales_return_lines l
                 JOIN sales_returns r ON r.id = l.sales_return_id
                 WHERE r.branch_id = ?
                   AND date(r.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
                 GROUP BY l.gst_rate",
                true,
            ),
        ];
        for (sql, is_credit) in rate_queries {
            let rows = sqlx::query(sql)
                .bind(&context.branch_id)
                .bind(&from_text)
                .bind(&to_text)
                .fetch_all(&self.pool)
                .await?;
            for row in &rows {
                let entry = rates.entry(row.try_get("rate")?).or_default();
                if is_credit {
                    entry.credit_taxable += row.try_get::<i64, _>("taxable")?;
                    entry.credit_cgst += row.try_get::<i64, _>("cgst")?;
                    entry.credit_sgst += row.try_get::<i64, _>("sgst")?;
                    entry.credit_igst += row.try_get::<i64, _>("igst")?;
                } else {
                    entry.outward_taxable += row.try_get::<i64, _>("taxable")?;
                    entry.outward_cgst += row.try_get::<i64, _>("cgst")?;
                    entry.outward_sgst += row.try_get::<i64, _>("sgst")?;
                    entry.outward_igst += row.try_get::<i64, _>("igst")?;
                }
            }
        }
        let itc_rows = sqlx::query(
            "SELECT l.gst_rate AS rate,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM purchase_bill_lines l
             JOIN purchase_bills b ON b.id = l.purchase_bill_id
             WHERE b.branch_id = ? AND b.invoice_date BETWEEN ? AND ?
             GROUP BY l.gst_rate",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        for row in &itc_rows {
            let entry = rates.entry(row.try_get("rate")?).or_default();
            entry.itc_taxable += row.try_get::<i64, _>("taxable")?;
            entry.itc_cgst += row.try_get::<i64, _>("cgst")?;
            entry.itc_sgst += row.try_get::<i64, _>("sgst")?;
            entry.itc_igst += row.try_get::<i64, _>("igst")?;
        }

        let mut months = BTreeMap::<String, RateTotals>::new();
        let month_rows = sqlx::query(
            "SELECT substr(invoice_date, 1, 7) AS month,
                    COALESCE(SUM(taxable_paise), 0) AS taxable,
                    COALESCE(SUM(cgst_paise), 0) AS cgst,
                    COALESCE(SUM(sgst_paise), 0) AS sgst,
                    COALESCE(SUM(igst_paise), 0) AS igst
             FROM invoices
             WHERE branch_id = ? AND status = 'completed'
               AND invoice_date BETWEEN ? AND ?
             GROUP BY month",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        for row in &month_rows {
            let entry = months.entry(row.try_get("month")?).or_default();
            entry.outward_taxable += row.try_get::<i64, _>("taxable")?;
            entry.outward_cgst += row.try_get::<i64, _>("cgst")?;
            entry.outward_sgst += row.try_get::<i64, _>("sgst")?;
            entry.outward_igst += row.try_get::<i64, _>("igst")?;
        }
        let month_credit_rows = sqlx::query(
            "SELECT strftime('%Y-%m', created_at, 'unixepoch', 'localtime') AS month,
                    COALESCE(SUM(taxable_paise), 0) AS taxable,
                    COALESCE(SUM(cgst_paise), 0) AS cgst,
                    COALESCE(SUM(sgst_paise), 0) AS sgst,
                    COALESCE(SUM(igst_paise), 0) AS igst
             FROM sales_returns
             WHERE branch_id = ?
               AND date(created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
             GROUP BY month",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        for row in &month_credit_rows {
            let entry = months.entry(row.try_get("month")?).or_default();
            entry.credit_taxable += row.try_get::<i64, _>("taxable")?;
            entry.credit_cgst += row.try_get::<i64, _>("cgst")?;
            entry.credit_sgst += row.try_get::<i64, _>("sgst")?;
            entry.credit_igst += row.try_get::<i64, _>("igst")?;
        }
        let month_itc_rows = sqlx::query(
            "SELECT substr(b.invoice_date, 1, 7) AS month,
                    COALESCE(SUM(l.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(l.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(l.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(l.igst_paise), 0) AS igst
             FROM purchase_bill_lines l
             JOIN purchase_bills b ON b.id = l.purchase_bill_id
             WHERE b.branch_id = ? AND b.invoice_date BETWEEN ? AND ?
             GROUP BY month",
        )
        .bind(&context.branch_id)
        .bind(&from_text)
        .bind(&to_text)
        .fetch_all(&self.pool)
        .await?;
        for row in &month_itc_rows {
            let entry = months.entry(row.try_get("month")?).or_default();
            entry.itc_taxable += row.try_get::<i64, _>("taxable")?;
            entry.itc_cgst += row.try_get::<i64, _>("cgst")?;
            entry.itc_sgst += row.try_get::<i64, _>("sgst")?;
            entry.itc_igst += row.try_get::<i64, _>("igst")?;
        }

        Ok(Gstr9Report {
            gstin,
            financial_year: fiscal_year_label(start_year),
            period: format!("03{}", start_year + 1),
            from: from_text,
            to: to_text,
            invoice_count: outward.try_get("invoice_count")?,
            credit_note_count: credits.try_get("credit_note_count")?,
            purchase_bill_count: itc.try_get("bill_count")?,
            outward_taxable,
            outward_cgst,
            outward_sgst,
            outward_igst,
            outward_total,
            credit_taxable,
            credit_cgst,
            credit_sgst,
            credit_igst,
            credit_total,
            net_taxable: Money::from_paise(outward_taxable.paise() - credit_taxable.paise()),
            net_cgst: Money::from_paise(outward_cgst.paise() - credit_cgst.paise()),
            net_sgst: Money::from_paise(outward_sgst.paise() - credit_sgst.paise()),
            net_igst: Money::from_paise(outward_igst.paise() - credit_igst.paise()),
            net_total: Money::from_paise(outward_total.paise() - credit_total.paise()),
            itc_taxable,
            itc_cgst,
            itc_sgst,
            itc_igst,
            rates: rates
                .into_iter()
                .map(|(rate, row)| Gstr9RateRow {
                    rate_percent: rate,
                    outward_taxable: Money::from_paise(row.outward_taxable),
                    outward_cgst: Money::from_paise(row.outward_cgst),
                    outward_sgst: Money::from_paise(row.outward_sgst),
                    outward_igst: Money::from_paise(row.outward_igst),
                    credit_taxable: Money::from_paise(row.credit_taxable),
                    credit_cgst: Money::from_paise(row.credit_cgst),
                    credit_sgst: Money::from_paise(row.credit_sgst),
                    credit_igst: Money::from_paise(row.credit_igst),
                    itc_taxable: Money::from_paise(row.itc_taxable),
                    itc_cgst: Money::from_paise(row.itc_cgst),
                    itc_sgst: Money::from_paise(row.itc_sgst),
                    itc_igst: Money::from_paise(row.itc_igst),
                })
                .collect(),
            months: months
                .into_iter()
                .map(|(month, row)| Gstr9MonthRow {
                    month,
                    outward_taxable: Money::from_paise(row.outward_taxable),
                    outward_cgst: Money::from_paise(row.outward_cgst),
                    outward_sgst: Money::from_paise(row.outward_sgst),
                    outward_igst: Money::from_paise(row.outward_igst),
                    credit_taxable: Money::from_paise(row.credit_taxable),
                    credit_cgst: Money::from_paise(row.credit_cgst),
                    credit_sgst: Money::from_paise(row.credit_sgst),
                    credit_igst: Money::from_paise(row.credit_igst),
                    itc_taxable: Money::from_paise(row.itc_taxable),
                    itc_cgst: Money::from_paise(row.itc_cgst),
                    itc_sgst: Money::from_paise(row.itc_sgst),
                    itc_igst: Money::from_paise(row.itc_igst),
                })
                .collect(),
        })
    }

    /// Saves Part B transport details for one completed bill.
    ///
    /// Returns `false` when the invoice is not a completed bill in this branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access, a transport
    /// validation error, or a database error.
    pub async fn save_eway_transport(
        &self,
        invoice_number: &str,
        transport: &EwayTransport,
        actor_user_id: Option<&str>,
    ) -> Result<bool, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        transport.validate()?;
        let context = self.branch_context().await?;
        let invoice_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM invoices
             WHERE branch_id = ? AND invoice_number = ? AND status = 'completed'",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(invoice_id) = invoice_id else {
            return Ok(false);
        };
        let vehicle_number: String = transport
            .vehicle_number
            .chars()
            .filter(|character| !character.is_whitespace() && *character != '-')
            .flat_map(char::to_uppercase)
            .collect();
        sqlx::query(
            "INSERT INTO eway_transports
                (branch_id, invoice_id, transporter_id, vehicle_number, distance_km,
                 transport_document_number, transport_document_date,
                 updated_by_user_id, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(branch_id, invoice_id) DO UPDATE SET
                transporter_id = excluded.transporter_id,
                vehicle_number = excluded.vehicle_number,
                distance_km = excluded.distance_km,
                transport_document_number = excluded.transport_document_number,
                transport_document_date = excluded.transport_document_date,
                updated_by_user_id = excluded.updated_by_user_id,
                updated_at = excluded.updated_at",
        )
        .bind(&context.branch_id)
        .bind(invoice_id)
        .bind(
            transport
                .transporter_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        )
        .bind(vehicle_number)
        .bind(transport.distance_km)
        .bind(
            transport
                .transport_document_number
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        )
        .bind(transport.transport_document_date.map(BusinessDate::to_iso))
        .bind(actor_user_id)
        .bind(current_timestamp()?)
        .execute(&self.pool)
        .await?;
        Ok(true)
    }

    /// Loads saved Part B transport details for one completed bill.
    ///
    /// # Errors
    ///
    /// Returns a database error when the row cannot be read.
    pub async fn eway_transport(
        &self,
        invoice_number: &str,
    ) -> Result<Option<EwayTransport>, StorageError> {
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT t.transporter_id, t.vehicle_number, t.distance_km,
                    t.transport_document_number, t.transport_document_date
             FROM eway_transports t
             JOIN invoices i ON i.id = t.invoice_id
             WHERE t.branch_id = ? AND i.invoice_number = ?",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let transport_document_date: Option<String> = row.try_get("transport_document_date")?;
        let transport_document_date = transport_document_date
            .map(|date| BusinessDate::parse(&date))
            .transpose()?;
        Ok(Some(EwayTransport {
            transporter_id: row.try_get("transporter_id")?,
            vehicle_number: row.try_get("vehicle_number")?,
            distance_km: row.try_get("distance_km")?,
            transport_document_number: row.try_get("transport_document_number")?,
            transport_document_date,
        }))
    }

    /// Loads the seller, buyer, and line data for an e-invoice.
    ///
    /// # Errors
    ///
    /// Returns a database error when the invoice cannot be read.
    #[expect(
        clippy::too_many_lines,
        reason = "one invoice read assembles seller, buyer, ship-to, supply and line snapshots"
    )]
    pub async fn einvoice_data(
        &self,
        invoice_number: &str,
    ) -> Result<Option<EInvoiceData>, StorageError> {
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT i.invoice_number, i.customer_gstin, i.customer_name,
                    i.place_of_supply, i.supply_type, i.ship_to_gstin, i.ship_to_name,
                    i.ship_to_address, i.ship_to_state, i.taxable_paise, i.cgst_paise,
                    i.sgst_paise, i.igst_paise, i.round_off_paise, i.total_paise,
                    strftime('%d/%m/%Y', i.invoice_date) AS invoice_date,
                    i.invoice_date AS invoice_date_iso,
                    COALESCE(c.name, i.customer_name) AS buyer_name,
                    c.address AS buyer_address, c.gstin AS buyer_gstin_master,
                    b.name AS seller_name, b.address AS seller_address, b.state AS seller_state,
                    b.gstin AS seller_gstin
             FROM invoices i
             LEFT JOIN customers c ON c.id = i.customer_id
             JOIN branches b ON b.id = i.branch_id
             WHERE i.branch_id = ? AND i.invoice_number = ? AND i.status = 'completed'
             LIMIT 1",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let supply_type: String = row.try_get("supply_type")?;
        let supply_type = SupplyType::from_code(&supply_type).unwrap_or_default();
        let gstin: Option<String> = row.try_get("customer_gstin")?;
        let buyer_gstin = if supply_type.is_export() {
            None
        } else {
            gstin.or(row.try_get("buyer_gstin_master")?)
        };
        let seller_gstin: Option<String> = row.try_get("seller_gstin")?;
        let seller_gstin = seller_gstin.unwrap_or_default();
        let place_of_supply: String = row
            .try_get("place_of_supply")
            .unwrap_or_else(|_| state_code_from_gstin(Some(&seller_gstin)));
        let buyer_state = buyer_gstin.as_deref().map_or_else(
            || place_of_supply.clone(),
            |gstin| state_code_from_gstin(Some(gstin)),
        );
        let invoice_date_iso: String = row.try_get("invoice_date_iso")?;
        let date = BusinessDate::parse(&invoice_date_iso)?;
        let lines = sqlx::query(
            "SELECT medicine_name, hsn_code, units, unit_price_paise, taxable_paise,
                    gst_rate, cgst_paise, sgst_paise, igst_paise, line_total_paise
             FROM invoice_lines WHERE invoice_id = (
                 SELECT id FROM invoices WHERE branch_id = ? AND invoice_number = ?
             ) ORDER BY rowid",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_all(&self.pool)
        .await?;
        let lines = lines
            .iter()
            .map(|line| {
                Ok(EInvoiceLine {
                    description: line.try_get("medicine_name")?,
                    hsn_code: line.try_get("hsn_code")?,
                    quantity: line.try_get("units")?,
                    unit_price: Money::from_paise(line.try_get("unit_price_paise")?),
                    taxable: Money::from_paise(line.try_get("taxable_paise")?),
                    gst_rate_percent: line.try_get("gst_rate")?,
                    cgst: Money::from_paise(line.try_get("cgst_paise")?),
                    sgst: Money::from_paise(line.try_get("sgst_paise")?),
                    igst: Money::from_paise(line.try_get("igst_paise")?),
                    line_total: Money::from_paise(line.try_get("line_total_paise")?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        Ok(Some(EInvoiceData {
            seller_gstin,
            seller_name: row.try_get("seller_name")?,
            seller_address: row.try_get("seller_address")?,
            seller_state: state_code_from_gstin(Some(
                &row.try_get::<String, _>("seller_gstin").unwrap_or_default(),
            )),
            buyer_gstin,
            buyer_name: row
                .try_get::<Option<String>, _>("buyer_name")?
                .unwrap_or_default(),
            buyer_address: row
                .try_get::<Option<String>, _>("buyer_address")?
                .unwrap_or_default(),
            buyer_state,
            invoice_number: row.try_get("invoice_number")?,
            invoice_date: row.try_get("invoice_date")?,
            fiscal_year: fiscal_year_label(fiscal_year_start(date)),
            place_of_supply,
            supply_type,
            ship_to_gstin: row.try_get("ship_to_gstin")?,
            ship_to_name: row.try_get("ship_to_name")?,
            ship_to_address: row.try_get("ship_to_address")?,
            ship_to_state: row.try_get("ship_to_state")?,
            taxable: Money::from_paise(row.try_get("taxable_paise")?),
            cgst: Money::from_paise(row.try_get("cgst_paise")?),
            sgst: Money::from_paise(row.try_get("sgst_paise")?),
            igst: Money::from_paise(row.try_get("igst_paise")?),
            round_off: Money::from_paise(row.try_get("round_off_paise")?),
            total: Money::from_paise(row.try_get("total_paise")?),
            lines,
        }))
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, CustomerDraft, DrugSchedule, GstReturnError, InvoiceDraft, MedicineDraft,
        Money, OnboardingDraft, PackConfiguration, PaymentMode, SaleLineDraft, StockReceipt,
        generate_einvoice,
    };

    use super::Database;
    use crate::StorageError;

    fn onboarding(gstin: Option<&str>) -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Statutory Test".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "12 Market Road, Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: gstin.map(str::to_owned),
            drug_license_number: None,
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn medicine() -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol 500".to_owned(),
            generic_name: None,
            manufacturer: Some("Dzy Labs".to_owned()),
            strength: Some("500 mg".to_owned()),
            dosage_form: "Tablet".to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 5,
            barcode: None,
        }
    }

    async fn invoiced() -> (tempfile::TempDir, Database, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database
            .onboard(&onboarding(Some("33ABCDE1234F1Z5")))
            .await
            .unwrap();
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Buyer Ltd".to_owned(),
                phone: "9876543210".to_owned(),
                address: Some("Chennai".to_owned()),
                gstin: Some("33AAACB1234C1Z5".to_owned()),
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let medicine_id = database.create_medicine(&medicine()).await.unwrap();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "B-001".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 10,
                    cost_per_unit: Money::from_paise(5000),
                    mrp_per_unit: Money::from_paise(10000),
                },
                None,
            )
            .await
            .unwrap();
        let completed = database
            .create_invoice(
                &InvoiceDraft {
                    tenders: Vec::new(),
                    customer_id: Some(customer_id),
                    customer_name: Some("Buyer Ltd".to_owned()),
                    customer_phone: Some("9876543210".to_owned()),
                    patient_address: None,
                    doctor_name: None,
                    prescriber_registration_number: None,
                    prescription_number: None,
                    payment_mode: PaymentMode::Credit,
                    lines: vec![SaleLineDraft {
                        medicine_id,
                        units: 2,
                        discount_bp: 0,
                    }],
                },
                None,
            )
            .await
            .unwrap();
        (directory, database, completed.invoice.invoice_number)
    }

    #[tokio::test]
    async fn gstr_exports_and_einvoice_share_the_invoice_snapshot() {
        let (_directory, database, invoice_number) = invoiced().await;
        let date = database.business_date().await.unwrap();
        let gstr1 = database.gstr1_report(date, date).await.unwrap();
        assert_eq!(gstr1.gstin, "33ABCDE1234F1Z5");
        assert_eq!(gstr1.period, dzybills_domain::gst_period(date));
        assert_eq!(gstr1.invoices.len(), 1);
        assert_eq!(
            gstr1.invoices[0].buyer_gstin.as_deref(),
            Some("33AAACB1234C1Z5")
        );
        assert_eq!(
            gstr1.invoices[0].lines[0].taxable,
            Money::from_paise(17_857)
        );
        assert!(gstr1.json().contains("33AAACB1234C1Z5"));
        assert!(gstr1.csv().contains("B2B"));

        let detail = database
            .invoice_by_number(&invoice_number)
            .await
            .unwrap()
            .unwrap();
        let credit_note = database
            .create_sales_return(&invoice_number, &detail.lines[0].id, 1, None, None)
            .await
            .unwrap();
        let gstr1 = database.gstr1_report(date, date).await.unwrap();
        assert_eq!(gstr1.credit_notes.len(), 1);
        assert!(gstr1.json().contains("cdnr"));
        assert!(gstr1.csv().contains("CDNR"));

        let gstr3b = database.gstr3b_report(date, date).await.unwrap();
        assert_eq!(gstr3b.invoice_count, 1);
        assert_eq!(gstr3b.credit_note_count, 1);
        assert_eq!(
            gstr3b.taxable,
            Money::from_paise(17_857 - credit_note.taxable.paise())
        );

        let einvoice_input = database
            .einvoice_data(&invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            einvoice_input.buyer_gstin.as_deref(),
            Some("33AAACB1234C1Z5")
        );
        assert_eq!(einvoice_input.seller_gstin, "33ABCDE1234F1Z5");
        assert_eq!(einvoice_input.lines.len(), 1);
        let generated = generate_einvoice(&einvoice_input).unwrap();
        assert_eq!(generated.irn.len(), 64);
        assert!(generated.json.contains("33AAACB1234C1Z5"));
    }

    #[tokio::test]
    async fn gstr_exports_reject_a_multi_month_range() {
        let (_directory, database, _invoice_number) = invoiced().await;
        assert!(matches!(
            database
                .gstr1_report(
                    BusinessDate::parse("2026-12-01").unwrap(),
                    BusinessDate::parse("2027-01-01").unwrap()
                )
                .await,
            Err(StorageError::GstReturn(GstReturnError::PeriodRange))
        ));
    }

    #[tokio::test]
    async fn gstr1_refuses_a_branch_without_gstin() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding(None)).await.unwrap();
        let date = database.business_date().await.unwrap();
        assert!(matches!(
            database.gstr1_report(date, date).await,
            Err(StorageError::GstReturn(
                dzybills_domain::GstReturnError::MissingGstin
            ))
        ));
    }
}
