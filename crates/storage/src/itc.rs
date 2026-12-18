//! Manual ITC reversal register (GSTR-3B table 4(B)).

use dzybills_domain::{ItcReversalDraft, ItcReversalReason, Money, Permission, valid_gst_period};
use sqlx::Row;
use uuid::Uuid;

use super::gstr2_archive::archive_document_id;
use super::{Database, StorageError, current_timestamp};

/// One stored ITC reversal entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItcReversalRecord {
    /// The entry identity.
    pub id: String,
    /// The return period in `MMYYYY` form.
    pub period: String,
    /// The linked 2B archive document, when the entry came from one.
    pub source_document_id: Option<String>,
    /// The document label shown in the register.
    pub document_label: String,
    /// The reversal reason.
    pub reason: ItcReversalReason,
    /// An optional note.
    pub note: Option<String>,
    /// Central GST reversed.
    pub cgst: Money,
    /// State GST reversed.
    pub sgst: Money,
    /// Integrated GST reversed.
    pub igst: Money,
    /// Creation timestamp.
    pub created_at: i64,
}

/// Totals of manual ITC reversals for a return period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItcReversalTotals {
    /// Number of reversal entries.
    pub count: i64,
    /// Central GST reversed.
    pub cgst: Money,
    /// State GST reversed.
    pub sgst: Money,
    /// Integrated GST reversed.
    pub igst: Money,
}

impl Database {
    /// Saves a manual ITC reversal for the active branch.
    ///
    /// When the draft names a supplier GSTIN and invoice number that match the
    /// latest archived 2B statement for the period, the entry links to that
    /// document so rule-based 4(B)(2) totals do not count it twice.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access, an
    /// [`StorageError::ItcReversal`] validation error, or a database error.
    pub async fn save_itc_reversal(
        &self,
        draft: &ItcReversalDraft,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let period = draft.period.trim();
        let supplier_gstin = draft
            .supplier_gstin
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let invoice_number = draft
            .invoice_number
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let document_label = draft.document_label.trim();
        let note = draft
            .note
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let source_document_id = match (supplier_gstin, invoice_number) {
            (Some(gstin), Some(invoice)) => {
                archive_document_id(&mut transaction, &context, period, gstin, invoice).await?
            }
            _ => None,
        };
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO itc_reversals
                (id, tenant_id, branch_id, period, source_document_id, document_label,
                 reason, note, cgst_paise, sgst_paise, igst_paise, created_by_user_id,
                 created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(period)
        .bind(source_document_id)
        .bind(document_label)
        .bind(draft.reason.code())
        .bind(note)
        .bind(draft.cgst.paise())
        .bind(draft.sgst.paise())
        .bind(draft.igst.paise())
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    /// Lists manual ITC reversals for one return period, newest first.
    ///
    /// # Errors
    ///
    /// Returns a period validation or database error.
    pub async fn itc_reversals(
        &self,
        period: &str,
    ) -> Result<Vec<ItcReversalRecord>, StorageError> {
        if !valid_gst_period(period) {
            return Err(dzybills_domain::GstReturnError::PeriodRange.into());
        }
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, period, source_document_id, document_label, reason, note,
                    cgst_paise, sgst_paise, igst_paise, created_at
             FROM itc_reversals
             WHERE branch_id = ? AND period = ?
             ORDER BY created_at DESC, id DESC",
        )
        .bind(&context.branch_id)
        .bind(period)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(map_reversal).collect()
    }

    /// Deletes a manual ITC reversal by identity. Returns whether a row was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access or a database error.
    pub async fn delete_itc_reversal(
        &self,
        id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<bool, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let deleted = sqlx::query("DELETE FROM itc_reversals WHERE id = ? AND branch_id = ?")
            .bind(id.trim())
            .bind(&context.branch_id)
            .execute(&self.pool)
            .await?;
        Ok(deleted.rows_affected() > 0)
    }

    /// Sums manual ITC reversals for one return period.
    ///
    /// # Errors
    ///
    /// Returns a period validation or database error.
    pub async fn itc_reversal_totals(
        &self,
        period: &str,
    ) -> Result<ItcReversalTotals, StorageError> {
        if !valid_gst_period(period) {
            return Err(dzybills_domain::GstReturnError::PeriodRange.into());
        }
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT COUNT(*) AS count,
                    COALESCE(SUM(cgst_paise), 0) AS cgst,
                    COALESCE(SUM(sgst_paise), 0) AS sgst,
                    COALESCE(SUM(igst_paise), 0) AS igst
             FROM itc_reversals
             WHERE branch_id = ? AND period = ?",
        )
        .bind(&context.branch_id)
        .bind(period)
        .fetch_one(&self.pool)
        .await?;
        Ok(ItcReversalTotals {
            count: row.try_get("count")?,
            cgst: Money::from_paise(row.try_get("cgst")?),
            sgst: Money::from_paise(row.try_get("sgst")?),
            igst: Money::from_paise(row.try_get("igst")?),
        })
    }
}

/// Maps a database row into a reversal record.
fn map_reversal(row: &sqlx::sqlite::SqliteRow) -> Result<ItcReversalRecord, StorageError> {
    let reason: String = row.try_get("reason")?;
    Ok(ItcReversalRecord {
        id: row.try_get("id")?,
        period: row.try_get("period")?,
        source_document_id: row.try_get("source_document_id")?,
        document_label: row.try_get("document_label")?,
        reason: ItcReversalReason::from_code(&reason).ok_or(StorageError::InventoryInconsistent)?,
        note: row.try_get("note")?,
        cgst: Money::from_paise(row.try_get("cgst_paise")?),
        sgst: Money::from_paise(row.try_get("sgst_paise")?),
        igst: Money::from_paise(row.try_get("igst_paise")?),
        created_at: row.try_get("created_at")?,
    })
}
