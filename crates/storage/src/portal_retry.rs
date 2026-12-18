//! Durable retry queue for failed e-way / IRP portal submissions and actions.

use dzybills_domain::Permission;
use sqlx::Row;
use uuid::Uuid;

use super::{BranchContext, Database, StorageError, current_timestamp};

/// The portal operation kinds tracked by the retry queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalRetryKind {
    /// E-way bill submission for an invoice.
    EwaySubmit,
    /// E-way bill cancellation action.
    EwayCancel,
    /// E-way bill Part B vehicle update action.
    EwayUpdatePartb,
    /// E-invoice (IRN) submission.
    IrpSubmit,
    /// E-invoice cancellation action.
    IrpCancel,
}

impl PortalRetryKind {
    /// Returns the stable database code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::EwaySubmit => "eway_submit",
            Self::EwayCancel => "eway_cancel",
            Self::EwayUpdatePartb => "eway_update_partb",
            Self::IrpSubmit => "irp_submit",
            Self::IrpCancel => "irp_cancel",
        }
    }

    /// Parses a stored code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "eway_submit" => Some(Self::EwaySubmit),
            "eway_cancel" => Some(Self::EwayCancel),
            "eway_update_partb" => Some(Self::EwayUpdatePartb),
            "irp_submit" => Some(Self::IrpSubmit),
            "irp_cancel" => Some(Self::IrpCancel),
            _ => None,
        }
    }

    /// Returns the display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EwaySubmit => "E-way submit",
            Self::EwayCancel => "E-way cancel",
            Self::EwayUpdatePartb => "E-way Part B update",
            Self::IrpSubmit => "E-invoice submit",
            Self::IrpCancel => "E-invoice cancel",
        }
    }
}

/// One queued portal retry that still needs attention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalRetryRecord {
    /// The queue row identity.
    pub id: String,
    /// The portal operation kind.
    pub kind: PortalRetryKind,
    /// The invoice number the operation belongs to.
    pub invoice_number: String,
    /// Failed attempts recorded so far.
    pub attempts: i64,
    /// Unix timestamp when the next automatic attempt is due.
    pub next_attempt_at: i64,
    /// `pending` or `abandoned`.
    pub status: String,
    /// The latest portal error message.
    pub last_error: Option<String>,
}

/// Counts for one retry pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PortalRetryReport {
    /// Rows attempted in this pass.
    pub attempted: i64,
    /// Rows accepted by the portal.
    pub submitted: i64,
    /// Rows that failed again and remain pending.
    pub failed: i64,
    /// Rows that reached the attempt cap and were abandoned.
    pub abandoned: i64,
}

const MAX_ATTEMPTS: i64 = 8;
const RETRY_LIMIT: i64 = 50;

/// Delay before the next retry after `attempts` failures.
fn backoff_seconds(attempts: i64) -> i64 {
    match attempts {
        ..=1 => 60,
        2 => 300,
        3 => 900,
        4 => 3_600,
        _ => 21_600,
    }
}

impl Database {
    /// Records a failed immediate portal attempt and schedules a retry.
    pub(crate) async fn enqueue_portal_retry(
        &self,
        context: &BranchContext,
        invoice_id: &str,
        kind: PortalRetryKind,
        request_json: &str,
        error: Option<&str>,
        now: i64,
    ) -> Result<(), StorageError> {
        let existing: Option<(String, i64, String)> = sqlx::query_as(
            "SELECT id, attempts, status FROM portal_retry_queue
             WHERE branch_id = ? AND invoice_id = ? AND kind = ?",
        )
        .bind(&context.branch_id)
        .bind(invoice_id)
        .bind(kind.code())
        .fetch_optional(&self.pool)
        .await?;
        let attempts = match existing.as_ref() {
            Some((_, attempts, status)) if status != "submitted" => attempts.saturating_add(1),
            _ => 1,
        };
        let status = if attempts >= MAX_ATTEMPTS {
            "abandoned"
        } else {
            "pending"
        };
        let next_at = now.saturating_add(backoff_seconds(attempts));
        let error = error.map(str::trim).filter(|text| !text.is_empty());
        if let Some((id, _, _)) = existing {
            sqlx::query(
                "UPDATE portal_retry_queue
                 SET request_json = ?, attempts = ?, next_attempt_at = ?, status = ?,
                     last_error = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(request_json)
            .bind(attempts)
            .bind(next_at)
            .bind(status)
            .bind(error)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO portal_retry_queue
                    (id, tenant_id, branch_id, invoice_id, kind, request_json, attempts,
                     next_attempt_at, status, last_error, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&context.tenant_id)
            .bind(&context.branch_id)
            .bind(invoice_id)
            .bind(kind.code())
            .bind(request_json)
            .bind(attempts)
            .bind(next_at)
            .bind(status)
            .bind(error)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    /// Marks any queued retry for this operation as accepted by the portal.
    pub(crate) async fn mark_portal_retry_submitted(
        &self,
        context: &BranchContext,
        invoice_id: &str,
        kind: PortalRetryKind,
        now: i64,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE portal_retry_queue
             SET status = 'submitted', last_error = NULL, attempts = attempts + 1,
                 next_attempt_at = ?, updated_at = ?
             WHERE branch_id = ? AND invoice_id = ? AND kind = ? AND status != 'submitted'",
        )
        .bind(now)
        .bind(now)
        .bind(&context.branch_id)
        .bind(invoice_id)
        .bind(kind.code())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Lists queued portal retries that still need attention (pending or abandoned).
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access or a database error.
    pub async fn portal_retry_queue(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<PortalRetryRecord>, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT q.id, q.kind, i.invoice_number, q.attempts, q.next_attempt_at,
                    q.status, q.last_error
             FROM portal_retry_queue q
             JOIN invoices i ON i.id = q.invoice_id
             WHERE q.branch_id = ? AND q.status != 'submitted'
             ORDER BY q.created_at DESC, q.rowid DESC",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(map_retry).collect()
    }

    /// Processes queued portal retries whose backoff has elapsed.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access or a database error.
    pub async fn retry_due_portal_operations(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<PortalRetryReport, StorageError> {
        self.retry_portal_operations(actor_user_id, false).await
    }

    /// Resets pending and abandoned retries to due now, then processes them.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access or a database error.
    pub async fn retry_portal_operations_now(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<PortalRetryReport, StorageError> {
        self.retry_portal_operations(actor_user_id, true).await
    }

    async fn retry_portal_operations(
        &self,
        actor_user_id: Option<&str>,
        include_all: bool,
    ) -> Result<PortalRetryReport, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        if include_all {
            sqlx::query(
                "UPDATE portal_retry_queue
                 SET attempts = 0, next_attempt_at = ?, status = 'pending', updated_at = ?
                 WHERE branch_id = ? AND status IN ('pending', 'abandoned')",
            )
            .bind(now)
            .bind(now)
            .bind(&context.branch_id)
            .execute(&self.pool)
            .await?;
        }
        let rows = sqlx::query(
            "SELECT id, invoice_id, kind, request_json, attempts
             FROM portal_retry_queue
             WHERE branch_id = ? AND status = 'pending' AND next_attempt_at <= ?
             ORDER BY created_at, rowid LIMIT ?",
        )
        .bind(&context.branch_id)
        .bind(now)
        .bind(RETRY_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        let mut report = PortalRetryReport::default();
        for row in &rows {
            let id: String = row.try_get("id")?;
            let invoice_id: String = row.try_get("invoice_id")?;
            let kind_code: String = row.try_get("kind")?;
            let request_json: String = row.try_get("request_json")?;
            let attempts: i64 = row.try_get("attempts")?;
            let Some(kind) = PortalRetryKind::from_code(&kind_code) else {
                continue;
            };
            report.attempted += 1;
            let outcome = self
                .execute_portal_retry(&context, &invoice_id, kind, &request_json)
                .await?;
            let attempt_now = current_timestamp()?;
            match outcome {
                Ok(()) => {
                    sqlx::query(
                        "UPDATE portal_retry_queue
                         SET status = 'submitted', attempts = ?, last_error = NULL,
                             next_attempt_at = ?, updated_at = ?
                         WHERE id = ?",
                    )
                    .bind(attempts.saturating_add(1))
                    .bind(attempt_now)
                    .bind(attempt_now)
                    .bind(&id)
                    .execute(&self.pool)
                    .await?;
                    report.submitted += 1;
                }
                Err(message) => {
                    let attempts = attempts.saturating_add(1);
                    let abandoned = attempts >= MAX_ATTEMPTS;
                    let status = if abandoned { "abandoned" } else { "pending" };
                    let next_at = attempt_now.saturating_add(backoff_seconds(attempts));
                    sqlx::query(
                        "UPDATE portal_retry_queue
                         SET status = ?, attempts = ?, last_error = ?, next_attempt_at = ?,
                             updated_at = ?
                         WHERE id = ?",
                    )
                    .bind(status)
                    .bind(attempts)
                    .bind(&message)
                    .bind(next_at)
                    .bind(attempt_now)
                    .bind(&id)
                    .execute(&self.pool)
                    .await?;
                    if abandoned {
                        report.abandoned += 1;
                    } else {
                        report.failed += 1;
                    }
                }
            }
        }
        Ok(report)
    }

    async fn execute_portal_retry(
        &self,
        context: &BranchContext,
        invoice_id: &str,
        kind: PortalRetryKind,
        request_json: &str,
    ) -> Result<Result<(), String>, StorageError> {
        match kind {
            PortalRetryKind::EwaySubmit
            | PortalRetryKind::EwayCancel
            | PortalRetryKind::EwayUpdatePartb => {
                self.retry_eway_queued(context, invoice_id, kind, request_json)
                    .await
            }
            PortalRetryKind::IrpSubmit | PortalRetryKind::IrpCancel => {
                self.retry_irp_queued(context, invoice_id, kind, request_json)
                    .await
            }
        }
    }
}

fn map_retry(row: &sqlx::sqlite::SqliteRow) -> Result<PortalRetryRecord, StorageError> {
    let kind: String = row.try_get("kind")?;
    Ok(PortalRetryRecord {
        id: row.try_get("id")?,
        kind: PortalRetryKind::from_code(&kind).ok_or(StorageError::InventoryInconsistent)?,
        invoice_number: row.try_get("invoice_number")?,
        attempts: row.try_get("attempts")?,
        next_attempt_at: row.try_get("next_attempt_at")?,
        status: row.try_get("status")?,
        last_error: row.try_get("last_error")?,
    })
}
