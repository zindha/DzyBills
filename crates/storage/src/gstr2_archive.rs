//! Persisted GSTR-2A/2B statement archive for purchase reconciliation.

use dzybills_domain::{
    Gstr2DocumentKind, Gstr2Invoice, Gstr2Statement, Money, Permission, valid_gst_period,
};
use sqlx::Row;
use uuid::Uuid;

use super::{BranchContext, Database, StorageError, current_timestamp};

/// Metadata of one archived GSTR-2B/2A statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2ArchiveMeta {
    /// The archive row identity.
    pub id: String,
    /// The return period in `MMYYYY` form.
    pub period: String,
    /// `GSTR-2A` or `GSTR-2B`.
    pub source: String,
    /// The recipient GSTIN printed in the file, when present.
    pub gstin: Option<String>,
    /// The imported file name.
    pub file_name: String,
    /// The SHA-256 fingerprint of the imported file.
    pub sha256: String,
    /// The import timestamp.
    pub imported_at: i64,
    /// The number of archived documents.
    pub document_count: i64,
    /// Portal taxable total; supplier credit notes subtract.
    pub taxable: Money,
    /// Portal CGST total.
    pub cgst: Money,
    /// Portal SGST total.
    pub sgst: Money,
    /// Portal IGST total.
    pub igst: Money,
}

/// The outcome of archiving an imported statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2ArchiveOutcome {
    /// The archive row identity.
    pub id: String,
    /// Whether a new snapshot was written (false when the same file was archived).
    pub created: bool,
}

/// An archived statement reloaded for reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedGstr2 {
    /// Archive metadata.
    pub meta: Gstr2ArchiveMeta,
    /// The reconstructed statement.
    pub statement: Gstr2Statement,
}

/// Rule-based 4(B)(2) ITC reversal totals from blocked 2B documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Gstr2BlockedTax {
    /// Input CGST on unreversed blocked/reverse-charge documents.
    pub cgst: Money,
    /// Input SGST on unreversed blocked/reverse-charge documents.
    pub sgst: Money,
    /// Input IGST on unreversed blocked/reverse-charge documents.
    pub igst: Money,
}

impl Database {
    /// Archives one parsed portal statement for the active branch.
    ///
    /// The same file (same SHA-256) archived again for the same period is a
    /// no-op returning the existing archive identity.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access,
    /// period/GSTIN mismatch errors, or a database error.
    pub async fn archive_gstr2_statement(
        &self,
        period: &str,
        statement: &Gstr2Statement,
        file_name: &str,
        sha256: &str,
        actor_user_id: Option<&str>,
    ) -> Result<Gstr2ArchiveOutcome, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let period = period.trim();
        if !valid_gst_period(period) {
            return Err(dzybills_domain::GstReturnError::PeriodRange.into());
        }
        if statement
            .period
            .as_deref()
            .is_some_and(|value| value != period)
        {
            return Err(StorageError::Gstr2PeriodMismatch);
        }
        let context = self.branch_context().await?;
        if !branch_gstin_matches(self.pool(), &context.branch_id, statement.gstin.as_deref())
            .await?
        {
            return Err(StorageError::Gstr2GstinMismatch);
        }
        let sha256 = sha256.trim();
        if sha256.is_empty() || sha256.len() > 64 {
            return Err(StorageError::Gstr2PeriodMismatch);
        }
        let file_name = archive_file_name(file_name);
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM gstr2b_statements
             WHERE branch_id = ? AND period = ? AND sha256 = ?",
        )
        .bind(&context.branch_id)
        .bind(period)
        .bind(sha256)
        .fetch_optional(&mut *transaction)
        .await?;
        if let Some(id) = existing {
            transaction.commit().await?;
            return Ok(Gstr2ArchiveOutcome { id, created: false });
        }
        let (taxable, cgst, sgst, igst) = portal_totals(statement);
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO gstr2b_statements
                (id, tenant_id, branch_id, period, source, gstin, file_name, sha256,
                 imported_by_user_id, imported_at, document_count, taxable_paise,
                 cgst_paise, sgst_paise, igst_paise)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(period)
        .bind(&statement.source)
        .bind(&statement.gstin)
        .bind(file_name)
        .bind(sha256)
        .bind(actor_user_id)
        .bind(now)
        .bind(i64::try_from(statement.invoices.len()).unwrap_or(i64::MAX))
        .bind(taxable)
        .bind(cgst)
        .bind(sgst)
        .bind(igst)
        .execute(&mut *transaction)
        .await?;
        insert_statement_documents(&mut transaction, &id, &statement.invoices).await?;
        transaction.commit().await?;
        Ok(Gstr2ArchiveOutcome { id, created: true })
    }

    /// Loads the most recent archived statement for a return period.
    ///
    /// # Errors
    ///
    /// Returns a period validation or database error.
    pub async fn gstr2_archived_statement(
        &self,
        period: &str,
    ) -> Result<Option<ArchivedGstr2>, StorageError> {
        if !valid_gst_period(period) {
            return Err(dzybills_domain::GstReturnError::PeriodRange.into());
        }
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT id, period, source, gstin, file_name, sha256, imported_at,
                    document_count, taxable_paise, cgst_paise, sgst_paise, igst_paise
             FROM gstr2b_statements
             WHERE branch_id = ? AND period = ?
             ORDER BY imported_at DESC, rowid DESC
             LIMIT 1",
        )
        .bind(&context.branch_id)
        .bind(period)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let meta = Gstr2ArchiveMeta {
            id: row.try_get("id")?,
            period: row.try_get("period")?,
            source: row.try_get("source")?,
            gstin: row.try_get("gstin")?,
            file_name: row.try_get("file_name")?,
            sha256: row.try_get("sha256")?,
            imported_at: row.try_get("imported_at")?,
            document_count: row.try_get("document_count")?,
            taxable: Money::from_paise(row.try_get("taxable_paise")?),
            cgst: Money::from_paise(row.try_get("cgst_paise")?),
            sgst: Money::from_paise(row.try_get("sgst_paise")?),
            igst: Money::from_paise(row.try_get("igst_paise")?),
        };
        let documents = sqlx::query(
            "SELECT kind, supplier_gstin, supplier_name, invoice_number, invoice_date,
                    invoice_value_paise, taxable_paise, cgst_paise, sgst_paise, igst_paise,
                    cess_paise, itc_available, reverse_charge, reason
             FROM gstr2b_documents
             WHERE statement_id = ?
             ORDER BY seq",
        )
        .bind(&meta.id)
        .fetch_all(&self.pool)
        .await?;
        let mut invoices = Vec::with_capacity(documents.len());
        for row in &documents {
            let kind: String = row.try_get("kind")?;
            invoices.push(Gstr2Invoice {
                kind: Gstr2DocumentKind::from_code(&kind)
                    .ok_or(StorageError::InventoryInconsistent)?,
                supplier_gstin: row.try_get("supplier_gstin")?,
                supplier_name: row.try_get("supplier_name")?,
                invoice_number: row.try_get("invoice_number")?,
                invoice_date: row.try_get("invoice_date")?,
                invoice_value: Money::from_paise(row.try_get("invoice_value_paise")?),
                taxable: Money::from_paise(row.try_get("taxable_paise")?),
                cgst: Money::from_paise(row.try_get("cgst_paise")?),
                sgst: Money::from_paise(row.try_get("sgst_paise")?),
                igst: Money::from_paise(row.try_get("igst_paise")?),
                cess: Money::from_paise(row.try_get("cess_paise")?),
                itc_available: row.try_get::<i64, _>("itc_available")? != 0,
                reverse_charge: row.try_get::<i64, _>("reverse_charge")? != 0,
                reason: row.try_get("reason")?,
            });
        }
        let statement = Gstr2Statement {
            source: meta.source.clone(),
            gstin: meta.gstin.clone(),
            period: Some(meta.period.clone()),
            invoices,
        };
        Ok(Some(ArchivedGstr2 { meta, statement }))
    }

    /// Lists return periods that have an archived statement, newest first.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub async fn gstr2_archive_periods(&self) -> Result<Vec<String>, StorageError> {
        let context = self.branch_context().await?;
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT period FROM gstr2b_statements
             WHERE branch_id = ?
             GROUP BY period
             ORDER BY MAX(imported_at) DESC, MAX(rowid) DESC",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Sums portal tax on blocked or reverse-charge 2B documents whose credit
    /// has not already been reversed manually for the same branch and period.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub(crate) async fn gstr2_blocked_unreversed(
        &self,
        period: &str,
    ) -> Result<Gstr2BlockedTax, StorageError> {
        let context = self.branch_context().await?;
        let latest: Option<String> = sqlx::query_scalar(
            "SELECT id FROM gstr2b_statements
             WHERE branch_id = ? AND period = ?
             ORDER BY imported_at DESC, rowid DESC
             LIMIT 1",
        )
        .bind(&context.branch_id)
        .bind(period)
        .fetch_optional(&self.pool)
        .await?;
        let Some(statement_id) = latest else {
            return Ok(Gstr2BlockedTax::default());
        };
        let row = sqlx::query(
            "SELECT COALESCE(SUM(d.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(d.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(d.igst_paise), 0) AS igst
             FROM gstr2b_documents d
             WHERE d.statement_id = ?
               AND d.kind IN ('invoice', 'amendment')
               AND (d.itc_available = 0 OR d.reverse_charge = 1)
               AND NOT EXISTS (
                   SELECT 1 FROM itc_reversals r
                   WHERE r.source_document_id = d.id AND r.branch_id = ?
               )",
        )
        .bind(&statement_id)
        .bind(&context.branch_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(Gstr2BlockedTax {
            cgst: Money::from_paise(row.try_get("cgst")?),
            sgst: Money::from_paise(row.try_get("sgst")?),
            igst: Money::from_paise(row.try_get("igst")?),
        })
    }
}

async fn branch_gstin_matches(
    pool: &sqlx::SqlitePool,
    branch_id: &str,
    statement_gstin: Option<&str>,
) -> Result<bool, StorageError> {
    let branch_gstin: Option<String> =
        sqlx::query_scalar("SELECT gstin FROM branches WHERE id = ?")
            .bind(branch_id)
            .fetch_one(pool)
            .await?;
    let branch_gstin = branch_gstin
        .map(|value| value.trim().to_uppercase())
        .filter(|value| !value.is_empty());
    Ok(match (branch_gstin, statement_gstin) {
        (Some(branch), Some(statement)) => statement.eq_ignore_ascii_case(&branch),
        _ => true,
    })
}

fn archive_file_name(file_name: &str) -> &str {
    let file_name = file_name.trim();
    if file_name.is_empty() {
        "gstr2b.json"
    } else if file_name.chars().count() > 255 {
        &file_name[..file_name
            .char_indices()
            .nth(255)
            .map_or(file_name.len(), |(index, _)| index)]
    } else {
        file_name
    }
}

async fn insert_statement_documents(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    statement_id: &str,
    invoices: &[Gstr2Invoice],
) -> Result<(), StorageError> {
    for (seq, invoice) in invoices.iter().enumerate() {
        sqlx::query(
            "INSERT INTO gstr2b_documents
                (id, statement_id, seq, kind, supplier_gstin, supplier_name, invoice_number,
                 invoice_date, invoice_value_paise, taxable_paise, cgst_paise, sgst_paise,
                 igst_paise, cess_paise, itc_available, reverse_charge, reason)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(statement_id)
        .bind(i64::try_from(seq).unwrap_or(i64::MAX))
        .bind(invoice.kind.code())
        .bind(&invoice.supplier_gstin)
        .bind(&invoice.supplier_name)
        .bind(&invoice.invoice_number)
        .bind(&invoice.invoice_date)
        .bind(invoice.invoice_value.paise())
        .bind(invoice.taxable.paise())
        .bind(invoice.cgst.paise())
        .bind(invoice.sgst.paise())
        .bind(invoice.igst.paise())
        .bind(invoice.cess.paise())
        .bind(i64::from(invoice.itc_available))
        .bind(i64::from(invoice.reverse_charge))
        .bind(&invoice.reason)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

fn portal_totals(statement: &Gstr2Statement) -> (i64, i64, i64, i64) {
    let mut totals = (0_i64, 0_i64, 0_i64, 0_i64);
    for invoice in &statement.invoices {
        let sign = if invoice.kind == Gstr2DocumentKind::CreditNote {
            -1
        } else {
            1
        };
        totals.0 += sign * invoice.taxable.paise();
        totals.1 += sign * invoice.cgst.paise();
        totals.2 += sign * invoice.sgst.paise();
        totals.3 += sign * invoice.igst.paise();
    }
    totals
}

/// Resolves the latest archived 2B document id for a supplier invoice.
pub(crate) async fn archive_document_id(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    context: &BranchContext,
    period: &str,
    supplier_gstin: &str,
    invoice_number: &str,
) -> Result<Option<String>, StorageError> {
    let statement: Option<String> = sqlx::query_scalar(
        "SELECT id FROM gstr2b_statements
         WHERE branch_id = ? AND period = ?
         ORDER BY imported_at DESC, rowid DESC
         LIMIT 1",
    )
    .bind(&context.branch_id)
    .bind(period)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(statement) = statement else {
        return Ok(None);
    };
    let document: Option<String> = sqlx::query_scalar(
        "SELECT id FROM gstr2b_documents
         WHERE statement_id = ? AND kind IN ('invoice', 'amendment')
           AND supplier_gstin = ? AND invoice_number = ?
         ORDER BY seq LIMIT 1",
    )
    .bind(&statement)
    .bind(supplier_gstin.trim().to_uppercase())
    .bind(invoice_number.trim().to_uppercase())
    .fetch_optional(&mut **transaction)
    .await?;
    Ok(document)
}
