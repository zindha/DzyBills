//! Durable local synchronization outbox and conflict handling.

use std::sync::{Arc, Mutex};

use dzybills_domain::{
    BusinessDate, Money, Permission, StockMovementKind, SyncConflict, SyncConflictResolution,
    SyncEvent, SyncStatus, commission_amount, fiscal_year_label, fiscal_year_start,
};
use sqlx::{Row, Sqlite, Transaction};
use uuid::Uuid;

use super::inventory::{Movement, insert_movement, record_audit};
use super::{BranchContext, Database, StorageError, current_timestamp};

/// A transport seam for sending already-committed local events.
pub trait SyncTransport {
    /// Sends one event, returning a retryable error description on failure.
    ///
    /// # Errors
    ///
    /// Returns a transport failure when the event could not be accepted.
    fn send(&self, event: &SyncEvent) -> Result<(), String>;
}

/// A process-local transport used for exercising the outbox without networking.
#[derive(Debug, Clone, Default)]
pub struct LoopbackTransport {
    events: Arc<Mutex<Vec<SyncEvent>>>,
}

impl LoopbackTransport {
    /// Returns the events received by this loopback instance.
    ///
    /// # Errors
    ///
    /// Returns an error if the internal event list was poisoned.
    pub fn received(&self) -> Result<Vec<SyncEvent>, String> {
        self.events
            .lock()
            .map(|events| events.clone())
            .map_err(|_| "loopback event store is unavailable".to_owned())
    }
}

impl SyncTransport for LoopbackTransport {
    fn send(&self, event: &SyncEvent) -> Result<(), String> {
        self.events
            .lock()
            .map_err(|_| "loopback event store is unavailable".to_owned())?
            .push(event.clone());
        Ok(())
    }
}

/// The result of handling an incoming remote event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteApplyOutcome {
    /// The event was accepted into the local applied-event ledger.
    Applied,
    /// The event identity was already recorded, so no duplicate work occurred.
    AlreadyApplied,
    /// A local finalized entity differs and requires explicit resolution.
    Conflict,
}

impl Database {
    /// Lists pending or failed outbox events for the active tenant.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without audit/sync access or a
    /// database error when the outbox cannot be read.
    pub async fn pending_sync_events(
        &self,
        actor_user_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SyncEvent>, StorageError> {
        self.require_audit_or_sync(actor_user_id).await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT event_id, tenant_id, branch_id, terminal_id, entity_type, entity_id,
                    operation, payload_json, status, attempts, last_error, created_at,
                    sent_at, applied_at
             FROM sync_outbox WHERE tenant_id = ? AND status IN ('pending', 'failed')
             ORDER BY created_at, event_id LIMIT ?",
        )
        .bind(&context.tenant_id)
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(sync_event_from_row).collect()
    }

    /// Sends pending events through the selected transport and records attempts.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without sync access or a database
    /// error. Transport failures are recorded per event and do not abort later
    /// sends.
    pub async fn sync_pending<T: SyncTransport>(
        &self,
        transport: &T,
        actor_user_id: Option<&str>,
        limit: i64,
    ) -> Result<usize, StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        let events = self.pending_sync_events(actor_user_id, limit).await?;
        let mut sent = 0;
        for event in events {
            match transport.send(&event) {
                Ok(()) => {
                    self.mark_sync_event_sent(&event.event_id, actor_user_id)
                        .await?;
                    sent += 1;
                }
                Err(error) => {
                    self.mark_sync_event_failed(&event.event_id, &error, actor_user_id)
                        .await?;
                }
            }
        }
        Ok(sent)
    }

    /// Marks an outbox event sent and increments its attempt count.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::SyncRecordNotFound`] when the event is missing,
    /// [`StorageError::Forbidden`] without sync access, or a database error.
    pub async fn mark_sync_event_sent(
        &self,
        event_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let result = sqlx::query(
            "UPDATE sync_outbox SET status = 'sent', attempts = attempts + 1,
                    last_error = NULL, sent_at = ?
             WHERE event_id = ? AND tenant_id = ? AND status IN ('pending', 'failed')",
        )
        .bind(now)
        .bind(event_id)
        .bind(&context.tenant_id)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(StorageError::SyncRecordNotFound);
        }
        Ok(())
    }

    /// Marks an outbox event failed and increments its attempt count.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::SyncRecordNotFound`] when the event is missing,
    /// [`StorageError::Forbidden`] without sync access, or a database error.
    pub async fn mark_sync_event_failed(
        &self,
        event_id: &str,
        error: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        let context = self.branch_context().await?;
        let result = sqlx::query(
            "UPDATE sync_outbox SET status = 'failed', attempts = attempts + 1,
                    last_error = ?, sent_at = NULL
             WHERE event_id = ? AND tenant_id = ? AND status IN ('pending', 'failed')",
        )
        .bind(error.trim())
        .bind(event_id)
        .bind(&context.tenant_id)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(StorageError::SyncRecordNotFound);
        }
        Ok(())
    }

    /// Applies a remote event once, retaining finalized financial conflicts for review.
    ///
    /// Financial entities are never overwritten by last-write-wins. This local
    /// foundation records an accepted remote event in the applied-event ledger;
    /// domain-specific materialization can be added behind the same boundary.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without sync access, a validation
    /// error for malformed events, or a database error.
    #[expect(
        clippy::too_many_lines,
        reason = "one transaction validates, conflict-checks, applies and mirrors the remote event"
    )]
    pub async fn apply_remote_event(
        &self,
        event: &SyncEvent,
        actor_user_id: Option<&str>,
    ) -> Result<RemoteApplyOutcome, StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        event.validate()?;
        let context = self.branch_context().await?;
        if event.tenant_id != context.tenant_id {
            return Err(StorageError::BranchNotFound);
        }
        let valid_branch: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM branches WHERE id = ? AND tenant_id = ?")
                .bind(&event.branch_id)
                .bind(&event.tenant_id)
                .fetch_optional(&self.pool)
                .await?;
        if valid_branch.is_none() {
            return Err(StorageError::BranchNotFound);
        }
        if let Some(terminal_id) = event.terminal_id.as_deref() {
            let valid_terminal: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM terminals t
                 JOIN branches b ON b.id = t.branch_id
                 WHERE t.id = ? AND t.branch_id = ? AND b.tenant_id = ?",
            )
            .bind(terminal_id)
            .bind(&event.branch_id)
            .bind(&event.tenant_id)
            .fetch_optional(&self.pool)
            .await?;
            if valid_terminal.is_none() {
                return Err(StorageError::BranchNotFound);
            }
        }
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM sync_outbox WHERE event_id = ? AND tenant_id = ?")
                .bind(&event.event_id)
                .bind(&context.tenant_id)
                .fetch_optional(&self.pool)
                .await?;
        if existing.is_some() {
            return Ok(RemoteApplyOutcome::AlreadyApplied);
        }
        let existing_conflict: Option<String> = sqlx::query_scalar(
            "SELECT resolution FROM sync_conflicts WHERE event_id = ? AND tenant_id = ?",
        )
        .bind(&event.event_id)
        .bind(&context.tenant_id)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(resolution) = existing_conflict {
            return Ok(existing_conflict_outcome(&resolution));
        }

        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let local = sqlx::query(
            "SELECT payload_json FROM sync_outbox
             WHERE tenant_id = ? AND entity_type = ? AND entity_id = ?
               AND status != 'applied'
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&context.tenant_id)
        .bind(&event.entity_type)
        .bind(&event.entity_id)
        .fetch_optional(&mut *transaction)
        .await?;
        // Lifecycle follow-ups (a later update/delete for an entity this
        // terminal created) legitimately carry a different payload than the
        // local create still sitting in the outbox as sent/pending; they
        // apply in cursor order instead of conflicting.
        let lifecycle_follow_up = matches!(
            (event.entity_type.as_str(), event.operation.as_str()),
            (
                "medicine"
                    | "customer"
                    | "doctor"
                    | "batch"
                    | "cash_reconciliation"
                    | "promise_order"
                    | "stock_transfer",
                "update"
            ) | ("expense", "delete")
        );
        if let Some(local) = local {
            let local_payload: String = local.try_get("payload_json")?;
            let local_value = serde_json::from_str::<serde_json::Value>(&local_payload)
                .map_err(|_| StorageError::InventoryInconsistent)?;
            let remote_value = serde_json::from_str::<serde_json::Value>(&event.payload_json)
                .map_err(|_| StorageError::InventoryInconsistent)?;
            if local_value != remote_value && !lifecycle_follow_up {
                sqlx::query(
                    "INSERT INTO sync_conflicts
                        (id, event_id, tenant_id, branch_id, terminal_id, entity_type, entity_id, operation,
                         local_payload_json, remote_payload_json, resolution, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&event.event_id)
                .bind(&event.tenant_id)
                .bind(&event.branch_id)
                .bind(&event.terminal_id)
                .bind(&event.entity_type)
                .bind(&event.entity_id)
                .bind(&event.operation)
                .bind(&local_payload)
                .bind(&event.payload_json)
                .bind(now)
                .execute(&mut *transaction)
                .await?;
                transaction.commit().await?;
                return Ok(RemoteApplyOutcome::Conflict);
            }
        }
        insert_outbox_event(&mut transaction, event, SyncStatus::Applied, now, Some(now)).await?;
        match (event.entity_type.as_str(), event.operation.as_str()) {
            ("invoice", "create") => {
                insert_bootstrap_invoice(&mut transaction, event, now).await?;
                apply_invoice_live(&mut transaction, &context, event, now).await?;
            }
            ("customer_return", "create") => {
                insert_bootstrap_customer_return(&mut transaction, event, now).await?;
                apply_customer_return_live(&mut transaction, &context, event, now).await?;
            }
            ("purchase_bill", "create") => {
                insert_bootstrap_purchase_bill(&mut transaction, event, now).await?;
                apply_purchase_bill_live(&mut transaction, &context, event, now).await?;
            }
            ("stock_receipt", "create") => {
                apply_stock_receipt_live(&mut transaction, &context, event, now).await?;
            }
            ("supplier_return", "update") => {
                apply_supplier_return_live(&mut transaction, &context, event, now).await?;
            }
            ("stock_audit", "create") => {
                insert_bootstrap_stock_audit(&mut transaction, event, now).await?;
                apply_stock_audit_live(&mut transaction, &context, event, now).await?;
            }
            ("customer_payment", "create") => {
                apply_customer_payment_live(&mut transaction, &context, event, "payment").await?;
            }
            ("customer_opening_balance", "create") => {
                apply_customer_payment_live(&mut transaction, &context, event, "opening").await?;
            }
            ("supplier_payment", "create") => {
                apply_supplier_payment_live(&mut transaction, &context, event).await?;
            }
            ("doctor_payout", "create") => {
                apply_doctor_payout_live(&mut transaction, &context, event).await?;
            }
            ("stock_transfer", "create") => {
                apply_transfer_create_live(&mut transaction, &context, event, now).await?;
            }
            ("stock_transfer", "update") => {
                apply_transfer_update_live(&mut transaction, &context, event, now).await?;
            }
            ("expense", "create") => {
                apply_expense_live(&mut transaction, &context, event).await?;
            }
            ("expense", "delete") => {
                apply_expense_delete_live(&mut transaction, &context, event).await?;
            }
            ("cash_reconciliation", "create" | "update") => {
                apply_cash_reconciliation_live(&mut transaction, &context, event).await?;
            }
            ("promise_order", "create" | "update") => {
                apply_promise_order_live(&mut transaction, &context, event).await?;
            }
            ("medicine", "create" | "update") => {
                apply_medicine_master(&mut transaction, event, now).await?;
            }
            ("customer", "create" | "update") => {
                apply_customer_master(&mut transaction, event, now).await?;
            }
            ("supplier", "create") => {
                apply_supplier_master(&mut transaction, event, now).await?;
            }
            ("doctor", "create" | "update") => {
                apply_doctor_master(&mut transaction, event, now).await?;
            }
            ("batch", "create" | "update") => {
                apply_batch_master(&mut transaction, event, now).await?;
            }
            _ => {}
        }
        transaction.commit().await?;
        Ok(RemoteApplyOutcome::Applied)
    }

    /// Returns the number of read-only bootstrap invoice mirrors.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without sync access or a database error.
    pub async fn bootstrap_invoice_count(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<i64, StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        let context = self.branch_context().await?;
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM bootstrap_invoices WHERE tenant_id = ?")
                .bind(&context.tenant_id)
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// Advances a branch/terminal cursor without moving it backwards.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without sync access or a database
    /// error when the cursor cannot be saved.
    pub async fn advance_sync_cursor(
        &self,
        branch_id: Option<&str>,
        terminal_id: Option<&str>,
        cursor: i64,
        actor_user_id: Option<&str>,
    ) -> Result<i64, StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        let context = self.branch_context().await?;
        if cursor < 0 {
            return Err(dzybills_domain::SyncError::InvalidCursor.into());
        }
        let branch_id = branch_id.unwrap_or(&context.branch_id);
        let valid_branch: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM branches WHERE id = ? AND tenant_id = ?")
                .bind(branch_id)
                .bind(&context.tenant_id)
                .fetch_optional(&self.pool)
                .await?;
        if valid_branch.is_none() {
            return Err(StorageError::BranchNotFound);
        }
        if let Some(terminal_id) = terminal_id {
            let valid_terminal: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM terminals t
                 JOIN branches b ON b.id = t.branch_id
                 WHERE t.id = ? AND t.branch_id = ? AND b.tenant_id = ?",
            )
            .bind(terminal_id)
            .bind(branch_id)
            .bind(&context.tenant_id)
            .fetch_optional(&self.pool)
            .await?;
            if valid_terminal.is_none() {
                return Err(StorageError::BranchNotFound);
            }
        }
        let scope_key = format!(
            "{}:{}:{}",
            context.tenant_id,
            branch_id,
            terminal_id.unwrap_or("*")
        );
        let now = current_timestamp()?;
        let value: i64 = sqlx::query_scalar(
            "INSERT INTO sync_cursors
                (scope_key, tenant_id, branch_id, terminal_id, cursor_value, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(scope_key) DO UPDATE SET
                cursor_value = MAX(sync_cursors.cursor_value, excluded.cursor_value),
                updated_at = excluded.updated_at
             RETURNING cursor_value",
        )
        .bind(scope_key)
        .bind(&context.tenant_id)
        .bind(branch_id)
        .bind(terminal_id)
        .bind(cursor)
        .bind(now)
        .fetch_one(&self.pool)
        .await?;
        Ok(value)
    }

    /// Reads the current cursor for a branch/terminal scope.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without sync access or a database error.
    pub async fn sync_cursor(
        &self,
        branch_id: Option<&str>,
        terminal_id: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<Option<i64>, StorageError> {
        self.require_audit_or_sync(actor_user_id).await?;
        let context = self.branch_context().await?;
        let key = format!(
            "{}:{}:{}",
            context.tenant_id,
            branch_id.unwrap_or(&context.branch_id),
            terminal_id.unwrap_or("*")
        );
        Ok(
            sqlx::query_scalar("SELECT cursor_value FROM sync_cursors WHERE scope_key = ?")
                .bind(key)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    /// Lists unresolved and resolved conflicts for the active tenant.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without sync access or a database error.
    pub async fn sync_conflicts(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<SyncConflict>, StorageError> {
        self.require_audit_or_sync(actor_user_id).await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, event_id, tenant_id, branch_id, terminal_id, entity_type, entity_id, operation,
                    local_payload_json, remote_payload_json, resolution, created_at, resolved_at
             FROM sync_conflicts WHERE tenant_id = ?
             ORDER BY CASE resolution WHEN 'pending' THEN 0 ELSE 1 END, created_at DESC",
        )
        .bind(&context.tenant_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(conflict_from_row).collect()
    }

    /// Records a human-selected resolution for one conflict.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::SyncConflictResolved`] for an already resolved
    /// record, [`StorageError::SyncRecordNotFound`] when it is missing, or a
    /// database error.
    #[expect(
        clippy::too_many_lines,
        reason = "conflict state, applied event, and audit row must be persisted in one transaction"
    )]
    pub async fn resolve_sync_conflict(
        &self,
        conflict_id: &str,
        resolution: SyncConflictResolution,
        merged_payload_json: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Sync)
            .await?;
        if resolution == SyncConflictResolution::Pending {
            return Err(StorageError::SyncConflictResolved);
        }
        if resolution == SyncConflictResolution::Merged
            && merged_payload_json.is_none_or(|payload| {
                serde_json::from_str::<serde_json::Value>(payload)
                    .map_or(true, |value| !value.is_object() && !value.is_array())
            })
        {
            return Err(StorageError::InvalidMergedPayload);
        }
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT event_id, resolution, operation FROM sync_conflicts
             WHERE id = ? AND tenant_id = ?",
        )
        .bind(conflict_id)
        .bind(&context.tenant_id)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(StorageError::SyncRecordNotFound)?;
        let previous: String = row.try_get("resolution")?;
        if previous != "pending" {
            return Err(StorageError::SyncConflictResolved);
        }
        sqlx::query("UPDATE sync_conflicts SET resolution = ?, resolved_at = ? WHERE id = ?")
            .bind(resolution.code())
            .bind(now)
            .bind(conflict_id)
            .execute(&mut *transaction)
            .await?;
        if resolution == SyncConflictResolution::Remote
            || resolution == SyncConflictResolution::Merged
        {
            let event_id: String = row.try_get("event_id")?;
            let remote = sqlx::query(
                "SELECT tenant_id, branch_id, terminal_id, entity_type, entity_id,
                        operation, payload_json, status, attempts, last_error,
                        created_at, sent_at, applied_at
                 FROM sync_outbox WHERE event_id = ? AND tenant_id = ?",
            )
            .bind(&event_id)
            .bind(&context.tenant_id)
            .fetch_optional(&mut *transaction)
            .await?;
            if remote.is_none() {
                let conflict = sqlx::query(
                    "SELECT branch_id, terminal_id, entity_type, entity_id, operation, remote_payload_json
                     FROM sync_conflicts WHERE id = ?",
                )
                .bind(conflict_id)
                .fetch_one(&mut *transaction)
                .await?;
                let event = SyncEvent {
                    event_id,
                    tenant_id: context.tenant_id.clone(),
                    branch_id: conflict.try_get("branch_id")?,
                    terminal_id: conflict.try_get("terminal_id")?,
                    entity_type: conflict.try_get("entity_type")?,
                    entity_id: conflict.try_get("entity_id")?,
                    operation: conflict.try_get("operation")?,
                    payload_json: merged_payload_json
                        .map(str::to_owned)
                        .unwrap_or(conflict.try_get("remote_payload_json")?),
                    status: SyncStatus::Applied,
                    attempts: 0,
                    last_error: None,
                    created_at: now,
                    sent_at: None,
                    applied_at: Some(now),
                };
                event.validate()?;
                insert_outbox_event(
                    &mut transaction,
                    &event,
                    SyncStatus::Applied,
                    now,
                    Some(now),
                )
                .await?;
            }
        }
        record_audit(
            &mut *transaction,
            &context,
            "SYNC_CONFLICT_RESOLVED",
            "sync_conflict",
            conflict_id,
            &serde_json::json!({
                "resolution": resolution.code(),
                "event_id": row.try_get::<String, _>("event_id")?,
            })
            .to_string(),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}

async fn insert_bootstrap_invoice(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
    sqlx::query(
        "INSERT OR IGNORE INTO bootstrap_invoices
            (event_id, tenant_id, branch_id, invoice_id, invoice_number, payment_mode,
             taxable_paise, cgst_paise, sgst_paise, igst_paise, round_off_paise,
             total_paise, source_created_at, payload_json, materialized_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&event.entity_id)
    .bind(text("invoice_number"))
    .bind(text("payment_mode"))
    .bind(number("taxable_paise"))
    .bind(number("cgst_paise"))
    .bind(number("sgst_paise"))
    .bind(number("igst_paise"))
    .bind(number("round_off_paise"))
    .bind(number("total_paise"))
    .bind(number("created_at"))
    .bind(&event.payload_json)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    if let Some(lines) = value.get("lines").and_then(serde_json::Value::as_array) {
        for (index, line) in lines.iter().enumerate() {
            let line_text = |key: &str| line.get(key).and_then(serde_json::Value::as_str);
            let line_number = |key: &str| line.get(key).and_then(serde_json::Value::as_i64);
            sqlx::query(
                "INSERT OR IGNORE INTO bootstrap_invoice_lines
                    (id, event_id, line_index, medicine_id, batch_id, medicine_name,
                     batch_number, expiry, units, free_units, unit_price_paise,
                     taxable_paise, cgst_paise, sgst_paise, igst_paise, total_paise)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(format!("{}:{index}", event.event_id))
            .bind(&event.event_id)
            .bind(i64::try_from(index).unwrap_or(i64::MAX))
            .bind(line_text("medicine_id"))
            .bind(line_text("batch_id"))
            .bind(line_text("medicine_name"))
            .bind(line_text("batch_number"))
            .bind(line_text("expiry"))
            .bind(line_number("units"))
            .bind(line_number("free_units"))
            .bind(line_number("unit_price_paise"))
            .bind(line_number("taxable_paise"))
            .bind(line_number("cgst_paise"))
            .bind(line_number("sgst_paise"))
            .bind(line_number("igst_paise"))
            .bind(line_number("total_paise"))
            .execute(&mut **transaction)
            .await?;
        }
    }
    Ok(())
}

async fn apply_medicine_master(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let required_text = |key: &str| -> Result<String, StorageError> {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .ok_or(StorageError::InventoryInconsistent)
    };
    let optional_text = |key: &str| -> Option<String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let required_number = |key: &str| -> Result<i64, StorageError> {
        value
            .get(key)
            .and_then(serde_json::Value::as_i64)
            .ok_or(StorageError::InventoryInconsistent)
    };
    let created_at = value
        .get("created_at")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(now);
    sqlx::query(
        "INSERT INTO medicines
            (id, tenant_id, branch_id, name, generic_name, manufacturer, strength,
             dosage_form, schedule, hsn_code, gst_rate, units_per_strip, strips_per_box,
             reorder_level_units, rack, bin, ptr_per_unit_paise, is_active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name, generic_name = excluded.generic_name,
             manufacturer = excluded.manufacturer, strength = excluded.strength,
             dosage_form = excluded.dosage_form, schedule = excluded.schedule,
             hsn_code = excluded.hsn_code, gst_rate = excluded.gst_rate,
             units_per_strip = excluded.units_per_strip, strips_per_box = excluded.strips_per_box,
             reorder_level_units = excluded.reorder_level_units, rack = excluded.rack,
             bin = excluded.bin, ptr_per_unit_paise = excluded.ptr_per_unit_paise,
             updated_at = excluded.updated_at",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(required_text("name")?)
    .bind(optional_text("generic_name"))
    .bind(optional_text("manufacturer"))
    .bind(optional_text("strength"))
    .bind(required_text("dosage_form")?)
    .bind(required_text("schedule")?)
    .bind(required_text("hsn_code")?)
    .bind(required_number("gst_rate_percent")?)
    .bind(required_number("units_per_strip")?)
    .bind(required_number("strips_per_box")?)
    .bind(required_number("reorder_level_units")?)
    .bind(optional_text("rack"))
    .bind(optional_text("bin"))
    .bind(
        value
            .get("ptr_per_unit_paise")
            .and_then(serde_json::Value::as_i64),
    )
    .bind(created_at)
    .bind(now)
    .execute(&mut **transaction)
    .await?;

    sqlx::query("DELETE FROM medicine_barcodes WHERE medicine_id = ? AND branch_id = ?")
        .bind(&event.entity_id)
        .bind(&event.branch_id)
        .execute(&mut **transaction)
        .await?;
    if let Some(codes) = value.get("barcodes").and_then(serde_json::Value::as_array) {
        for code in codes {
            if let Some(code) = code.as_str().filter(|text| !text.trim().is_empty()) {
                sqlx::query(
                    "INSERT OR IGNORE INTO medicine_barcodes (branch_id, barcode, medicine_id, created_at)
                     VALUES (?, ?, ?, ?)",
                )
                .bind(&event.branch_id)
                .bind(code.trim())
                .bind(&event.entity_id)
                .bind(now)
                .execute(&mut **transaction)
                .await?;
            }
        }
    }
    Ok(())
}

fn payload_text<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn payload_required_text(value: &serde_json::Value, key: &str) -> Result<String, StorageError> {
    payload_text(value, key)
        .map(str::to_owned)
        .ok_or(StorageError::InventoryInconsistent)
}

fn payload_number(value: &serde_json::Value, key: &str) -> Result<i64, StorageError> {
    value
        .get(key)
        .and_then(serde_json::Value::as_i64)
        .ok_or(StorageError::InventoryInconsistent)
}

fn payload_optional_number(value: &serde_json::Value, key: &str) -> Option<i64> {
    value.get(key).and_then(serde_json::Value::as_i64)
}

fn payload_bool(value: &serde_json::Value, key: &str) -> bool {
    match value.get(key) {
        Some(serde_json::Value::Bool(flag)) => *flag,
        Some(serde_json::Value::Number(number)) => number.as_i64().is_some_and(|v| v != 0),
        _ => false,
    }
}

async fn apply_customer_master(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let phone = payload_text(&value, "phone").unwrap_or_default();
    if !phone.is_empty() {
        let conflict: Option<String> = sqlx::query_scalar(
            "SELECT id FROM customers WHERE branch_id = ? AND phone = ? AND id != ?",
        )
        .bind(&event.branch_id)
        .bind(phone)
        .bind(&event.entity_id)
        .fetch_optional(&mut **transaction)
        .await?;
        if conflict.is_some() {
            return Ok(());
        }
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(now);
    sqlx::query(
        "INSERT INTO customers
            (id, tenant_id, branch_id, name, phone, address, gstin, account_type,
             trade_discount_bp, credit_limit_paise, minimum_order_paise, is_active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name, phone = excluded.phone, address = excluded.address,
             gstin = excluded.gstin, account_type = excluded.account_type,
             trade_discount_bp = excluded.trade_discount_bp,
             credit_limit_paise = excluded.credit_limit_paise,
             minimum_order_paise = excluded.minimum_order_paise,
             is_active = excluded.is_active, updated_at = excluded.updated_at",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(payload_required_text(&value, "name")?)
    .bind(phone)
    .bind(payload_text(&value, "address"))
    .bind(payload_text(&value, "gstin"))
    .bind(payload_required_text(&value, "account_type")?)
    .bind(payload_number(&value, "trade_discount_bp")?)
    .bind(payload_optional_number(&value, "credit_limit_paise"))
    .bind(payload_optional_number(&value, "minimum_order_paise"))
    .bind(i64::from(payload_bool(&value, "is_active")))
    .bind(created_at)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_supplier_master(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(now);
    sqlx::query(
        "INSERT INTO suppliers (id, tenant_id, branch_id, name, phone, gstin, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name, phone = excluded.phone, gstin = excluded.gstin,
             updated_at = excluded.updated_at",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(payload_required_text(&value, "name")?)
    .bind(payload_text(&value, "phone"))
    .bind(payload_text(&value, "gstin"))
    .bind(created_at)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_doctor_master(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let registration = payload_text(&value, "registration_number").unwrap_or_default();
    if !registration.is_empty() {
        let conflict: Option<String> = sqlx::query_scalar(
            "SELECT id FROM doctors WHERE branch_id = ? AND registration_number = ? AND id != ?",
        )
        .bind(&event.branch_id)
        .bind(registration)
        .bind(&event.entity_id)
        .fetch_optional(&mut **transaction)
        .await?;
        if conflict.is_some() {
            return Ok(());
        }
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(now);
    sqlx::query(
        "INSERT INTO doctors
            (id, tenant_id, branch_id, name, registration_number, specialty, phone,
             commission_bp, is_active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name, registration_number = excluded.registration_number,
             specialty = excluded.specialty, phone = excluded.phone,
             commission_bp = excluded.commission_bp, is_active = excluded.is_active,
             updated_at = excluded.updated_at",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(payload_required_text(&value, "name")?)
    .bind(registration)
    .bind(payload_text(&value, "specialty").unwrap_or_default())
    .bind(payload_text(&value, "phone").unwrap_or_default())
    .bind(payload_number(&value, "commission_bp")?)
    .bind(i64::from(payload_bool(&value, "is_active")))
    .bind(created_at)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_batch_master(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let medicine_id = payload_required_text(&value, "medicine_id")?;
    let medicine_exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM medicines WHERE id = ? AND branch_id = ? AND is_active = 1",
    )
    .bind(&medicine_id)
    .bind(&event.branch_id)
    .fetch_optional(&mut **transaction)
    .await?;
    if medicine_exists.is_none() {
        return Ok(());
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(now);
    sqlx::query(
        "INSERT INTO batches
            (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
             units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
             batch_number = excluded.batch_number, expiry_date = excluded.expiry_date,
             received_on = MIN(batches.received_on, excluded.received_on),
             units_received = MAX(batches.units_received, excluded.units_received),
             cost_per_unit_paise = excluded.cost_per_unit_paise,
             mrp_per_unit_paise = excluded.mrp_per_unit_paise,
             updated_at = excluded.updated_at",
    )
    .bind(&event.entity_id)
    .bind(&event.branch_id)
    .bind(&medicine_id)
    .bind(payload_required_text(&value, "batch_number")?)
    .bind(payload_required_text(&value, "expiry")?)
    .bind(payload_required_text(&value, "received_on")?)
    .bind(payload_number(&value, "units_received")?)
    .bind(payload_number(&value, "unit_cost_paise")?)
    .bind(payload_number(&value, "mrp_per_unit_paise")?)
    .bind(created_at)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn local_medicine_exists(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    medicine_id: &str,
) -> Result<bool, StorageError> {
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM medicines WHERE id = ? AND branch_id = ? AND is_active = 1",
    )
    .bind(medicine_id)
    .bind(branch_id)
    .fetch_optional(&mut **transaction)
    .await?;
    Ok(exists.is_some())
}

#[allow(clippy::too_many_arguments)]
async fn ensure_batch_for_stock(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    medicine_id: &str,
    batch_id: &str,
    batch_number: &str,
    expiry: &str,
    received_on: &str,
    cost_paise: i64,
    mrp_paise: i64,
    initial_received: i64,
    now: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO batches
            (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
             units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?)
         ON CONFLICT(id) DO NOTHING",
    )
    .bind(batch_id)
    .bind(branch_id)
    .bind(medicine_id)
    .bind(batch_number)
    .bind(expiry)
    .bind(received_on)
    .bind(initial_received)
    .bind(cost_paise)
    .bind(mrp_paise)
    .bind(now)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn increment_batch_stock(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    medicine_id: &str,
    batch_id: &str,
    units: i64,
    cost_paise: i64,
    mrp_paise: i64,
    reference: &str,
    now: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE batches SET units_on_hand = units_on_hand + ?, cost_per_unit_paise = ?,
             mrp_per_unit_paise = ?, updated_at = ? WHERE id = ?",
    )
    .bind(units)
    .bind(cost_paise)
    .bind(mrp_paise)
    .bind(now)
    .bind(batch_id)
    .execute(&mut **transaction)
    .await?;
    let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
        .bind(batch_id)
        .fetch_one(&mut **transaction)
        .await?;
    insert_movement(
        transaction,
        context,
        &Movement {
            medicine_id,
            batch_id,
            kind: StockMovementKind::Purchase,
            units_delta: units,
            units_after: on_hand,
            reference: Some(reference),
            actor_user_id: None,
        },
        now,
    )
    .await?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn apply_purchase_bill_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let invoice_number = payload_required_text(&value, "invoice_number")?;
    let invoice_date = payload_required_text(&value, "invoice_date")?;
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    // Live apply needs the supplier and every line medicine replicated
    // locally; otherwise the bootstrap mirror (written by the caller)
    // remains the record and stock effects wait for the masters.
    let supplier_id = payload_required_text(&value, "supplier_id")?;
    let lines = value
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .ok_or(StorageError::InventoryInconsistent)?;
    let supplier_exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM suppliers WHERE id = ? AND branch_id = ?")
            .bind(&supplier_id)
            .bind(&event.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if supplier_exists.is_none() {
        return Ok(());
    }
    for line in lines {
        let medicine_id = payload_required_text(line, "medicine_id")?;
        if !local_medicine_exists(transaction, &event.branch_id, &medicine_id).await? {
            return Ok(());
        }
    }
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO purchase_bills
            (id, tenant_id, branch_id, supplier_id, supplier_gstin, invoice_number,
             invoice_date, total_paise, tax_paise, grand_total_paise, notes,
             created_by_user_id, created_at, updated_at)
         VALUES (?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, NULL, ?, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&supplier_id)
    .bind(&invoice_number)
    .bind(&invoice_date)
    .bind(payload_number(&value, "total_paise")?)
    .bind(payload_number(&value, "tax_paise")?)
    .bind(payload_number(&value, "grand_total_paise")?)
    .bind(payload_text(&value, "notes"))
    .bind(created_at)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }
    for (index, line) in lines.iter().enumerate() {
        let medicine_id = payload_required_text(line, "medicine_id")?;
        let batch_id = payload_required_text(line, "batch_id")?;
        let batch_number = payload_required_text(line, "batch_number")?;
        let expiry = payload_required_text(line, "expiry")?;
        let units = payload_number(line, "units")?;
        let cost = payload_number(line, "unit_cost_paise")?;
        let mrp = payload_number(line, "mrp_paise")?;
        ensure_batch_for_stock(
            transaction,
            &event.branch_id,
            &medicine_id,
            &batch_id,
            &batch_number,
            &expiry,
            &invoice_date,
            cost,
            mrp,
            units,
            now,
        )
        .await?;
        let line_id = line
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| format!("{}:{index}", event.event_id), str::to_owned);
        sqlx::query(
            "INSERT OR IGNORE INTO purchase_bill_lines
                (id, purchase_bill_id, medicine_id, units, free_units, unit_cost_paise, mrp_paise,
                 batch_number, expiry_date, line_total_paise, gst_rate, inter_state,
                 taxable_paise, cgst_paise, sgst_paise, igst_paise, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(line_id)
        .bind(&event.entity_id)
        .bind(&medicine_id)
        .bind(units)
        .bind(payload_optional_number(line, "free_units").unwrap_or(0))
        .bind(cost)
        .bind(mrp)
        .bind(&batch_number)
        .bind(&expiry)
        .bind(payload_number(line, "line_total_paise")?)
        .bind(payload_number(line, "gst_rate")?)
        .bind(i64::from(payload_bool(line, "inter_state")))
        .bind(payload_number(line, "taxable_paise")?)
        .bind(payload_number(line, "cgst_paise")?)
        .bind(payload_number(line, "sgst_paise")?)
        .bind(payload_number(line, "igst_paise")?)
        .bind(now)
        .execute(&mut **transaction)
        .await?;
        increment_batch_stock(
            transaction,
            context,
            &medicine_id,
            &batch_id,
            units,
            cost,
            mrp,
            &invoice_number,
            now,
        )
        .await?;
    }
    Ok(())
}

async fn apply_stock_receipt_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let medicine_id = payload_required_text(&value, "medicine_id")?;
    if !local_medicine_exists(transaction, &event.branch_id, &medicine_id).await? {
        return Ok(());
    }
    let batch_id = payload_required_text(&value, "batch_id")?;
    let batch_number = payload_required_text(&value, "batch_number")?;
    let received_on = payload_text(&value, "received_on")
        .unwrap_or(&batch_number)
        .to_owned();
    ensure_batch_for_stock(
        transaction,
        &event.branch_id,
        &medicine_id,
        &batch_id,
        &batch_number,
        &payload_required_text(&value, "expiry")?,
        &received_on,
        payload_number(&value, "unit_cost_paise")?,
        payload_number(&value, "mrp_paise")?,
        payload_number(&value, "units")?,
        now,
    )
    .await?;
    let reference =
        payload_text(&value, "reference").map_or_else(|| batch_number.clone(), str::to_owned);
    increment_batch_stock(
        transaction,
        context,
        &medicine_id,
        &batch_id,
        payload_number(&value, "units")?,
        payload_number(&value, "unit_cost_paise")?,
        payload_number(&value, "mrp_paise")?,
        &reference,
        now,
    )
    .await?;
    Ok(())
}

async fn apply_supplier_return_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let medicine_id = payload_required_text(&value, "medicine_id")?;
    let batch_id = payload_required_text(&value, "batch_id")?;
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM batches WHERE id = ? AND branch_id = ?")
            .bind(&batch_id)
            .bind(&event.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if exists.is_none() {
        return Ok(());
    }
    let units_on_hand = payload_number(&value, "units_on_hand")?;
    sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
        .bind(units_on_hand)
        .bind(now)
        .bind(&batch_id)
        .execute(&mut **transaction)
        .await?;
    let reason = payload_text(&value, "reason");
    insert_movement(
        transaction,
        context,
        &Movement {
            medicine_id: &medicine_id,
            batch_id: &batch_id,
            kind: StockMovementKind::PurchaseReturn,
            units_delta: -payload_number(&value, "units")?,
            units_after: units_on_hand,
            reference: reason,
            actor_user_id: None,
        },
        now,
    )
    .await?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn apply_invoice_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    // Structurally non-materializable payloads (legacy/toy events without
    // invoice lines) stay mirror-only rather than stalling pull.
    let Some(lines) = value.get("lines").and_then(serde_json::Value::as_array) else {
        return Ok(());
    };
    if lines.is_empty() || payload_text(&value, "invoice_number").is_none() {
        return Ok(());
    }
    // Every line medicine must exist locally (masters replicate first);
    // otherwise the bootstrap mirror remains the only record.
    for line in lines {
        let medicine_id = payload_required_text(line, "medicine_id")?;
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM medicines WHERE id = ? AND branch_id = ?")
                .bind(&medicine_id)
                .bind(&event.branch_id)
                .fetch_optional(&mut **transaction)
                .await?;
        if exists.is_none() {
            return Ok(());
        }
    }

    // Legacy plain numbers can collide with a locally issued bill from
    // another terminal; disambiguate with the origin terminal's code.
    let raw_number = payload_required_text(&value, "invoice_number")?;
    let invoice_number = {
        let taken: Option<String> = sqlx::query_scalar(
            "SELECT id FROM invoices WHERE branch_id = ? AND invoice_number = ?",
        )
        .bind(&event.branch_id)
        .bind(&raw_number)
        .fetch_optional(&mut **transaction)
        .await?;
        match taken {
            Some(existing_id) if existing_id != event.entity_id => {
                let suffix = terminal_code_for_apply(transaction, event).await?;
                format!("{raw_number}-{suffix}")
            }
            _ => raw_number,
        }
    };

    let local_customer = resolve_local_customer(transaction, &event.branch_id, &value).await?;
    let local_doctor = resolve_local_doctor(transaction, &event.branch_id, &value).await?;
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    let invoice_date = match payload_text(&value, "invoice_date") {
        Some(date) => date.to_owned(),
        None => {
            sqlx::query_scalar::<_, String>("SELECT date(?, 'unixepoch')")
                .bind(created_at)
                .fetch_one(&mut **transaction)
                .await?
        }
    };
    let fiscal_year = payload_text(&value, "fiscal_year").map_or_else(
        || {
            let date = BusinessDate::parse(&invoice_date)
                .unwrap_or_else(|_| BusinessDate::parse("1970-01-01").expect("valid date"));
            fiscal_year_label(fiscal_year_start(date))
        },
        str::to_owned,
    );
    let payment_mode = payload_required_text(&value, "payment_mode")?;
    let taxable = payload_number(&value, "taxable_paise")?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO invoices
            (id, tenant_id, branch_id, terminal_id, invoice_number, fiscal_year,
             customer_name, customer_phone, doctor_name, prescription_number,
             payment_mode, taxable_paise, cgst_paise, sgst_paise, igst_paise,
             round_off_paise, total_paise, status, created_by_user_id, created_at,
             discount_bp, discount_paise, customer_id, customer_gstin, place_of_supply,
             invoice_date, channel, trade_discount_bp, doctor_id, loyalty_points_earned,
             loyalty_points_redeemed, loyalty_discount_paise, supply_type, ship_to_gstin,
             ship_to_name, ship_to_address, ship_to_state)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'completed', NULL, ?,
                 ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&event.terminal_id)
    .bind(&invoice_number)
    .bind(&fiscal_year)
    .bind(payload_text(&value, "customer_name"))
    .bind(payload_text(&value, "customer_phone"))
    .bind(payload_text(&value, "doctor_name"))
    .bind(payload_text(&value, "prescription_number"))
    .bind(&payment_mode)
    .bind(taxable)
    .bind(payload_number(&value, "cgst_paise")?)
    .bind(payload_number(&value, "sgst_paise")?)
    .bind(payload_optional_number(&value, "igst_paise").unwrap_or(0))
    .bind(payload_optional_number(&value, "round_off_paise").unwrap_or(0))
    .bind(payload_number(&value, "total_paise")?)
    .bind(created_at)
    .bind(payload_optional_number(&value, "discount_bp").unwrap_or(0))
    .bind(payload_optional_number(&value, "discount_paise").unwrap_or(0))
    .bind(local_customer.as_deref())
    .bind(payload_text(&value, "customer_gstin"))
    .bind(payload_text(&value, "place_of_supply").unwrap_or("33"))
    .bind(&invoice_date)
    .bind(payload_text(&value, "channel").unwrap_or("retail"))
    .bind(payload_optional_number(&value, "trade_discount_bp").unwrap_or(0))
    .bind(local_doctor.as_deref())
    .bind(payload_optional_number(&value, "loyalty_points_earned").unwrap_or(0))
    .bind(payload_optional_number(&value, "loyalty_points_redeemed").unwrap_or(0))
    .bind(payload_optional_number(&value, "loyalty_discount_paise").unwrap_or(0))
    .bind(payload_text(&value, "supply_type").unwrap_or("regular"))
    .bind(payload_text(&value, "ship_to_gstin"))
    .bind(payload_text(&value, "ship_to_name"))
    .bind(payload_text(&value, "ship_to_address"))
    .bind(payload_text(&value, "ship_to_state"))
    .execute(&mut **transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }

    let tenders = invoice_tenders_from_payload(
        &value,
        &payment_mode,
        payload_number(&value, "total_paise")?,
    )?;
    for (position, (mode, amount)) in tenders.iter().enumerate() {
        sqlx::query(
            "INSERT INTO invoice_tenders
                (id, invoice_id, branch_id, mode, amount_paise, position, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&event.entity_id)
        .bind(&event.branch_id)
        .bind(mode)
        .bind(amount)
        .bind(i64::try_from(position).map_err(|_| StorageError::InventoryInconsistent)?)
        .bind(created_at)
        .execute(&mut **transaction)
        .await?;
    }

    let mut scheduled_lines: Vec<serde_json::Value> = Vec::new();
    for line in lines {
        let medicine_id = payload_required_text(line, "medicine_id")?;
        let batch_id = payload_required_text(line, "batch_id")?;
        let batch_number = payload_required_text(line, "batch_number")?;
        let expiry = payload_required_text(line, "expiry")?;
        let units = payload_number(line, "units")?;
        let cost = payload_number(line, "cost_per_unit_paise")?;
        let unit_price = payload_number(line, "unit_price_paise")?;
        ensure_batch_for_stock(
            transaction,
            &event.branch_id,
            &medicine_id,
            &batch_id,
            &batch_number,
            &expiry,
            &invoice_date,
            cost,
            unit_price.max(1),
            units,
            now,
        )
        .await?;
        // Stock decrements clamp at zero: a divergent receiving terminal
        // must not stall pull on the CHECK constraint.
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(&mut **transaction)
            .await?;
        let applied = units.min(on_hand).max(0);
        let units_after = on_hand - applied;
        sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
            .bind(units_after)
            .bind(now)
            .bind(&batch_id)
            .execute(&mut **transaction)
            .await?;
        if applied > 0 {
            insert_movement(
                transaction,
                context,
                &Movement {
                    medicine_id: &medicine_id,
                    batch_id: &batch_id,
                    kind: StockMovementKind::Sale,
                    units_delta: -applied,
                    units_after,
                    reference: Some(&invoice_number),
                    actor_user_id: None,
                },
                now,
            )
            .await?;
        }
        let line_id =
            payload_text(line, "id").map_or_else(|| Uuid::new_v4().to_string(), str::to_owned);
        sqlx::query(
            "INSERT OR IGNORE INTO invoice_lines
                (id, invoice_id, medicine_id, batch_id, medicine_name, hsn_code,
                 batch_number, expiry_date, units, unit_price_paise, gst_rate,
                 taxable_paise, cgst_paise, sgst_paise, igst_paise, line_total_paise,
                 cost_per_unit_paise, discount_bp, discount_paise, free_units,
                 offer_name, price_source)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(line_id)
        .bind(&event.entity_id)
        .bind(&medicine_id)
        .bind(&batch_id)
        .bind(payload_required_text(line, "medicine_name")?)
        .bind(payload_required_text(line, "hsn_code")?)
        .bind(&batch_number)
        .bind(&expiry)
        .bind(units)
        .bind(unit_price)
        .bind(payload_number(line, "gst_rate_percent")?)
        .bind(payload_number(line, "taxable_paise")?)
        .bind(payload_number(line, "cgst_paise")?)
        .bind(payload_number(line, "sgst_paise")?)
        .bind(payload_optional_number(line, "igst_paise").unwrap_or(0))
        .bind(payload_number(line, "total_paise")?)
        .bind(cost)
        .bind(payload_optional_number(line, "discount_bp").unwrap_or(0))
        .bind(payload_optional_number(line, "discount_paise").unwrap_or(0))
        .bind(payload_optional_number(line, "free_units").unwrap_or(0))
        .bind(payload_text(line, "offer_name"))
        .bind(payload_text(line, "price_source").unwrap_or("mrp"))
        .execute(&mut **transaction)
        .await?;
        let schedule_code = match payload_text(line, "schedule_code") {
            Some(schedule) => schedule.to_owned(),
            None => {
                sqlx::query_scalar::<_, String>(
                    "SELECT schedule FROM medicines WHERE id = ? AND branch_id = ?",
                )
                .bind(&medicine_id)
                .bind(&event.branch_id)
                .fetch_one(&mut **transaction)
                .await?
            }
        };
        if schedule_code != "general" {
            scheduled_lines.push(line.clone());
        }
    }

    if !scheduled_lines.is_empty() {
        let prescription_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO prescriptions
                (id, branch_id, invoice_id, patient_name, patient_address, patient_phone,
                 prescriber_name, prescriber_registration_number, prescription_number,
                 created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&prescription_id)
        .bind(&event.branch_id)
        .bind(&event.entity_id)
        .bind(payload_text(&value, "customer_name").unwrap_or_default())
        .bind(payload_text(&value, "patient_address"))
        .bind(payload_text(&value, "customer_phone"))
        .bind(payload_text(&value, "doctor_name").unwrap_or_default())
        .bind(payload_text(&value, "prescriber_registration_number"))
        .bind(payload_text(&value, "prescription_number"))
        .bind(created_at)
        .execute(&mut **transaction)
        .await?;
        for line in &scheduled_lines {
            sqlx::query(
                "INSERT INTO prescription_items
                    (id, prescription_id, medicine_id, medicine_name, schedule,
                     batch_number, units)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&prescription_id)
            .bind(payload_required_text(line, "medicine_id")?)
            .bind(payload_required_text(line, "medicine_name")?)
            .bind(payload_text(line, "schedule_code").unwrap_or("general"))
            .bind(payload_required_text(line, "batch_number")?)
            .bind(payload_number(line, "units")?)
            .execute(&mut **transaction)
            .await?;
        }
    }

    if let Some(doctor_id) = local_doctor.as_deref() {
        let (rate_bp, amount) = if let (Some(rate), Some(amount)) = (
            payload_optional_number(&value, "doctor_commission_bp"),
            payload_optional_number(&value, "doctor_commission_paise"),
        ) {
            (rate, amount)
        } else {
            let rate: i64 = sqlx::query_scalar("SELECT commission_bp FROM doctors WHERE id = ?")
                .bind(doctor_id)
                .fetch_one(&mut **transaction)
                .await?;
            let amount =
                commission_amount(Money::from_paise(taxable), u16::try_from(rate).unwrap_or(0))
                    .paise();
            (rate, amount)
        };
        if rate_bp > 0 && amount != 0 {
            sqlx::query(
                "INSERT INTO doctor_commission_entries
                    (id, tenant_id, branch_id, doctor_id, source_type, source_id,
                     invoice_id, sales_return_id, basis_paise, rate_bp,
                     amount_paise, created_at)
                 VALUES (?, ?, ?, ?, 'invoice', ?, ?, NULL, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&event.tenant_id)
            .bind(&event.branch_id)
            .bind(doctor_id)
            .bind(&event.entity_id)
            .bind(&event.entity_id)
            .bind(taxable)
            .bind(rate_bp)
            .bind(amount)
            .bind(created_at)
            .execute(&mut **transaction)
            .await?;
        }
    }

    if let Some(customer_id) = local_customer.as_deref() {
        let redeemed = payload_optional_number(&value, "loyalty_points_redeemed").unwrap_or(0);
        let earned = payload_optional_number(&value, "loyalty_points_earned").unwrap_or(0);
        if redeemed > 0 {
            super::loyalty::write_loyalty_entry(
                transaction,
                context,
                customer_id,
                &event.entity_id,
                -redeemed,
                &format!("Redeemed on {invoice_number}"),
                created_at,
            )
            .await?;
        }
        if earned > 0 {
            super::loyalty::write_loyalty_entry(
                transaction,
                context,
                customer_id,
                &event.entity_id,
                earned,
                &format!("Earned on {invoice_number}"),
                created_at,
            )
            .await?;
        }
    }

    let credit_amount: i64 = tenders
        .iter()
        .filter(|(mode, _)| mode == "credit")
        .map(|(_, amount)| *amount)
        .sum();
    if credit_amount > 0 {
        if let Some(customer_id) = local_customer.as_deref() {
            super::customers::write_credit_purchase_entry(
                transaction,
                context,
                &event.entity_id,
                customer_id,
                Money::from_paise(credit_amount),
                created_at,
            )
            .await?;
        }
    }
    Ok(())
}

async fn terminal_code_for_apply(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
) -> Result<String, StorageError> {
    if let Some(terminal_id) = event.terminal_id.as_deref() {
        let code: Option<String> = sqlx::query_scalar("SELECT code FROM terminals WHERE id = ?")
            .bind(terminal_id)
            .fetch_optional(&mut **transaction)
            .await?;
        if let Some(code) = code {
            let code = code.trim().to_owned();
            if !code.is_empty() && code.len() <= 8 {
                return Ok(code);
            }
        }
        let short: String = terminal_id.chars().take(6).collect();
        if !short.is_empty() {
            return Ok(short);
        }
    }
    Ok("R".to_owned())
}

async fn resolve_local_customer(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    value: &serde_json::Value,
) -> Result<Option<String>, StorageError> {
    let Some(customer_id) = payload_text(value, "customer_id").filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM customers WHERE id = ? AND branch_id = ?")
            .bind(customer_id)
            .bind(branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    Ok(exists.map(|_| customer_id.to_owned()))
}

async fn resolve_local_doctor(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    value: &serde_json::Value,
) -> Result<Option<String>, StorageError> {
    let Some(doctor_id) = payload_text(value, "doctor_id").filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM doctors WHERE id = ? AND branch_id = ?")
            .bind(doctor_id)
            .bind(branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    Ok(exists.map(|_| doctor_id.to_owned()))
}

fn invoice_tenders_from_payload(
    value: &serde_json::Value,
    payment_mode: &str,
    total_paise: i64,
) -> Result<Vec<(String, i64)>, StorageError> {
    match value.get("tenders").and_then(serde_json::Value::as_array) {
        Some(tenders) if !tenders.is_empty() => tenders
            .iter()
            .map(|tender| {
                Ok((
                    payload_required_text(tender, "mode")?,
                    payload_number(tender, "amount_paise")?,
                ))
            })
            .collect(),
        _ => Ok(vec![(payment_mode.to_owned(), total_paise)]),
    }
}

#[allow(clippy::too_many_lines)]
async fn apply_customer_return_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    // Non-materializable payloads stay mirror-only rather than stalling pull.
    if payload_text(&value, "invoice_id").is_none()
        || payload_optional_number(&value, "total_paise").is_none()
        || payload_optional_number(&value, "taxable_paise").is_none()
    {
        return Ok(());
    }
    let invoice_id = payload_required_text(&value, "invoice_id")?;
    let Some(invoice) = sqlx::query(
        "SELECT customer_id, loyalty_discount_paise, total_paise,
                loyalty_points_earned, loyalty_points_redeemed
         FROM invoices WHERE id = ? AND branch_id = ?",
    )
    .bind(&invoice_id)
    .bind(&event.branch_id)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        // The invoice has not materialized locally; the mirror is the record.
        return Ok(());
    };
    let customer_id: Option<String> = invoice.try_get("customer_id")?;
    let loyalty_discount: i64 = invoice.try_get("loyalty_discount_paise")?;
    let invoice_total: i64 = invoice.try_get("total_paise")?;
    let points_earned: i64 = invoice.try_get("loyalty_points_earned")?;
    let points_redeemed: i64 = invoice.try_get("loyalty_points_redeemed")?;
    let prior_note_total: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(total_paise), 0) FROM sales_returns WHERE invoice_id = ?",
    )
    .bind(&invoice_id)
    .fetch_one(&mut **transaction)
    .await?;
    let return_total = payload_number(&value, "total_paise")?;
    let credit_note_number = payload_required_text(&value, "credit_note_number")?;
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);

    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO sales_returns
            (id, tenant_id, branch_id, invoice_id, credit_note_number, reason,
             taxable_paise, cgst_paise, sgst_paise, igst_paise, round_off_paise,
             total_paise, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&invoice_id)
    .bind(&credit_note_number)
    .bind(payload_text(&value, "reason"))
    .bind(payload_number(&value, "taxable_paise")?)
    .bind(payload_number(&value, "cgst_paise")?)
    .bind(payload_number(&value, "sgst_paise")?)
    .bind(payload_optional_number(&value, "igst_paise").unwrap_or(0))
    .bind(payload_optional_number(&value, "round_off_paise").unwrap_or(0))
    .bind(return_total)
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }

    let medicine_id = payload_required_text(&value, "medicine_id")?;
    let batch_id = payload_required_text(&value, "batch_id")?;
    let units = payload_number(&value, "units")?;
    let on_hand: Option<i64> =
        sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ? AND branch_id = ?")
            .bind(&batch_id)
            .bind(&event.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if let Some(on_hand) = on_hand {
        let units_on_hand = on_hand
            .checked_add(units)
            .ok_or(StorageError::InventoryInconsistent)?;
        sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
            .bind(units_on_hand)
            .bind(now)
            .bind(&batch_id)
            .execute(&mut **transaction)
            .await?;
        insert_movement(
            transaction,
            context,
            &Movement {
                medicine_id: &medicine_id,
                batch_id: &batch_id,
                kind: StockMovementKind::CustomerReturn,
                units_delta: units,
                units_after: units_on_hand,
                reference: Some(&credit_note_number),
                actor_user_id: None,
            },
            now,
        )
        .await?;
    }

    // Cumulative credit/loyalty reversals recomputed from local state,
    // mirroring the origin algorithm; cursor order keeps them identical.
    let pre_loyalty = invoice_total.saturating_add(loyalty_discount);
    let credited = |net: i64| -> i64 {
        if loyalty_discount == 0 || pre_loyalty <= 0 {
            return net;
        }
        let loyalty = (i128::from(loyalty_discount) * i128::from(net) + i128::from(pre_loyalty)
            - 1)
            / i128::from(pre_loyalty);
        net.saturating_sub(i64::try_from(loyalty).unwrap_or(net))
    };
    let credit_tender: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_paise), 0) FROM invoice_tenders
         WHERE invoice_id = ? AND mode = 'credit'",
    )
    .bind(&invoice_id)
    .fetch_one(&mut **transaction)
    .await?;
    if credit_tender > 0 {
        if let Some(customer_id) = customer_id.as_deref() {
            let cumulative = prior_note_total.saturating_add(return_total);
            let target = super::billing::tender_share_cumulative(
                credited(cumulative),
                invoice_total,
                credit_tender,
            );
            let already = super::billing::tender_share_cumulative(
                credited(prior_note_total),
                invoice_total,
                credit_tender,
            );
            let ledger_amount = target.saturating_sub(already).max(0);
            if ledger_amount > 0 {
                sqlx::query(
                    "INSERT INTO customer_ledger_entries
                        (id, tenant_id, branch_id, customer_id, kind, amount_paise,
                         invoice_id, note, created_by_user_id, created_at)
                     VALUES (?, ?, ?, ?, 'credit_return', ?, NULL, ?, NULL, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&event.tenant_id)
                .bind(&event.branch_id)
                .bind(customer_id)
                .bind(ledger_amount)
                .bind(format!("Credit note {credit_note_number}"))
                .bind(created_at)
                .execute(&mut **transaction)
                .await?;
            }
        }
    }
    if let Some(customer_id) = customer_id.as_deref() {
        if pre_loyalty > 0 && (points_earned > 0 || points_redeemed > 0) {
            let cumulative = prior_note_total.saturating_add(return_total);
            let ratio = |net: i64| i128::from(net) * 1_000_000 / i128::from(pre_loyalty);
            let prior_ratio = ratio(prior_note_total);
            let cumulative_ratio = ratio(cumulative);
            let restored =
                i128::from(points_redeemed) * (cumulative_ratio - prior_ratio) / 1_000_000;
            let reversed = i128::from(points_earned) * (cumulative_ratio - prior_ratio) / 1_000_000;
            let delta = i64::try_from(restored - reversed).unwrap_or(0);
            if delta != 0 {
                sqlx::query(
                    "INSERT INTO loyalty_entries
                        (id, tenant_id, branch_id, customer_id, invoice_id,
                         points_delta, note, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&event.tenant_id)
                .bind(&event.branch_id)
                .bind(customer_id)
                .bind(&invoice_id)
                .bind(delta)
                .bind(format!("Return {credit_note_number}"))
                .bind(created_at)
                .execute(&mut **transaction)
                .await?;
            }
        }
    }

    let local_line_id: Option<String> = match payload_text(&value, "invoice_line_id") {
        Some(line_id) => {
            let exists: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM invoice_lines WHERE id = ? AND invoice_id = ?")
                    .bind(line_id)
                    .bind(&invoice_id)
                    .fetch_optional(&mut **transaction)
                    .await?;
            if exists.is_some() {
                Some(line_id.to_owned())
            } else {
                sqlx::query_scalar(
                    "SELECT id FROM invoice_lines
                     WHERE invoice_id = ? AND medicine_id = ? AND batch_id = ? LIMIT 1",
                )
                .bind(&invoice_id)
                .bind(&medicine_id)
                .bind(&batch_id)
                .fetch_optional(&mut **transaction)
                .await?
            }
        }
        None => None,
    };
    if let Some(line_id) = local_line_id {
        sqlx::query(
            "INSERT INTO sales_return_lines
                (id, sales_return_id, invoice_line_id, medicine_id, batch_id, units,
                 unit_price_paise, gst_rate, taxable_paise, cgst_paise, sgst_paise,
                 igst_paise, line_total_paise, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&event.entity_id)
        .bind(line_id)
        .bind(&medicine_id)
        .bind(&batch_id)
        .bind(units)
        .bind(payload_number(&value, "unit_price_paise")?)
        .bind(payload_number(&value, "gst_rate_percent")?)
        .bind(payload_number(&value, "taxable_paise")?)
        .bind(payload_number(&value, "cgst_paise")?)
        .bind(payload_number(&value, "sgst_paise")?)
        .bind(payload_optional_number(&value, "igst_paise").unwrap_or(0))
        .bind(return_total)
        .bind(created_at)
        .execute(&mut **transaction)
        .await?;
    }

    let commission_row = sqlx::query(
        "SELECT doctor_id, rate_bp FROM doctor_commission_entries
         WHERE invoice_id = ? AND source_type = 'invoice' LIMIT 1",
    )
    .bind(&invoice_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let commission: Option<(String, i64)> = match commission_row {
        Some(row) => Some((
            row.try_get::<String, _>("doctor_id")?,
            row.try_get::<i64, _>("rate_bp")?,
        )),
        None => None,
    };
    if let Some((doctor_id, rate_bp)) = commission {
        let rate = u16::try_from(rate_bp).unwrap_or(0);
        let amount = commission_amount(
            Money::from_paise(payload_number(&value, "taxable_paise")?),
            rate,
        )
        .paise();
        if rate > 0 && amount != 0 {
            sqlx::query(
                "INSERT INTO doctor_commission_entries
                    (id, tenant_id, branch_id, doctor_id, source_type, source_id,
                     invoice_id, sales_return_id, basis_paise, rate_bp,
                     amount_paise, created_at)
                 VALUES (?, ?, ?, ?, 'return', ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&event.tenant_id)
            .bind(&event.branch_id)
            .bind(&doctor_id)
            .bind(&event.entity_id)
            .bind(&invoice_id)
            .bind(&event.entity_id)
            .bind(payload_number(&value, "taxable_paise")?)
            .bind(rate_bp)
            .bind(-amount)
            .bind(created_at)
            .execute(&mut **transaction)
            .await?;
        }
    }
    Ok(())
}

async fn apply_stock_audit_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    // Non-materializable payloads stay mirror-only rather than stalling pull.
    if payload_text(&value, "audit_date").is_none()
        || value
            .get("lines")
            .and_then(serde_json::Value::as_array)
            .is_none()
    {
        return Ok(());
    }
    let audit_date = payload_required_text(&value, "audit_date")?;
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO stock_audits
            (id, tenant_id, branch_id, audit_date, notes, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&audit_date)
    .bind(payload_text(&value, "notes"))
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }
    let lines = value
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .ok_or(StorageError::InventoryInconsistent)?;
    let reference = format!("Stock audit {audit_date}");
    for line in lines {
        let batch_id = payload_required_text(line, "batch_id")?;
        let medicine_id = payload_required_text(line, "medicine_id")?;
        let counted = payload_number(line, "counted_units")?;
        let system_units: Option<i64> =
            sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ? AND branch_id = ?")
                .bind(&batch_id)
                .bind(&event.branch_id)
                .fetch_optional(&mut **transaction)
                .await?;
        let Some(system_units) = system_units else {
            continue;
        };
        let variance = counted
            .checked_sub(system_units)
            .ok_or(StorageError::InventoryInconsistent)?;
        sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
            .bind(counted)
            .bind(now)
            .bind(&batch_id)
            .execute(&mut **transaction)
            .await?;
        if variance != 0 {
            insert_movement(
                transaction,
                context,
                &Movement {
                    medicine_id: &medicine_id,
                    batch_id: &batch_id,
                    kind: if variance > 0 {
                        StockMovementKind::AdjustmentIncrease
                    } else {
                        StockMovementKind::AdjustmentDecrease
                    },
                    units_delta: variance,
                    units_after: counted,
                    reference: Some(&reference),
                    actor_user_id: None,
                },
                now,
            )
            .await?;
        }
        sqlx::query(
            "INSERT INTO stock_audit_lines
                (id, stock_audit_id, batch_id, medicine_id, system_units,
                 counted_units, variance, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&event.entity_id)
        .bind(&batch_id)
        .bind(&medicine_id)
        .bind(system_units)
        .bind(counted)
        .bind(variance)
        .bind(created_at)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

async fn apply_customer_payment_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    kind: &str,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    // Structurally incomplete payloads have no live equivalent to insert.
    if payload_text(&value, "customer_id").is_none()
        || payload_optional_number(&value, "amount_paise").is_none()
    {
        return Ok(());
    }
    let customer_id = payload_required_text(&value, "customer_id")?;
    let amount = payload_number(&value, "amount_paise")?;
    if amount <= 0 {
        return Ok(());
    }
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM customers WHERE id = ? AND branch_id = ?")
            .bind(&customer_id)
            .bind(&event.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if exists.is_none() {
        // The customer master has not replicated here yet.
        return Ok(());
    }
    if kind == "opening" {
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM customer_ledger_entries
             WHERE customer_id = ? AND branch_id = ? AND kind = 'opening'",
        )
        .bind(&customer_id)
        .bind(&event.branch_id)
        .fetch_optional(&mut **transaction)
        .await?;
        if existing.is_some() {
            // Opening balances are once per customer; the first to land wins.
            return Ok(());
        }
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    sqlx::query(
        "INSERT OR IGNORE INTO customer_ledger_entries
            (id, tenant_id, branch_id, customer_id, kind, amount_paise,
             invoice_id, note, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, NULL, ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&customer_id)
    .bind(kind)
    .bind(amount)
    .bind(payload_text(&value, "note"))
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_supplier_payment_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    if payload_text(&value, "supplier_id").is_none()
        || payload_optional_number(&value, "amount_paise").is_none()
        || payload_text(&value, "mode").is_none()
        || payload_text(&value, "paid_on").is_none()
    {
        return Ok(());
    }
    let supplier_id = payload_required_text(&value, "supplier_id")?;
    let amount = payload_number(&value, "amount_paise")?;
    let mode = payload_required_text(&value, "mode")?;
    let paid_on = payload_required_text(&value, "paid_on")?;
    if amount <= 0
        || !["cash", "bank", "upi"].contains(&mode.as_str())
        || BusinessDate::parse(&paid_on).is_err()
    {
        return Ok(());
    }
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM suppliers WHERE id = ? AND branch_id = ?")
            .bind(&supplier_id)
            .bind(&event.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if exists.is_none() {
        // The supplier master has not replicated here yet.
        return Ok(());
    }
    // Purchase orders do not replicate yet; keep the link only when the
    // order is already local, otherwise the payment stands on its own.
    let purchase_order_id = match payload_text(&value, "purchase_order_id") {
        Some(po_id) => {
            let po_exists: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM purchase_orders WHERE id = ? AND branch_id = ?")
                    .bind(po_id)
                    .bind(&event.branch_id)
                    .fetch_optional(&mut **transaction)
                    .await?;
            po_exists.map(|_| po_id.to_owned())
        }
        None => None,
    };
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    sqlx::query(
        "INSERT OR IGNORE INTO supplier_payments
            (id, tenant_id, branch_id, supplier_id, purchase_order_id, amount_paise,
             mode, reference, paid_on, notes, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&supplier_id)
    .bind(purchase_order_id)
    .bind(amount)
    .bind(mode)
    .bind(payload_text(&value, "reference"))
    .bind(paid_on)
    .bind(payload_text(&value, "notes"))
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_doctor_payout_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    if payload_text(&value, "doctor_id").is_none()
        || payload_optional_number(&value, "amount_paise").is_none()
        || payload_text(&value, "mode").is_none()
        || payload_text(&value, "paid_on").is_none()
    {
        return Ok(());
    }
    let doctor_id = payload_required_text(&value, "doctor_id")?;
    let amount = payload_number(&value, "amount_paise")?;
    let mode = payload_required_text(&value, "mode")?;
    let paid_on = payload_required_text(&value, "paid_on")?;
    if amount <= 0
        || !["cash", "bank", "upi"].contains(&mode.as_str())
        || BusinessDate::parse(&paid_on).is_err()
    {
        return Ok(());
    }
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM doctors WHERE id = ? AND branch_id = ?")
            .bind(&doctor_id)
            .bind(&event.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if exists.is_none() {
        // The doctor master has not replicated here yet.
        return Ok(());
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    sqlx::query(
        "INSERT OR IGNORE INTO doctor_payouts
            (id, tenant_id, branch_id, doctor_id, amount_paise, mode, reference,
             note, paid_on, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&doctor_id)
    .bind(amount)
    .bind(mode)
    .bind(payload_text(&value, "reference"))
    .bind(payload_text(&value, "note"))
    .bind(paid_on)
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_expense_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    if payload_text(&value, "business_date").is_none()
        || payload_text(&value, "category").is_none()
        || payload_text(&value, "mode").is_none()
        || payload_optional_number(&value, "amount_paise").is_none()
    {
        return Ok(());
    }
    let business_date = payload_required_text(&value, "business_date")?;
    let category = payload_required_text(&value, "category")?;
    let mode = payload_required_text(&value, "mode")?;
    let amount = payload_number(&value, "amount_paise")?;
    if amount <= 0
        || BusinessDate::parse(&business_date).is_err()
        || ![
            "rent",
            "salary",
            "utilities",
            "transport",
            "supplies",
            "maintenance",
            "other",
        ]
        .contains(&category.as_str())
        || !["cash", "bank", "upi"].contains(&mode.as_str())
    {
        return Ok(());
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    sqlx::query(
        "INSERT OR IGNORE INTO expenses
            (id, tenant_id, branch_id, business_date, category, amount_paise,
             mode, note, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(business_date)
    .bind(category)
    .bind(amount)
    .bind(mode)
    .bind(payload_text(&value, "note"))
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn apply_expense_delete_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    sqlx::query("DELETE FROM expenses WHERE id = ? AND branch_id = ?")
        .bind(&event.entity_id)
        .bind(&event.branch_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

async fn apply_cash_reconciliation_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let Some(ledger_date) = payload_text(&value, "ledger_date") else {
        return Ok(());
    };
    if BusinessDate::parse(ledger_date).is_err() {
        return Ok(());
    }
    let Some(opening) = payload_optional_number(&value, "opening_cash_paise") else {
        return Ok(());
    };
    let Some(counted) = payload_optional_number(&value, "counted_cash_paise") else {
        return Ok(());
    };
    let Some(sales) = payload_optional_number(&value, "cash_sales_paise") else {
        return Ok(());
    };
    let Some(refunds) = payload_optional_number(&value, "cash_refunds_paise") else {
        return Ok(());
    };
    let Some(expenses) = payload_optional_number(&value, "cash_expenses_paise") else {
        return Ok(());
    };
    let Some(supplier) = payload_optional_number(&value, "cash_supplier_payments_paise") else {
        return Ok(());
    };
    let Some(expected) = payload_optional_number(&value, "expected_cash_paise") else {
        return Ok(());
    };
    let Some(variance) = payload_optional_number(&value, "variance_paise") else {
        return Ok(());
    };
    if [opening, counted, sales, refunds, expenses, supplier]
        .iter()
        .any(|amount| *amount < 0)
    {
        return Ok(());
    }
    let reconciled_at =
        payload_optional_number(&value, "reconciled_at").unwrap_or(event.created_at);
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    sqlx::query(
        "INSERT INTO daily_cash_reconciliations
            (id, tenant_id, branch_id, ledger_date, opening_cash_paise, counted_cash_paise, note,
             reconciled_by_user_id, reconciled_at, created_at, updated_at, cash_sales_paise,
             cash_refunds_paise, cash_expenses_paise, cash_supplier_payments_paise,
             expected_cash_paise, variance_paise)
         VALUES (?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(branch_id, ledger_date) DO UPDATE SET
             opening_cash_paise = excluded.opening_cash_paise,
             counted_cash_paise = excluded.counted_cash_paise,
             note = excluded.note,
             reconciled_by_user_id = NULL,
             reconciled_at = excluded.reconciled_at,
             updated_at = excluded.updated_at,
             cash_sales_paise = excluded.cash_sales_paise,
             cash_refunds_paise = excluded.cash_refunds_paise,
             cash_expenses_paise = excluded.cash_expenses_paise,
             cash_supplier_payments_paise = excluded.cash_supplier_payments_paise,
             expected_cash_paise = excluded.expected_cash_paise,
             variance_paise = excluded.variance_paise",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(ledger_date)
    .bind(opening)
    .bind(counted)
    .bind(payload_text(&value, "note"))
    .bind(reconciled_at)
    .bind(created_at)
    .bind(reconciled_at)
    .bind(sales)
    .bind(refunds)
    .bind(expenses)
    .bind(supplier)
    .bind(expected)
    .bind(variance)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn existing_promise_link(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    table: &str,
    id: Option<&str>,
) -> Result<Option<String>, StorageError> {
    let Some(id) = id else {
        return Ok(None);
    };
    let found: Option<i64> = match table {
        "customers" => sqlx::query_scalar("SELECT 1 FROM customers WHERE id = ? AND branch_id = ?"),
        _ => sqlx::query_scalar("SELECT 1 FROM medicines WHERE id = ? AND branch_id = ?"),
    }
    .bind(id)
    .bind(branch_id)
    .fetch_optional(&mut **transaction)
    .await?;
    Ok(found.map(|_| id.to_owned()))
}

async fn apply_promise_order_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
) -> Result<(), StorageError> {
    if event.branch_id != context.branch_id {
        return Ok(());
    }
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    if payload_text(&value, "medicine_name").is_none()
        || payload_optional_number(&value, "quantity").is_none()
        || payload_text(&value, "status").is_none()
    {
        return Ok(());
    }
    let medicine_name = payload_required_text(&value, "medicine_name")?;
    let quantity = payload_number(&value, "quantity")?;
    let status = payload_required_text(&value, "status")?;
    if !(1..=9999).contains(&quantity)
        || !["open", "fulfilled", "cancelled"].contains(&status.as_str())
    {
        return Ok(());
    }
    // Linked masters may not have replicated yet; the snapshot names and
    // phone still land, with the link left null (ON DELETE SET NULL shape).
    let medicine_id = existing_promise_link(
        transaction,
        &event.branch_id,
        "medicines",
        payload_text(&value, "medicine_id"),
    )
    .await?;
    let customer_id = existing_promise_link(
        transaction,
        &event.branch_id,
        "customers",
        payload_text(&value, "customer_id"),
    )
    .await?;
    let substitute_id = existing_promise_link(
        transaction,
        &event.branch_id,
        "medicines",
        payload_text(&value, "substitute_medicine_id"),
    )
    .await?;
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    sqlx::query(
        "INSERT INTO promise_orders
            (id, tenant_id, branch_id, medicine_id, medicine_name, quantity, customer_id,
             customer_name, customer_phone, substitute_medicine_id, status, notes,
             fulfilled_invoice_number, fulfilled_at, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?)
         ON CONFLICT(id) DO UPDATE SET
             medicine_id = excluded.medicine_id,
             medicine_name = excluded.medicine_name,
             quantity = excluded.quantity,
             customer_id = excluded.customer_id,
             customer_name = excluded.customer_name,
             customer_phone = excluded.customer_phone,
             substitute_medicine_id = excluded.substitute_medicine_id,
             status = excluded.status,
             notes = excluded.notes,
             fulfilled_invoice_number = excluded.fulfilled_invoice_number,
             fulfilled_at = excluded.fulfilled_at",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(medicine_id)
    .bind(medicine_name)
    .bind(quantity)
    .bind(customer_id)
    .bind(payload_text(&value, "customer_name"))
    .bind(payload_text(&value, "customer_phone"))
    .bind(substitute_id)
    .bind(status)
    .bind(payload_text(&value, "notes"))
    .bind(payload_text(&value, "fulfilled_invoice_number"))
    .bind(payload_optional_number(&value, "fulfilled_at"))
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn apply_transfer_create_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let (Some(transfer_number), Some(from_branch), Some(to_branch), Some(lines)) = (
        payload_text(&value, "transfer_number"),
        payload_text(&value, "from_branch_id"),
        payload_text(&value, "to_branch_id"),
        value["lines"].as_array(),
    ) else {
        return Ok(());
    };
    if lines.is_empty() || lines.len() > 1000 {
        return Ok(());
    }
    let mine = &context.branch_id;
    if mine != from_branch && mine != to_branch {
        return Ok(());
    }
    // Every line must be structurally complete and its source lot already
    // replicated here before the transfer row can land (line FKs).
    for line in lines {
        let valid = payload_text(line, "id").is_some()
            && payload_text(line, "medicine_name").is_some()
            && payload_text(line, "dosage_form").is_some()
            && payload_text(line, "schedule").is_some()
            && payload_text(line, "hsn_code").is_some()
            && payload_text(line, "batch_number").is_some()
            && payload_text(line, "expiry_date").is_some()
            && payload_optional_number(line, "gst_rate")
                .is_some_and(|gst| [0, 5, 12, 18].contains(&gst))
            && payload_optional_number(line, "units_per_strip").is_some_and(|v| v > 0)
            && payload_optional_number(line, "strips_per_box").is_some_and(|v| v > 0)
            && payload_optional_number(line, "reorder_level_units").is_some_and(|v| v >= 0)
            && payload_optional_number(line, "units").is_some_and(|v| v > 0)
            && payload_optional_number(line, "cost_per_unit_paise").is_some_and(|v| v >= 0)
            && payload_optional_number(line, "mrp_per_unit_paise").is_some_and(|v| v >= 0);
        if !valid {
            return Ok(());
        }
        let medicine_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM medicines WHERE id = ?")
                .bind(payload_text(line, "source_medicine_id").unwrap_or_default())
                .fetch_optional(&mut **transaction)
                .await?;
        let batch_exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM batches WHERE id = ?")
            .bind(payload_text(line, "source_batch_id").unwrap_or_default())
            .fetch_optional(&mut **transaction)
            .await?;
        if medicine_exists.is_none() || batch_exists.is_none() {
            return Ok(());
        }
    }
    let created_at = payload_optional_number(&value, "created_at").unwrap_or(event.created_at);
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO stock_transfers
            (id, tenant_id, transfer_number, from_branch_id, to_branch_id, status,
             notes, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, 'in_transit', ?, NULL, ?)",
    )
    .bind(&event.entity_id)
    .bind(&event.tenant_id)
    .bind(transfer_number)
    .bind(from_branch)
    .bind(to_branch)
    .bind(payload_text(&value, "notes"))
    .bind(created_at)
    .execute(&mut **transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        // Number collision with a locally sent transfer: record only.
        return Ok(());
    }
    for line in lines {
        sqlx::query(
            "INSERT OR IGNORE INTO stock_transfer_lines
                (id, stock_transfer_id, source_medicine_id, source_batch_id,
                 medicine_name, generic_name, manufacturer, strength, dosage_form,
                 schedule, hsn_code, gst_rate, units_per_strip, strips_per_box,
                 reorder_level_units, rack, bin, batch_number, expiry_date, units,
                 cost_per_unit_paise, mrp_per_unit_paise, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(payload_text(line, "id").unwrap_or_default())
        .bind(&event.entity_id)
        .bind(payload_text(line, "source_medicine_id").unwrap_or_default())
        .bind(payload_text(line, "source_batch_id").unwrap_or_default())
        .bind(payload_text(line, "medicine_name").unwrap_or_default())
        .bind(payload_text(line, "generic_name"))
        .bind(payload_text(line, "manufacturer"))
        .bind(payload_text(line, "strength"))
        .bind(payload_text(line, "dosage_form").unwrap_or_default())
        .bind(payload_text(line, "schedule").unwrap_or_default())
        .bind(payload_text(line, "hsn_code").unwrap_or_default())
        .bind(payload_optional_number(line, "gst_rate").unwrap_or_default())
        .bind(payload_optional_number(line, "units_per_strip").unwrap_or_default())
        .bind(payload_optional_number(line, "strips_per_box").unwrap_or_default())
        .bind(payload_optional_number(line, "reorder_level_units").unwrap_or_default())
        .bind(payload_text(line, "rack"))
        .bind(payload_text(line, "bin"))
        .bind(payload_text(line, "batch_number").unwrap_or_default())
        .bind(payload_text(line, "expiry_date").unwrap_or_default())
        .bind(payload_optional_number(line, "units").unwrap_or_default())
        .bind(payload_optional_number(line, "cost_per_unit_paise").unwrap_or_default())
        .bind(payload_optional_number(line, "mrp_per_unit_paise").unwrap_or_default())
        .bind(created_at)
        .execute(&mut **transaction)
        .await?;
    }
    if mine == from_branch {
        // Origin terminals replay the sender's FEFO stock-out, clamped.
        for line in lines {
            let medicine_id = payload_text(line, "source_medicine_id").unwrap_or_default();
            let batch_id = payload_text(line, "source_batch_id").unwrap_or_default();
            let units = payload_optional_number(line, "units").unwrap_or_default();
            let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
                .bind(batch_id)
                .fetch_one(&mut **transaction)
                .await?;
            let applied = units.min(on_hand).max(0);
            let units_after = on_hand - applied;
            sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
                .bind(units_after)
                .bind(now)
                .bind(batch_id)
                .execute(&mut **transaction)
                .await?;
            if applied > 0 {
                insert_movement(
                    transaction,
                    context,
                    &Movement {
                        medicine_id,
                        batch_id,
                        kind: StockMovementKind::TransferOut,
                        units_delta: -applied,
                        units_after,
                        reference: Some(transfer_number),
                        actor_user_id: None,
                    },
                    now,
                )
                .await?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
async fn apply_transfer_update_live(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let (Some(transfer_number), Some(from_branch), Some(to_branch), Some(status), Some(lines)) = (
        payload_text(&value, "transfer_number"),
        payload_text(&value, "from_branch_id"),
        payload_text(&value, "to_branch_id"),
        payload_text(&value, "status"),
        value["lines"].as_array(),
    ) else {
        return Ok(());
    };
    let mine = &context.branch_id;
    if mine != from_branch && mine != to_branch {
        return Ok(());
    }
    let header: Option<i64> = sqlx::query_scalar("SELECT 1 FROM stock_transfers WHERE id = ?")
        .bind(&event.entity_id)
        .fetch_optional(&mut **transaction)
        .await?;
    if header.is_none() {
        return Ok(());
    }
    if status == "cancelled" {
        if mine == from_branch {
            for line in lines {
                let (Some(line_id), Some(restore)) = (
                    payload_text(line, "id"),
                    payload_optional_number(line, "restore_units"),
                ) else {
                    continue;
                };
                if restore <= 0 {
                    continue;
                }
                let source = sqlx::query(
                    "SELECT source_medicine_id, source_batch_id FROM stock_transfer_lines WHERE id = ?",
                )
                .bind(line_id)
                .fetch_optional(&mut **transaction)
                .await?;
                let Some(source) = source else {
                    continue;
                };
                let medicine_id: String = source.try_get("source_medicine_id")?;
                let batch_id: String = source.try_get("source_batch_id")?;
                let on_hand: i64 =
                    sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
                        .bind(&batch_id)
                        .fetch_one(&mut **transaction)
                        .await?;
                let units_after = on_hand.saturating_add(restore);
                sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
                    .bind(units_after)
                    .bind(now)
                    .bind(&batch_id)
                    .execute(&mut **transaction)
                    .await?;
                insert_movement(
                    transaction,
                    context,
                    &Movement {
                        medicine_id: &medicine_id,
                        batch_id: &batch_id,
                        kind: StockMovementKind::TransferCancel,
                        units_delta: restore,
                        units_after,
                        reference: Some(transfer_number),
                        actor_user_id: None,
                    },
                    now,
                )
                .await?;
            }
        }
        sqlx::query(
            "UPDATE stock_transfers SET status = 'cancelled'
             WHERE id = ? AND status = 'in_transit'",
        )
        .bind(&event.entity_id)
        .execute(&mut **transaction)
        .await?;
        return Ok(());
    }
    if status != "in_transit" && status != "received" {
        return Ok(());
    }
    let at_destination = mine == to_branch;
    for line in lines {
        let (Some(line_id), Some(delta)) = (
            payload_text(line, "id"),
            payload_optional_number(line, "received_units"),
        ) else {
            continue;
        };
        if delta <= 0 {
            continue;
        }
        let source_medicine_id: Option<String> =
            sqlx::query_scalar("SELECT source_medicine_id FROM stock_transfer_lines WHERE id = ?")
                .bind(line_id)
                .fetch_optional(&mut **transaction)
                .await?;
        sqlx::query(
            "UPDATE stock_transfer_lines
             SET received_units = received_units + ?
             WHERE id = ?",
        )
        .bind(delta)
        .bind(line_id)
        .execute(&mut **transaction)
        .await?;
        if !at_destination {
            continue;
        }
        let (Some(dest_medicine), Some(dest_batch)) = (
            payload_text(line, "medicine_id"),
            payload_text(line, "batch_id"),
        ) else {
            continue;
        };
        let medicine_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM medicines WHERE id = ?")
                .bind(dest_medicine)
                .fetch_optional(&mut **transaction)
                .await?;
        if medicine_exists.is_none() {
            sqlx::query(
                "INSERT INTO medicines
                    (id, tenant_id, branch_id, name, generic_name, manufacturer, strength,
                     dosage_form, schedule, hsn_code, gst_rate, units_per_strip,
                     strips_per_box, reorder_level_units, rack, bin, is_active,
                     created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)",
            )
            .bind(dest_medicine)
            .bind(&event.tenant_id)
            .bind(to_branch)
            .bind(payload_text(line, "medicine_name").unwrap_or_default())
            .bind(payload_text(line, "generic_name"))
            .bind(payload_text(line, "manufacturer"))
            .bind(payload_text(line, "strength"))
            .bind(payload_text(line, "dosage_form").unwrap_or_default())
            .bind(payload_text(line, "schedule").unwrap_or_default())
            .bind(payload_text(line, "hsn_code").unwrap_or_default())
            .bind(payload_optional_number(line, "gst_rate").unwrap_or_default())
            .bind(payload_optional_number(line, "units_per_strip").unwrap_or_default())
            .bind(payload_optional_number(line, "strips_per_box").unwrap_or_default())
            .bind(payload_optional_number(line, "reorder_level_units").unwrap_or_default())
            .bind(payload_text(line, "rack"))
            .bind(payload_text(line, "bin"))
            .bind(now)
            .bind(now)
            .execute(&mut **transaction)
            .await?;
        } else {
            sqlx::query(
                "UPDATE medicines
                 SET rack = COALESCE(NULLIF(rack, ''), ?),
                     bin = COALESCE(NULLIF(bin, ''), ?),
                     updated_at = ?
                 WHERE id = ? AND branch_id = ?",
            )
            .bind(payload_text(line, "rack"))
            .bind(payload_text(line, "bin"))
            .bind(now)
            .bind(dest_medicine)
            .bind(to_branch)
            .execute(&mut **transaction)
            .await?;
        }
        let batch_number = payload_text(line, "batch_number").unwrap_or_default();
        let expiry = payload_text(line, "expiry_date").unwrap_or_default();
        let existing_batch = sqlx::query(
            "SELECT id, units_on_hand, units_received FROM batches
             WHERE branch_id = ? AND medicine_id = ? AND batch_number = ? AND expiry_date = ?
             LIMIT 1",
        )
        .bind(to_branch)
        .bind(dest_medicine)
        .bind(batch_number)
        .bind(expiry)
        .fetch_optional(&mut **transaction)
        .await?;
        let (batch_for_movement, units_after) = if let Some(row) = existing_batch {
            let existing_id: String = row.try_get("id")?;
            let on_hand: i64 = row.try_get("units_on_hand")?;
            let received_total: i64 = row.try_get("units_received")?;
            let units_after = on_hand.saturating_add(delta);
            sqlx::query(
                "UPDATE batches
                 SET units_received = ?, units_on_hand = ?, cost_per_unit_paise = ?,
                     mrp_per_unit_paise = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(received_total.saturating_add(delta))
            .bind(units_after)
            .bind(payload_optional_number(line, "cost_per_unit_paise").unwrap_or_default())
            .bind(payload_optional_number(line, "mrp_per_unit_paise").unwrap_or_default())
            .bind(now)
            .bind(&existing_id)
            .execute(&mut **transaction)
            .await?;
            (existing_id, units_after)
        } else {
            let received_on = payload_text(line, "received_on").unwrap_or_default();
            sqlx::query(
                "INSERT OR IGNORE INTO batches
                    (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
                     units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise,
                     created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(dest_batch)
            .bind(to_branch)
            .bind(dest_medicine)
            .bind(batch_number)
            .bind(expiry)
            .bind(received_on)
            .bind(delta)
            .bind(delta)
            .bind(payload_optional_number(line, "cost_per_unit_paise").unwrap_or_default())
            .bind(payload_optional_number(line, "mrp_per_unit_paise").unwrap_or_default())
            .bind(now)
            .bind(now)
            .execute(&mut **transaction)
            .await?;
            (dest_batch.to_owned(), delta)
        };
        insert_movement(
            transaction,
            context,
            &Movement {
                medicine_id: dest_medicine,
                batch_id: &batch_for_movement,
                kind: StockMovementKind::TransferIn,
                units_delta: delta,
                units_after,
                reference: Some(transfer_number),
                actor_user_id: None,
            },
            now,
        )
        .await?;
        if let Some(source_medicine) = source_medicine_id.as_deref() {
            let barcodes: Vec<String> = sqlx::query_scalar(
                "SELECT barcode FROM medicine_barcodes
                 WHERE branch_id = ? AND medicine_id = ? ORDER BY barcode",
            )
            .bind(from_branch)
            .bind(source_medicine)
            .fetch_all(&mut **transaction)
            .await?;
            for barcode in barcodes {
                sqlx::query(
                    "INSERT OR IGNORE INTO medicine_barcodes
                        (branch_id, barcode, medicine_id, created_at)
                     VALUES (?, ?, ?, ?)",
                )
                .bind(to_branch)
                .bind(barcode)
                .bind(dest_medicine)
                .bind(now)
                .execute(&mut **transaction)
                .await?;
            }
        }
    }
    if status == "received" {
        let received_at =
            payload_optional_number(&value, "received_at").unwrap_or(event.created_at);
        sqlx::query(
            "UPDATE stock_transfers
             SET status = 'received', received_at = COALESCE(received_at, ?)
             WHERE id = ? AND status = 'in_transit'",
        )
        .bind(received_at)
        .bind(&event.entity_id)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

async fn insert_bootstrap_customer_return(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
    sqlx::query(
        "INSERT OR IGNORE INTO bootstrap_customer_returns
            (event_id, tenant_id, branch_id, sales_return_id, invoice_id, invoice_number,
             credit_note_number, medicine_id, units, total_paise, source_created_at, materialized_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&event.entity_id)
    .bind(text("invoice_id"))
    .bind(text("invoice_number"))
    .bind(text("credit_note_number"))
    .bind(text("medicine_id"))
    .bind(number("units"))
    .bind(number("total_paise"))
    .bind(number("created_at"))
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_bootstrap_purchase_bill(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
    sqlx::query(
        "INSERT OR IGNORE INTO bootstrap_purchase_bills
            (event_id, tenant_id, branch_id, purchase_bill_id, supplier_id, supplier_name,
             invoice_number, invoice_date, total_paise, tax_paise, grand_total_paise,
             source_created_at, materialized_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&event.entity_id)
    .bind(text("supplier_id"))
    .bind(text("supplier_name"))
    .bind(text("invoice_number"))
    .bind(text("invoice_date"))
    .bind(number("total_paise"))
    .bind(number("tax_paise"))
    .bind(number("grand_total_paise"))
    .bind(number("created_at"))
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    if let Some(lines) = value.get("lines").and_then(serde_json::Value::as_array) {
        for (index, line) in lines.iter().enumerate() {
            let line_text = |key: &str| line.get(key).and_then(serde_json::Value::as_str);
            let line_number = |key: &str| line.get(key).and_then(serde_json::Value::as_i64);
            sqlx::query(
                "INSERT OR IGNORE INTO bootstrap_purchase_bill_lines
                    (id, event_id, line_index, medicine_id, medicine_name, batch_number,
                     expiry, units, free_units, unit_cost_paise, mrp_paise, line_total_paise)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(format!("{}:{index}", event.event_id))
            .bind(&event.event_id)
            .bind(i64::try_from(index).unwrap_or(i64::MAX))
            .bind(line_text("medicine_id"))
            .bind(line_text("medicine_name"))
            .bind(line_text("batch_number"))
            .bind(line_text("expiry"))
            .bind(line_number("units"))
            .bind(line_number("free_units"))
            .bind(line_number("unit_cost_paise"))
            .bind(line_number("mrp_paise"))
            .bind(line_number("line_total_paise"))
            .execute(&mut **transaction)
            .await?;
        }
    }
    Ok(())
}

async fn insert_bootstrap_stock_audit(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    event: &SyncEvent,
    now: i64,
) -> Result<(), StorageError> {
    let value: serde_json::Value = serde_json::from_str(&event.payload_json)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
    sqlx::query(
        "INSERT OR IGNORE INTO bootstrap_stock_audits
            (event_id, tenant_id, branch_id, audit_id, audit_date, total_variance,
             source_created_at, materialized_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&event.entity_id)
    .bind(text("audit_date"))
    .bind(number("total_variance"))
    .bind(number("created_at"))
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    if let Some(lines) = value.get("lines").and_then(serde_json::Value::as_array) {
        for (index, line) in lines.iter().enumerate() {
            let line_text = |key: &str| line.get(key).and_then(serde_json::Value::as_str);
            let line_number = |key: &str| line.get(key).and_then(serde_json::Value::as_i64);
            sqlx::query(
                "INSERT OR IGNORE INTO bootstrap_stock_audit_lines
                    (id, event_id, line_index, medicine_id, batch_id, batch_number,
                     system_units, counted_units, variance)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(format!("{}:{index}", event.event_id))
            .bind(&event.event_id)
            .bind(i64::try_from(index).unwrap_or(i64::MAX))
            .bind(line_text("medicine_id"))
            .bind(line_text("batch_id"))
            .bind(line_text("batch_number"))
            .bind(line_number("system_units"))
            .bind(line_number("counted_units"))
            .bind(line_number("variance"))
            .execute(&mut **transaction)
            .await?;
        }
    }
    Ok(())
}

fn existing_conflict_outcome(resolution: &str) -> RemoteApplyOutcome {
    if resolution == SyncConflictResolution::Pending.code() {
        RemoteApplyOutcome::Conflict
    } else {
        RemoteApplyOutcome::AlreadyApplied
    }
}

pub(crate) async fn enqueue_sync_event(
    transaction: &mut Transaction<'_, Sqlite>,
    context: &BranchContext,
    entity_type: &str,
    entity_id: &str,
    operation: &str,
    payload_json: &str,
    created_at: i64,
) -> Result<(), StorageError> {
    let event = SyncEvent {
        event_id: Uuid::new_v4().to_string(),
        tenant_id: context.tenant_id.clone(),
        branch_id: context.branch_id.clone(),
        terminal_id: context.terminal_id.clone(),
        entity_type: entity_type.to_owned(),
        entity_id: entity_id.to_owned(),
        operation: operation.to_owned(),
        payload_json: payload_json.to_owned(),
        status: SyncStatus::Pending,
        attempts: 0,
        last_error: None,
        created_at,
        sent_at: None,
        applied_at: None,
    };
    event.validate()?;
    insert_outbox_event(transaction, &event, SyncStatus::Pending, created_at, None).await
}

async fn insert_outbox_event(
    transaction: &mut Transaction<'_, Sqlite>,
    event: &SyncEvent,
    status: SyncStatus,
    created_at: i64,
    applied_at: Option<i64>,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO sync_outbox
            (id, event_id, tenant_id, branch_id, terminal_id, entity_type, entity_id,
             operation, payload_json, status, attempts, last_error, created_at, sent_at, applied_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.branch_id)
    .bind(&event.terminal_id)
    .bind(&event.entity_type)
    .bind(&event.entity_id)
    .bind(&event.operation)
    .bind(&event.payload_json)
    .bind(status.code())
    .bind(event.attempts)
    .bind(&event.last_error)
    .bind(created_at)
    .bind(event.sent_at)
    .bind(applied_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(crate) fn sync_event_from_row(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<SyncEvent, StorageError> {
    let status: String = row.try_get("status")?;
    Ok(SyncEvent {
        event_id: row.try_get("event_id")?,
        tenant_id: row.try_get("tenant_id")?,
        branch_id: row.try_get("branch_id")?,
        terminal_id: row.try_get("terminal_id")?,
        entity_type: row.try_get("entity_type")?,
        entity_id: row.try_get("entity_id")?,
        operation: row.try_get("operation")?,
        payload_json: row.try_get("payload_json")?,
        status: SyncStatus::from_code(&status).ok_or(StorageError::InventoryInconsistent)?,
        attempts: row.try_get("attempts")?,
        last_error: row.try_get("last_error")?,
        created_at: row.try_get("created_at")?,
        sent_at: row.try_get("sent_at")?,
        applied_at: row.try_get("applied_at")?,
    })
}

fn conflict_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<SyncConflict, StorageError> {
    let resolution: String = row.try_get("resolution")?;
    let resolution = match resolution.as_str() {
        "pending" => SyncConflictResolution::Pending,
        "local" => SyncConflictResolution::Local,
        "remote" => SyncConflictResolution::Remote,
        "merged" => SyncConflictResolution::Merged,
        _ => return Err(StorageError::InventoryInconsistent),
    };
    Ok(SyncConflict {
        id: row.try_get("id")?,
        event_id: row.try_get("event_id")?,
        tenant_id: row.try_get("tenant_id")?,
        branch_id: row.try_get("branch_id")?,
        terminal_id: row.try_get("terminal_id")?,
        entity_type: row.try_get("entity_type")?,
        entity_id: row.try_get("entity_id")?,
        operation: row.try_get("operation")?,
        local_payload_json: row.try_get("local_payload_json")?,
        remote_payload_json: row.try_get("remote_payload_json")?,
        resolution,
        created_at: row.try_get("created_at")?,
        resolved_at: row.try_get("resolved_at")?,
    })
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BranchDraft, BusinessDate, CustomerDraft, CustomerKind, DoctorDraft, DrugSchedule,
        InvoiceDraft, MedicineDraft, Money, PackConfiguration, PaymentMode, Permission, Role,
        SaleLineDraft, StockReceipt, SyncConflictResolution, SyncEvent, SyncStatus, TerminalDraft,
        UserDraft,
    };

    use super::{Database, LoopbackTransport, RemoteApplyOutcome, SyncTransport};
    use crate::{OnboardingDraft, StorageError};

    struct FailingTransport;

    impl SyncTransport for FailingTransport {
        fn send(&self, _event: &SyncEvent) -> Result<(), String> {
            Err("temporary outage".to_owned())
        }
    }

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Sync Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Pharmacist".to_owned(),
            pharmacist_registration_number: "TN-1".to_owned(),
            invoice_prefix: "A".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    async fn prepared() -> (tempfile::TempDir, Database, String, String) {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::connect(directory.path().join("sync.sqlite"))
            .await
            .unwrap();
        let onboarding = db.onboard(&onboarding()).await.unwrap();
        let medicine = db
            .create_medicine(&MedicineDraft {
                name: "Paracetamol".to_owned(),
                generic_name: None,
                manufacturer: None,
                strength: None,
                dosage_form: "Tablet".to_owned(),
                schedule: DrugSchedule::General,
                hsn_code: "30049099".to_owned(),
                gst_rate_percent: 12,
                pack: PackConfiguration {
                    units_per_strip: 10,
                    strips_per_box: 10,
                },
                reorder_level_units: 1,
                barcode: None,
            })
            .await
            .unwrap();
        db.receive_stock(
            &medicine,
            &StockReceipt {
                batch_number: "A1".to_owned(),
                expiry: BusinessDate::parse("2999-12-31").unwrap(),
                units: 4,
                cost_per_unit: Money::from_paise(100),
                mrp_per_unit: Money::from_paise(200),
            },
            None,
        )
        .await
        .unwrap();
        (directory, db, onboarding.primary_user_id, medicine)
    }

    async fn sync_user(db: &Database, owner: &str) -> String {
        let user = db
            .create_user(
                &UserDraft {
                    username: "sync.manager".to_owned(),
                    display_name: "Manager".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Manager.code().to_owned()],
                },
                Some(owner),
            )
            .await
            .unwrap();
        assert!(user.permits(Permission::Sync));
        user.id
    }

    fn remote_event(tenant: &str, branch: &str, event_id: &str, payload: &str) -> SyncEvent {
        SyncEvent {
            event_id: event_id.to_owned(),
            tenant_id: tenant.to_owned(),
            branch_id: branch.to_owned(),
            terminal_id: None,
            entity_type: "invoice".to_owned(),
            entity_id: "invoice-remote".to_owned(),
            operation: "create".to_owned(),
            payload_json: payload.to_owned(),
            status: SyncStatus::Pending,
            attempts: 0,
            last_error: None,
            created_at: 1,
            sent_at: None,
            applied_at: None,
        }
    }

    #[tokio::test]
    async fn separate_supplier_returns_from_one_batch_have_distinct_entity_ids() {
        let (_dir, db, owner, medicine) = prepared().await;
        db.return_to_supplier(&medicine, "A1", 1, Some("first"), Some(&owner))
            .await
            .unwrap();
        db.return_to_supplier(&medicine, "A1", 1, Some("second"), Some(&owner))
            .await
            .unwrap();
        let mut events = db.pending_sync_events(Some(&owner), 10).await.unwrap();
        events.retain(|event| event.entity_type == "supplier_return");
        assert_eq!(events.len(), 2);
        assert_ne!(events[0].entity_id, events[1].entity_id);
        let first: serde_json::Value = serde_json::from_str(&events[0].payload_json).unwrap();
        let second: serde_json::Value = serde_json::from_str(&events[1].payload_json).unwrap();
        assert_eq!(first["batch_id"], second["batch_id"]);
    }

    #[tokio::test]
    async fn finalized_invoice_outbox_is_atomic_and_loopback_retries_are_counted() {
        let (_dir, db, owner, medicine) = prepared().await;
        let invoice = InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: None,
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Cash,
            lines: vec![SaleLineDraft {
                medicine_id: medicine,
                units: 1,
                discount_bp: 0,
            }],
        };
        let before: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'invoice'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(before, 0);
        let mut failing_invoice = invoice.clone();
        failing_invoice.lines[0].units = 5;
        assert!(
            db.create_invoice(&failing_invoice, Some(&owner))
                .await
                .is_err()
        );
        let rolled_back: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'invoice'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(rolled_back, 0);
        db.create_invoice(&invoice, Some(&owner)).await.unwrap();
        let event_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'invoice'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(event_count, 1);
        let actor = sync_user(&db, &owner).await;
        let failing_transport = FailingTransport;
        assert_eq!(
            db.sync_pending(&failing_transport, Some(&actor), 20)
                .await
                .unwrap(),
            0
        );
        let failed = db
            .pending_sync_events(Some(&actor), 20)
            .await
            .unwrap()
            .into_iter()
            .find(|event| event.entity_type == "invoice")
            .expect("failed invoice event");
        assert_eq!(failed.status, SyncStatus::Failed);
        assert_eq!(failed.attempts, 1);
        assert_eq!(failed.last_error.as_deref(), Some("temporary outage"));

        let transport = LoopbackTransport::default();
        // Medicine + batch + stock-receipt events from setup are pending
        // alongside the invoice.
        assert_eq!(
            db.sync_pending(&transport, Some(&actor), 20).await.unwrap(),
            4
        );
        assert_eq!(transport.received().unwrap().len(), 4);
        let sent = transport
            .received()
            .unwrap()
            .into_iter()
            .find(|event| event.entity_type == "invoice")
            .expect("sent invoice event");
        let stored: (String, i64) =
            sqlx::query_as("SELECT status, attempts FROM sync_outbox WHERE event_id = ?")
                .bind(sent.event_id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(stored, ("sent".to_owned(), 2));
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "this integration case verifies idempotent apply and both local and merged conflict decisions"
    )]
    async fn remote_event_application_is_idempotent_and_conflicts_require_resolution() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let incoming = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "remote-event-1",
            r#"{"total":100}"#,
        );
        assert_eq!(
            db.apply_remote_event(&incoming, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        assert_eq!(db.bootstrap_invoice_count(Some(&actor)).await.unwrap(), 1);
        assert_eq!(
            db.apply_remote_event(&incoming, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );

        // A locally pending finalized invoice with a divergent remote version is not overwritten.
        let local = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "local-event-2",
            r#"{"total":200}"#,
        );
        let mut transaction = db.pool.begin().await.unwrap();
        super::insert_outbox_event(&mut transaction, &local, SyncStatus::Pending, 2, None)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        let remote = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "remote-event-2",
            r#"{"total":201}"#,
        );
        assert_eq!(
            db.apply_remote_event(&remote, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Conflict
        );
        let conflicts = db.sync_conflicts(Some(&actor)).await.unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].resolution, SyncConflictResolution::Pending);
        db.resolve_sync_conflict(
            &conflicts[0].id,
            SyncConflictResolution::Local,
            None,
            Some(&actor),
        )
        .await
        .unwrap();
        assert_eq!(
            db.sync_conflicts(Some(&actor)).await.unwrap()[0].resolution,
            SyncConflictResolution::Local
        );

        let mut local_merged = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "local-event-3",
            r#"{"total":300}"#,
        );
        local_merged.entity_id = "invoice-merged".to_owned();
        let mut transaction = db.pool.begin().await.unwrap();
        super::insert_outbox_event(
            &mut transaction,
            &local_merged,
            SyncStatus::Pending,
            3,
            None,
        )
        .await
        .unwrap();
        transaction.commit().await.unwrap();

        let mut remote_merged = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "remote-event-3",
            r#"{"total":301}"#,
        );
        remote_merged.entity_id = "invoice-merged".to_owned();
        assert_eq!(
            db.apply_remote_event(&remote_merged, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Conflict
        );
        let merged_conflict = db
            .sync_conflicts(Some(&actor))
            .await
            .unwrap()
            .into_iter()
            .find(|conflict| conflict.event_id == remote_merged.event_id)
            .unwrap();
        db.resolve_sync_conflict(
            &merged_conflict.id,
            SyncConflictResolution::Merged,
            Some(r#"{"total":302}"#),
            Some(&actor),
        )
        .await
        .unwrap();
        assert_eq!(
            db.apply_remote_event(&remote_merged, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );
        let merged_payload: String = sqlx::query_scalar(
            "SELECT payload_json FROM sync_outbox WHERE event_id = 'remote-event-3'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(merged_payload, r#"{"total":302}"#);
    }

    #[tokio::test]
    async fn remote_non_invoice_events_write_bootstrap_mirrors_idempotently() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let tenant = &installation.tenant_id;
        let branch = &installation.branch_id;

        let mut purchase = remote_event(
            tenant,
            branch,
            "mirror-purchase-1",
            r#"{"invoice_number":"PB-9","invoice_date":"2026-12-01","supplier_id":"supplier-1","supplier_name":"Chennai Pharma","total_paise":1500,"tax_paise":180,"grand_total_paise":1680,"created_at":100,"lines":[{"medicine_id":"med-1","medicine_name":"Paracetamol","batch_number":"B1","expiry":"2999-12-31","units":10,"free_units":0,"unit_cost_paise":150,"mrp_paise":200,"line_total_paise":1500}]}"#,
        );
        purchase.entity_type = "purchase_bill".to_owned();
        purchase.entity_id = "purchase-remote".to_owned();

        let mut customer_return = remote_event(
            tenant,
            branch,
            "mirror-return-1",
            r#"{"invoice_id":"inv-1","invoice_number":"A/1","credit_note_number":"A/1-R01","medicine_id":"med-1","units":2,"total_paise":4000,"created_at":101}"#,
        );
        customer_return.entity_type = "customer_return".to_owned();
        customer_return.entity_id = "return-remote".to_owned();

        let mut audit = remote_event(
            tenant,
            branch,
            "mirror-audit-1",
            r#"{"audit_date":"2026-12-13","total_variance":-3,"created_at":102,"lines":[{"medicine_id":"med-1","batch_id":"batch-1","batch_number":"B1","system_units":10,"counted_units":7,"variance":-3}]}"#,
        );
        audit.entity_type = "stock_audit".to_owned();
        audit.entity_id = "audit-remote".to_owned();

        for event in [&purchase, &customer_return, &audit] {
            assert_eq!(
                db.apply_remote_event(event, Some(&actor)).await.unwrap(),
                RemoteApplyOutcome::Applied
            );
            assert_eq!(
                db.apply_remote_event(event, Some(&actor)).await.unwrap(),
                RemoteApplyOutcome::AlreadyApplied
            );
        }

        let purchase_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bootstrap_purchase_bills")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let purchase_lines: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bootstrap_purchase_bill_lines")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let grand_total: i64 =
            sqlx::query_scalar("SELECT grand_total_paise FROM bootstrap_purchase_bills")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let return_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bootstrap_customer_returns")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let audit_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bootstrap_stock_audits")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        let audit_lines: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bootstrap_stock_audit_lines")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(
            (
                purchase_count,
                purchase_lines,
                grand_total,
                return_count,
                audit_count,
                audit_lines
            ),
            (1, 1, 1680, 1, 1, 1)
        );
    }

    #[tokio::test]
    async fn remote_medicine_master_applies_and_updates_descriptive_fields() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;

        let mut create = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "medicine-event-1",
            r#"{"medicine_id":"med-remote-1","name":"Dolo 650","generic_name":"Paracetamol","manufacturer":"Micro Labs","strength":"650 mg","dosage_form":"Tablet","schedule":"general","hsn_code":"30049099","gst_rate_percent":12,"units_per_strip":10,"strips_per_box":10,"reorder_level_units":20,"rack":"R1","bin":"B2","ptr_per_unit_paise":null,"barcodes":["890555000111"],"created_at":100}"#,
        );
        create.entity_type = "medicine".to_owned();
        create.entity_id = "med-remote-1".to_owned();
        assert_eq!(
            db.apply_remote_event(&create, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        assert_eq!(
            db.apply_remote_event(&create, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );

        let medicines = db.medicines().await.unwrap();
        let remote = medicines
            .iter()
            .find(|medicine| medicine.id == "med-remote-1")
            .expect("replicated medicine");
        assert_eq!(remote.name, "Dolo 650");
        assert_eq!(remote.barcodes, ["890555000111"]);
        assert_eq!(remote.rack.as_deref(), Some("R1"));

        let mut update = create.clone();
        update.event_id = "medicine-event-2".to_owned();
        update.operation = "update".to_owned();
        update.payload_json = r#"{"medicine_id":"med-remote-1","name":"Dolo 650 Forte","generic_name":"Paracetamol","manufacturer":"Micro Labs","strength":"650 mg","dosage_form":"Tablet","schedule":"h1","hsn_code":"30049099","gst_rate_percent":12,"units_per_strip":10,"strips_per_box":5,"reorder_level_units":30,"rack":"R9","bin":"B9","ptr_per_unit_paise":1500,"barcodes":["890555000222"],"created_at":100}"#.to_owned();
        assert_eq!(
            db.apply_remote_event(&update, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let medicines = db.medicines().await.unwrap();
        let remote = medicines
            .iter()
            .find(|medicine| medicine.id == "med-remote-1")
            .unwrap();
        assert_eq!(remote.name, "Dolo 650 Forte");
        assert_eq!(remote.schedule_code, "h1");
        assert_eq!(remote.barcodes, ["890555000222"]);
        assert_eq!(remote.rack.as_deref(), Some("R9"));
    }

    #[tokio::test]
    async fn remote_customer_supplier_doctor_masters_apply_live() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let mut customer = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "customer-event-1",
            r#"{"customer_id":"customer-remote-1","name":"Meena","phone":"9876543210","address":null,"gstin":null,"account_type":"retail","trade_discount_bp":0,"credit_limit_paise":null,"minimum_order_paise":null,"is_active":true,"created_at":100}"#,
        );
        customer.entity_type = "customer".to_owned();
        customer.entity_id = "customer-remote-1".to_owned();
        assert_eq!(
            db.apply_remote_event(&customer, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        let customers = db.customers(true).await.unwrap();
        let meena = customers
            .iter()
            .find(|row| row.id == "customer-remote-1")
            .expect("replicated customer");
        assert_eq!(meena.name, "Meena");

        // Update renames live; a second customer reusing the phone is skipped.
        let mut update = customer.clone();
        update.event_id = "customer-event-2".to_owned();
        update.operation = "update".to_owned();
        update.payload_json = r#"{"customer_id":"customer-remote-1","name":"Meena K","phone":"9876543210","address":null,"gstin":null,"account_type":"retail","trade_discount_bp":0,"credit_limit_paise":null,"minimum_order_paise":null,"is_active":true,"created_at":100}"#.to_owned();
        assert_eq!(
            db.apply_remote_event(&update, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let mut clash = customer.clone();
        clash.event_id = "customer-event-3".to_owned();
        clash.entity_id = "customer-remote-2".to_owned();
        clash.payload_json = r#"{"customer_id":"customer-remote-2","name":"Other","phone":"9876543210","address":null,"gstin":null,"account_type":"retail","trade_discount_bp":0,"credit_limit_paise":null,"minimum_order_paise":null,"is_active":true,"created_at":100}"#.to_owned();
        assert_eq!(
            db.apply_remote_event(&clash, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let customers = db.customers(true).await.unwrap();
        assert_eq!(
            customers
                .iter()
                .filter(|row| row.phone == "9876543210")
                .count(),
            1
        );
        assert_eq!(
            customers
                .iter()
                .find(|row| row.id == "customer-remote-1")
                .unwrap()
                .name,
            "Meena K"
        );

        let mut supplier = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "supplier-event-1",
            r#"{"supplier_id":"supplier-remote-1","name":"Chennai Pharma","phone":"9876543210","gstin":"33ABCDE1234F1Z5","created_at":100}"#,
        );
        supplier.entity_type = "supplier".to_owned();
        supplier.entity_id = "supplier-remote-1".to_owned();
        assert_eq!(
            db.apply_remote_event(&supplier, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        let suppliers = db.suppliers().await.unwrap();
        assert!(suppliers.iter().any(|row| row.id == "supplier-remote-1"));

        let mut doctor = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "doctor-event-1",
            r#"{"doctor_id":"doctor-remote-1","name":"Dr. Priya","registration_number":"TN-001","specialty":"General","phone":"9876543211","commission_bp":500,"is_active":true,"created_at":100}"#,
        );
        doctor.entity_type = "doctor".to_owned();
        doctor.entity_id = "doctor-remote-1".to_owned();
        assert_eq!(
            db.apply_remote_event(&doctor, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let doctors = db.doctors(None).await.unwrap();
        let priya = doctors
            .iter()
            .find(|row| row.id == "doctor-remote-1")
            .expect("replicated doctor");
        assert_eq!(priya.name, "Dr. Priya");
        assert_eq!(priya.commission_bp, 500);
    }

    #[tokio::test]
    async fn remote_batch_master_applies_without_touching_on_hand() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;

        // Local receive emits batch + stock_receipt events.
        db.receive_stock(
            &medicine,
            &StockReceipt {
                batch_number: "LOCAL1".to_owned(),
                expiry: BusinessDate::parse("2999-12-31").unwrap(),
                units: 4,
                cost_per_unit: Money::from_paise(100),
                mrp_per_unit: Money::from_paise(200),
            },
            Some(&owner),
        )
        .await
        .unwrap();
        let pending = db.pending_sync_events(Some(&actor), 20).await.unwrap();
        assert!(
            pending.iter().any(|e| e.entity_type == "batch"),
            "{pending:?}"
        );
        assert!(pending.iter().any(|e| e.entity_type == "stock_receipt"));

        let mut upsert = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "batch-event-1",
            &format!(
                r#"{{"batch_id":"batch-remote-1","medicine_id":"{medicine}","batch_number":"RB1","expiry":"2999-12-31","received_on":"2026-12-01","units_received":40,"unit_cost_paise":12500,"mrp_per_unit_paise":20000,"created_at":100}}"#
            ),
        );
        upsert.entity_type = "batch".to_owned();
        upsert.entity_id = "batch-remote-1".to_owned();
        upsert.operation = "create".to_owned();
        assert_eq!(
            db.apply_remote_event(&upsert, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let row: (i64, i64, i64) = sqlx::query_as(
            "SELECT units_received, units_on_hand, cost_per_unit_paise FROM batches WHERE id = 'batch-remote-1'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(row, (40, 0, 12_500));
    }

    #[tokio::test]
    async fn remote_purchase_receipt_and_supplier_return_apply_live_stock() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let supplier_id = db
            .create_supplier(&dzybills_domain::SupplierDraft {
                name: "Local Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();

        let mut purchase = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "live-purchase-1",
            &format!(
                r#"{{"invoice_number":"PB-LIVE-1","invoice_date":"2026-12-01","supplier_id":"{supplier_id}","supplier_name":"Local Supplier","notes":null,"total_paise":1500,"tax_paise":180,"grand_total_paise":1680,"created_at":100,"finalized":true,"lines":[{{"id":"line-1","medicine_id":"{medicine}","batch_id":"batch-live-1","medicine_name":"Paracetamol","batch_number":"LB1","expiry":"2999-12-31","units":10,"free_units":0,"unit_cost_paise":150,"mrp_paise":200,"line_total_paise":1500,"gst_rate":12,"inter_state":false,"taxable_paise":1500,"cgst_paise":90,"sgst_paise":90,"igst_paise":0}}]}}"#
            ),
        );
        purchase.entity_type = "purchase_bill".to_owned();
        purchase.entity_id = "purchase-live-1".to_owned();
        assert_eq!(
            db.apply_remote_event(&purchase, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        let batch: (i64, i64) = sqlx::query_as(
            "SELECT units_received, units_on_hand FROM batches WHERE id = 'batch-live-1'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(batch, (10, 10));
        assert_eq!(
            db.apply_remote_event(&purchase, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );
        let batch: (i64, i64) = sqlx::query_as(
            "SELECT units_received, units_on_hand FROM batches WHERE id = 'batch-live-1'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(batch, (10, 10), "re-apply must not double-count stock");

        let mut receipt = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "live-receipt-1",
            &format!(
                r#"{{"medicine_id":"{medicine}","batch_id":"batch-live-1","batch_number":"LB1","expiry":"2999-12-31","received_on":"2026-12-01","units":5,"unit_cost_paise":150,"mrp_paise":200,"units_on_hand":15,"reference":"LB1","created_at":101}}"#
            ),
        );
        receipt.entity_type = "stock_receipt".to_owned();
        receipt.entity_id = "receipt-live-1".to_owned();
        assert_eq!(
            db.apply_remote_event(&receipt, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );

        let mut supplier_return = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "live-supplier-return-1",
            &format!(
                r#"{{"medicine_id":"{medicine}","batch_id":"batch-live-1","batch_number":"LB1","units":3,"units_on_hand":12,"reason":"damaged","created_at":102}}"#
            ),
        );
        supplier_return.entity_type = "supplier_return".to_owned();
        supplier_return.entity_id = "supplier-return-live-1".to_owned();
        supplier_return.operation = "update".to_owned();
        assert_eq!(
            db.apply_remote_event(&supplier_return, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );

        let on_hand: i64 =
            sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = 'batch-live-1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(on_hand, 12);
        let movements: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM stock_movements WHERE batch_id = 'batch-live-1'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(
            movements, 3,
            "purchase + receipt + supplier return movements"
        );
    }

    fn typed_event(
        tenant: &str,
        branch: &str,
        event_id: &str,
        entity_type: &str,
        entity_id: &str,
        operation: &str,
        payload: &str,
    ) -> SyncEvent {
        let mut event = remote_event(tenant, branch, event_id, payload);
        event.entity_type = entity_type.to_owned();
        event.entity_id = entity_id.to_owned();
        event.operation = operation.to_owned();
        event
    }

    async fn live_customer_and_doctor(db: &Database, owner: &str) -> (String, String) {
        let customer_id = db
            .create_customer(&CustomerDraft {
                name: "Meena".to_owned(),
                phone: "9876543210".to_owned(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let doctor_id = db
            .create_doctor(
                &DoctorDraft {
                    name: "Dr. Priya".to_owned(),
                    registration_number: "TN-DOC-1".to_owned(),
                    specialty: "General".to_owned(),
                    phone: "9876543211".to_owned(),
                    commission_bp: 500,
                    is_active: true,
                },
                Some(owner),
            )
            .await
            .unwrap();
        (customer_id, doctor_id)
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "one scenario asserts every effect of a live invoice apply"
    )]
    async fn remote_invoice_applies_live_with_all_effects() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let (customer_id, doctor_id) = live_customer_and_doctor(&db, &owner).await;
        let scheduled = db
            .create_medicine(&MedicineDraft {
                name: "Amoxicillin".to_owned(),
                generic_name: None,
                manufacturer: None,
                strength: None,
                dosage_form: "Capsule".to_owned(),
                schedule: DrugSchedule::H,
                hsn_code: "30049099".to_owned(),
                gst_rate_percent: 12,
                pack: PackConfiguration {
                    units_per_strip: 10,
                    strips_per_box: 10,
                },
                reorder_level_units: 1,
                barcode: None,
            })
            .await
            .unwrap();
        db.receive_stock(
            &scheduled,
            &StockReceipt {
                batch_number: "H1".to_owned(),
                expiry: BusinessDate::parse("2999-12-31").unwrap(),
                units: 5,
                cost_per_unit: Money::from_paise(80),
                mrp_per_unit: Money::from_paise(100),
            },
            Some(&owner),
        )
        .await
        .unwrap();
        let batch_a1: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'A1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let batch_h: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'H1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();

        let payload = format!(
            r#"{{"invoice_number":"A/26-27/0001","payment_mode":"cash","taxable_paise":625,"cgst_paise":38,"sgst_paise":37,"igst_paise":0,"round_off_paise":0,"total_paise":700,"discount_bp":0,"discount_paise":0,"tenders":[{{"mode":"cash","amount_paise":500}},{{"mode":"credit","amount_paise":200}}],"doctor_id":"{doctor_id}","doctor_commission_bp":500,"doctor_commission_paise":31,"customer_id":"{customer_id}","customer_name":"Meena","customer_phone":"9876543210","patient_address":"12 Anna Salai","doctor_name":"Dr. Priya","prescriber_registration_number":"TN-DOC-1","prescription_number":"RX-9","fiscal_year":"26-27","invoice_date":"2026-12-01","customer_gstin":null,"place_of_supply":"33","channel":"retail","trade_discount_bp":0,"loyalty_points_earned":6,"loyalty_points_redeemed":2,"loyalty_discount_paise":0,"created_at":100,"lines":[{{"id":"line-live-1","schedule_code":"general","price_source":"mrp","medicine_id":"{medicine}","batch_id":"{batch_a1}","medicine_name":"Paracetamol","hsn_code":"30049099","batch_number":"A1","expiry":"2999-12-31","units":3,"free_units":0,"offer_name":null,"unit_price_paise":200,"discount_bp":0,"discount_paise":0,"gst_rate_percent":12,"taxable_paise":536,"cgst_paise":32,"sgst_paise":32,"igst_paise":0,"total_paise":600,"cost_per_unit_paise":100}},{{"id":"line-live-2","schedule_code":"h","price_source":"mrp","medicine_id":"{scheduled}","batch_id":"{batch_h}","medicine_name":"Amoxicillin","hsn_code":"30049099","batch_number":"H1","expiry":"2999-12-31","units":1,"free_units":0,"offer_name":null,"unit_price_paise":100,"discount_bp":0,"discount_paise":0,"gst_rate_percent":12,"taxable_paise":89,"cgst_paise":6,"sgst_paise":5,"igst_paise":0,"total_paise":100,"cost_per_unit_paise":80}}]}}"#
        );
        let invoice = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "live-invoice-1",
            "invoice",
            "invoice-live-1",
            "create",
            &payload,
        );
        assert_eq!(
            db.apply_remote_event(&invoice, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );

        let on_hand_a1: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_a1)
            .fetch_one(&db.pool)
            .await
            .unwrap();
        let on_hand_h: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_h)
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!((on_hand_a1, on_hand_h), (1, 4));

        let counts: (i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM invoices WHERE id = 'invoice-live-1'),
                    (SELECT COUNT(*) FROM invoice_lines WHERE invoice_id = 'invoice-live-1'),
                    (SELECT COUNT(*) FROM invoice_lines WHERE id = 'line-live-1'),
                    (SELECT COALESCE(SUM(amount_paise), 0) FROM invoice_tenders WHERE invoice_id = 'invoice-live-1'),
                    (SELECT COUNT(*) FROM stock_movements WHERE kind = 'sale' AND batch_id IN (?, ?)),
                    (SELECT COUNT(*) FROM prescriptions WHERE invoice_id = 'invoice-live-1'),
                    (SELECT COUNT(*) FROM doctor_commission_entries WHERE invoice_id = 'invoice-live-1' AND amount_paise = 31),
                    (SELECT COUNT(*) FROM customer_ledger_entries WHERE invoice_id = 'invoice-live-1' AND kind = 'credit_purchase' AND amount_paise = 200)",
        )
        .bind(&batch_a1)
        .bind(&batch_h)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(counts, (1, 2, 1, 700, 2, 1, 1, 1));

        let points = db
            .customer_loyalty_points(&customer_id, Some(&owner))
            .await
            .unwrap();
        assert_eq!(points, 4);

        assert_eq!(
            db.apply_remote_event(&invoice, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );
        let on_hand_after_reapply: i64 =
            sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
                .bind(&batch_a1)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(
            on_hand_after_reapply, 1,
            "re-apply must not decrement twice"
        );
    }

    #[tokio::test]
    async fn remote_invoice_number_collision_disambiguates_by_terminal() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let batch_a1: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'A1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let payload = |entity: &str| {
            format!(
                r#"{{"invoice_number":"A/26-27/0001","payment_mode":"cash","taxable_paise":179,"cgst_paise":11,"sgst_paise":10,"total_paise":200,"created_at":100,"lines":[{{"id":"{entity}-line","medicine_id":"{medicine}","batch_id":"{batch_a1}","medicine_name":"Paracetamol","hsn_code":"30049099","batch_number":"A1","expiry":"2999-12-31","units":1,"unit_price_paise":200,"gst_rate_percent":12,"taxable_paise":179,"cgst_paise":11,"sgst_paise":10,"total_paise":200,"cost_per_unit_paise":100}}]}}"#
            )
        };
        let mut first = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "collision-1",
            "invoice",
            "collision-invoice-1",
            "create",
            &payload("collision-invoice-1"),
        );
        first.terminal_id = Some(installation.terminal_id.clone());
        let mut second = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "collision-2",
            "invoice",
            "collision-invoice-2",
            "create",
            &payload("collision-invoice-2"),
        );
        second.terminal_id = Some(installation.terminal_id.clone());
        assert_eq!(
            db.apply_remote_event(&first, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        assert_eq!(
            db.apply_remote_event(&second, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let numbers: Vec<String> =
            sqlx::query_scalar("SELECT invoice_number FROM invoices ORDER BY invoice_number")
                .fetch_all(&db.pool)
                .await
                .unwrap();
        assert_eq!(numbers.len(), 2);
        assert_eq!(numbers[0], "A/26-27/0001");
        assert!(numbers[1].starts_with("A/26-27/0001-"), "{numbers:?}");
    }

    #[tokio::test]
    async fn remote_return_and_audit_apply_live() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let (customer_id, doctor_id) = live_customer_and_doctor(&db, &owner).await;
        let batch_a1: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'A1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let invoice_payload = format!(
            r#"{{"invoice_number":"A/26-27/0042","payment_mode":"credit","taxable_paise":357,"cgst_paise":21,"sgst_paise":22,"total_paise":400,"tenders":[{{"mode":"credit","amount_paise":400}}],"doctor_id":"{doctor_id}","doctor_commission_bp":500,"doctor_commission_paise":18,"customer_id":"{customer_id}","fiscal_year":"26-27","invoice_date":"2026-12-01","loyalty_points_earned":4,"loyalty_points_redeemed":0,"loyalty_discount_paise":0,"created_at":100,"lines":[{{"id":"return-line-1","medicine_id":"{medicine}","batch_id":"{batch_a1}","medicine_name":"Paracetamol","hsn_code":"30049099","batch_number":"A1","expiry":"2999-12-31","units":2,"unit_price_paise":200,"gst_rate_percent":12,"taxable_paise":357,"cgst_paise":21,"sgst_paise":22,"total_paise":400,"cost_per_unit_paise":100}}]}}"#
        );
        let invoice = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "return-invoice-1",
            "invoice",
            "return-invoice-1",
            "create",
            &invoice_payload,
        );
        assert_eq!(
            db.apply_remote_event(&invoice, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );

        let return_payload = format!(
            r#"{{"invoice_id":"return-invoice-1","invoice_number":"A/26-27/0042","credit_note_number":"A/26-27/0042-R01","invoice_line_id":"return-line-1","medicine_id":"{medicine}","batch_id":"{batch_a1}","units":1,"unit_price_paise":200,"gst_rate_percent":12,"line_total_paise":200,"taxable_paise":179,"cgst_paise":11,"sgst_paise":10,"igst_paise":0,"round_off_paise":0,"total_paise":200,"reason":"damaged","created_at":101}}"#
        );
        let customer_return = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "live-return-1",
            "customer_return",
            "customer-return-live-1",
            "create",
            &return_payload,
        );
        assert_eq!(
            db.apply_remote_event(&customer_return, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_a1)
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(on_hand, 3, "4 received - 2 sold + 1 returned");
        let counts: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM sales_returns WHERE id = 'customer-return-live-1'),
                    (SELECT COUNT(*) FROM sales_return_lines WHERE sales_return_id = 'customer-return-live-1' AND invoice_line_id = 'return-line-1'),
                    (SELECT COUNT(*) FROM customer_ledger_entries WHERE kind = 'credit_return' AND amount_paise = 200),
                    (SELECT COUNT(*) FROM doctor_commission_entries WHERE source_type = 'return' AND amount_paise < 0)",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(counts, (1, 1, 1, 1));
        let points = db
            .customer_loyalty_points(&customer_id, Some(&owner))
            .await
            .unwrap();
        assert_eq!(points, 2, "4 earned - 2 reversed on half return");

        let audit_payload = format!(
            r#"{{"audit_date":"2026-12-13","total_variance":4,"created_at":102,"lines":[{{"medicine_id":"{medicine}","batch_id":"{batch_a1}","batch_number":"A1","system_units":3,"counted_units":7,"variance":4}}]}}"#
        );
        let audit = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "live-audit-1",
            "stock_audit",
            "audit-live-1",
            "create",
            &audit_payload,
        );
        assert_eq!(
            db.apply_remote_event(&audit, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_a1)
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(on_hand, 7);
        let audit_lines: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM stock_audit_lines WHERE stock_audit_id = 'audit-live-1' AND variance = 4",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(audit_lines, 1);
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "each ledger writer's emitted event is asserted in one place"
    )]
    async fn ledger_payment_writers_enqueue_sync_events() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let (customer_id, doctor_id) = live_customer_and_doctor(&db, &owner).await;
        let supplier_id = db
            .create_supplier(&dzybills_domain::SupplierDraft {
                name: "Local Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();
        db.record_customer_payment(
            &customer_id,
            Money::from_paise(5_000),
            Some("counter"),
            Some(&owner),
        )
        .await
        .unwrap();
        db.record_customer_opening_balance(
            &customer_id,
            Money::from_paise(8_000),
            None,
            Some(&owner),
        )
        .await
        .unwrap();
        let supplier_payment = db
            .record_supplier_payment(
                &dzybills_domain::SupplierPaymentDraft {
                    supplier_id: supplier_id.clone(),
                    purchase_order_id: None,
                    amount: Money::from_paise(7_000),
                    mode: dzybills_domain::SupplierPaymentMode::Bank,
                    reference: Some("CHQ-1".to_owned()),
                    paid_on: BusinessDate::parse("2026-12-01").unwrap(),
                    notes: None,
                },
                Some(&owner),
            )
            .await
            .unwrap();
        let payout_id = db
            .record_doctor_payout(
                &dzybills_domain::DoctorPayoutDraft {
                    doctor_id: doctor_id.clone(),
                    amount: Money::from_paise(3_000),
                    mode: dzybills_domain::DoctorPayoutMode::Upi,
                    reference: None,
                    note: Some("November".to_owned()),
                    paid_on: BusinessDate::parse("2026-12-02").unwrap(),
                },
                Some(&owner),
            )
            .await
            .unwrap();

        let events = db.pending_sync_events(Some(&owner), 30).await.unwrap();
        let find = |kind: &str| {
            events
                .iter()
                .find(|event| event.entity_type == kind)
                .unwrap_or_else(|| panic!("missing {kind} event"))
        };
        let payment = find("customer_payment");
        let payment_payload: serde_json::Value =
            serde_json::from_str(&payment.payload_json).unwrap();
        assert_eq!(payment.operation, "create");
        assert_eq!(payment_payload["customer_id"], customer_id.as_str());
        assert_eq!(payment_payload["amount_paise"], 5_000);
        assert_eq!(payment_payload["note"], "counter");
        assert_eq!(payment_payload["created_at"], payment.created_at);
        let ledger_id: String = sqlx::query_scalar(
            "SELECT id FROM customer_ledger_entries WHERE customer_id = ? AND kind = 'payment'",
        )
        .bind(&customer_id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(payment.entity_id, ledger_id);

        let opening = find("customer_opening_balance");
        let opening_payload: serde_json::Value =
            serde_json::from_str(&opening.payload_json).unwrap();
        assert_eq!(opening_payload["amount_paise"], 8_000);
        assert!(opening_payload["note"].is_null());

        let supplier_event = find("supplier_payment");
        let supplier_payload: serde_json::Value =
            serde_json::from_str(&supplier_event.payload_json).unwrap();
        assert_eq!(supplier_event.entity_id, supplier_payment.id);
        assert_eq!(supplier_payload["supplier_id"], supplier_id.as_str());
        assert_eq!(supplier_payload["amount_paise"], 7_000);
        assert_eq!(supplier_payload["mode"], "bank");
        assert_eq!(supplier_payload["reference"], "CHQ-1");
        assert_eq!(supplier_payload["paid_on"], "2026-12-01");
        assert!(supplier_payload["purchase_order_id"].is_null());
        assert!(supplier_payload["po_number"].is_null());

        let payout = find("doctor_payout");
        let payout_payload: serde_json::Value = serde_json::from_str(&payout.payload_json).unwrap();
        assert_eq!(payout.entity_id, payout_id);
        assert_eq!(payout_payload["doctor_id"], doctor_id.as_str());
        assert_eq!(payout_payload["amount_paise"], 3_000);
        assert_eq!(payout_payload["mode"], "upi");
        assert_eq!(payout_payload["note"], "November");
        for event in [&payment, &opening, &supplier_event, &payout] {
            event.validate().unwrap();
        }
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "a two-terminal replay sequence is kept as one readable scenario"
    )]
    async fn remote_ledger_payments_apply_live() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let (customer_id, doctor_id) = live_customer_and_doctor(&db, &owner).await;
        let supplier_id = db
            .create_supplier(&dzybills_domain::SupplierDraft {
                name: "Local Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();

        let opening = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-open-1",
            "customer_opening_balance",
            "open-remote-1",
            "create",
            &format!(
                r#"{{"customer_id":"{customer_id}","amount_paise":8000,"note":null,"created_at":100}}"#
            ),
        );
        let payment = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-pay-1",
            "customer_payment",
            "pay-remote-1",
            "create",
            &format!(
                r#"{{"customer_id":"{customer_id}","amount_paise":5000,"note":"counter","created_at":101}}"#
            ),
        );
        let supplier_payment = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-sup-1",
            "supplier_payment",
            "sup-pay-remote-1",
            "create",
            &format!(
                r#"{{"supplier_id":"{supplier_id}","purchase_order_id":"po-missing","po_number":"PO-9","amount_paise":7000,"mode":"bank","reference":"CHQ-1","paid_on":"2026-12-01","notes":null,"created_at":102}}"#
            ),
        );
        let payout = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-doc-1",
            "doctor_payout",
            "doc-pay-remote-1",
            "create",
            &format!(
                r#"{{"doctor_id":"{doctor_id}","amount_paise":3000,"mode":"upi","reference":null,"note":"November","paid_on":"2026-12-02","created_at":103}}"#
            ),
        );
        for event in [&opening, &payment, &supplier_payment, &payout] {
            assert_eq!(
                db.apply_remote_event(event, Some(&actor)).await.unwrap(),
                RemoteApplyOutcome::Applied
            );
        }
        assert_eq!(
            db.apply_remote_event(&payment, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );

        let statement = db.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.outstanding.paise(), 3_000);
        let counts: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM customer_ledger_entries WHERE id = 'pay-remote-1' AND kind = 'payment' AND amount_paise = 5000),
                    (SELECT COUNT(*) FROM customer_ledger_entries WHERE customer_id = ? AND kind = 'opening' AND amount_paise = 8000),
                    (SELECT COUNT(*) FROM supplier_payments WHERE id = 'sup-pay-remote-1' AND amount_paise = 7000 AND mode = 'bank' AND purchase_order_id IS NULL),
                    (SELECT COUNT(*) FROM doctor_payouts WHERE id = 'doc-pay-remote-1' AND amount_paise = 3000 AND mode = 'upi')",
        )
        .bind(&customer_id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(counts, (1, 1, 1, 1));

        // A second terminal's opening balance loses: once per customer.
        let second_opening = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-open-2",
            "customer_opening_balance",
            "open-remote-2",
            "create",
            &format!(
                r#"{{"customer_id":"{customer_id}","amount_paise":9999,"note":null,"created_at":104}}"#
            ),
        );
        assert_eq!(
            db.apply_remote_event(&second_opening, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        let openings: (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(amount_paise), 0) FROM customer_ledger_entries
             WHERE customer_id = ? AND kind = 'opening'",
        )
        .bind(&customer_id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(openings, (1, 8_000));

        // A payment for a customer that has not replicated is recorded only.
        let ghost = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-ghost-1",
            "customer_payment",
            "pay-ghost-1",
            "create",
            r#"{"customer_id":"ghost-customer","amount_paise":100,"note":null,"created_at":105}"#,
        );
        assert_eq!(
            db.apply_remote_event(&ghost, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let ghost_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM customer_ledger_entries WHERE id = 'pay-ghost-1'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(ghost_rows, 0);
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "daybook and promise writers are asserted together over one fixture"
    )]
    async fn daybook_and_promise_writers_enqueue_sync_events() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let expense = db
            .create_expense(
                &dzybills_domain::ExpenseDraft {
                    date: BusinessDate::parse("2026-12-01").unwrap(),
                    category: dzybills_domain::ExpenseCategory::Rent,
                    amount: Money::from_paise(50_000),
                    mode: dzybills_domain::ExpenseMode::Bank,
                    note: Some("December rent".to_owned()),
                },
                Some(&owner),
            )
            .await
            .unwrap();
        let first = db
            .save_cash_reconciliation(
                BusinessDate::parse("2026-12-01").unwrap(),
                Money::from_paise(10_000),
                Money::from_paise(9_000),
                None,
                Some(&owner),
            )
            .await
            .unwrap();
        let second = db
            .save_cash_reconciliation(
                BusinessDate::parse("2026-12-01").unwrap(),
                Money::from_paise(10_000),
                Money::from_paise(9_500),
                Some("recount"),
                Some(&owner),
            )
            .await
            .unwrap();
        assert_eq!(first.date, second.date);
        db.delete_expense(&expense.id, Some(&owner)).await.unwrap();
        let promise_id = db
            .create_promise_order(
                &dzybills_domain::PromiseOrderDraft {
                    medicine_id: None,
                    medicine_name: "Sunphan".to_owned(),
                    quantity: 2,
                    customer_id: None,
                    customer_name: Some("Meena".to_owned()),
                    customer_phone: None,
                    notes: None,
                },
                Some(&owner),
            )
            .await
            .unwrap();
        assert!(
            db.fulfil_promise_order(&promise_id, Some("A/26-27/0007"), Some(&owner))
                .await
                .unwrap()
        );
        assert!(
            !db.cancel_promise_order(&promise_id, Some(&owner))
                .await
                .unwrap()
        );

        let events = db.pending_sync_events(Some(&owner), 40).await.unwrap();
        let of_type = |kind: &str| {
            events
                .iter()
                .filter(|event| event.entity_type == kind)
                .collect::<Vec<_>>()
        };
        let expense_events = of_type("expense");
        assert_eq!(expense_events.len(), 2);
        assert!(expense_events.iter().all(|e| e.entity_id == expense.id));
        let created = expense_events
            .iter()
            .find(|e| e.operation == "create")
            .unwrap();
        let created_payload: serde_json::Value =
            serde_json::from_str(&created.payload_json).unwrap();
        assert_eq!(created_payload["category"], "rent");
        assert_eq!(created_payload["amount_paise"], 50_000);
        assert_eq!(created_payload["mode"], "bank");
        assert_eq!(created_payload["business_date"], "2026-12-01");
        assert!(expense_events.iter().any(|e| e.operation == "delete"));

        let recon_events = of_type("cash_reconciliation");
        assert_eq!(recon_events.len(), 2);
        assert_eq!(recon_events[0].entity_id, recon_events[1].entity_id);
        let row_id: String = sqlx::query_scalar(
            "SELECT id FROM daily_cash_reconciliations WHERE ledger_date = '2026-12-01'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(recon_events[0].entity_id, row_id);
        let update = recon_events
            .iter()
            .find(|e| e.operation == "update")
            .expect("re-save must emit an update");
        let update_payload: serde_json::Value = serde_json::from_str(&update.payload_json).unwrap();
        assert_eq!(update_payload["counted_cash_paise"], 9_500);
        assert_eq!(update_payload["note"], "recount");
        assert!(recon_events.iter().any(|e| e.operation == "create"));

        let promise_events = of_type("promise_order");
        assert_eq!(promise_events.len(), 2);
        let fulfilled = promise_events
            .iter()
            .find(|e| e.operation == "update")
            .expect("fulfil must emit an update");
        let fulfilled_payload: serde_json::Value =
            serde_json::from_str(&fulfilled.payload_json).unwrap();
        assert_eq!(fulfilled_payload["status"], "fulfilled");
        assert_eq!(
            fulfilled_payload["fulfilled_invoice_number"],
            "A/26-27/0007"
        );
        assert!(fulfilled_payload["fulfilled_at"].as_i64().is_some());
        assert_eq!(fulfilled_payload["medicine_name"], "Sunphan");
        for event in events.iter().filter(|e| {
            matches!(
                e.entity_type.as_str(),
                "expense" | "cash_reconciliation" | "promise_order"
            )
        }) {
            event.validate().unwrap();
        }
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "one pull sequence covers create, delete, update and re-apply"
    )]
    async fn remote_daybook_and_promise_events_apply_live() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;

        let expense = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-exp-1",
            "expense",
            "exp-remote-1",
            "create",
            r#"{"business_date":"2026-12-01","category":"rent","amount_paise":50000,"mode":"bank","note":"December rent","created_at":100}"#,
        );
        assert_eq!(
            db.apply_remote_event(&expense, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let expense_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM expenses WHERE id = 'exp-remote-1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(expense_rows, 1);

        let expense_delete = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-exp-2",
            "expense",
            "exp-remote-1",
            "delete",
            r#"{"business_date":"2026-12-01","created_at":101}"#,
        );
        assert_eq!(
            db.apply_remote_event(&expense_delete, Some(&actor))
                .await
                .unwrap(),
            RemoteApplyOutcome::Applied
        );
        assert_eq!(
            db.apply_remote_event(&expense, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );
        let expense_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM expenses WHERE id = 'exp-remote-1'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(expense_rows, 0, "deleted expenses must not resurrect");

        let recon_create = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-recon-1",
            "cash_reconciliation",
            "recon-remote-1",
            "create",
            r#"{"ledger_date":"2026-12-01","opening_cash_paise":10000,"counted_cash_paise":9000,"note":null,"cash_sales_paise":0,"cash_refunds_paise":0,"cash_expenses_paise":0,"cash_supplier_payments_paise":0,"expected_cash_paise":10000,"variance_paise":-1000,"reconciled_at":102,"created_at":102}"#,
        );
        let recon_update = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-recon-2",
            "cash_reconciliation",
            "recon-remote-2",
            "update",
            r#"{"ledger_date":"2026-12-01","opening_cash_paise":10000,"counted_cash_paise":9500,"note":"recount","cash_sales_paise":100,"cash_refunds_paise":0,"cash_expenses_paise":0,"cash_supplier_payments_paise":0,"expected_cash_paise":10100,"variance_paise":-600,"reconciled_at":103,"created_at":103}"#,
        );
        for event in [&recon_create, &recon_update] {
            assert_eq!(
                db.apply_remote_event(event, Some(&actor)).await.unwrap(),
                RemoteApplyOutcome::Applied
            );
        }
        let recon: (String, i64, i64) = sqlx::query_as(
            "SELECT id, counted_cash_paise, variance_paise FROM daily_cash_reconciliations
             WHERE ledger_date = '2026-12-01'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(recon, ("recon-remote-1".to_owned(), 9_500, -600));

        let promise = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-promise-1",
            "promise_order",
            "promise-remote-1",
            "create",
            r#"{"medicine_id":"med-ghost","medicine_name":"Sunphan","quantity":2,"customer_id":null,"customer_name":"Meena","customer_phone":null,"substitute_medicine_id":null,"status":"open","notes":null,"fulfilled_invoice_number":null,"fulfilled_at":null,"created_at":104}"#,
        );
        let promise_update = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-promise-2",
            "promise_order",
            "promise-remote-1",
            "update",
            r#"{"medicine_id":"med-ghost","medicine_name":"Sunphan","quantity":2,"customer_id":null,"customer_name":"Meena","customer_phone":null,"substitute_medicine_id":null,"status":"fulfilled","notes":null,"fulfilled_invoice_number":"A/26-27/0007","fulfilled_at":105,"created_at":105}"#,
        );
        for event in [&promise, &promise_update] {
            assert_eq!(
                db.apply_remote_event(event, Some(&actor)).await.unwrap(),
                RemoteApplyOutcome::Applied
            );
        }
        let row: (Option<String>, String, String, Option<String>) = sqlx::query_as(
            "SELECT medicine_id, medicine_name, status, fulfilled_invoice_number
             FROM promise_orders WHERE id = 'promise-remote-1'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(
            row,
            (
                None,
                "Sunphan".to_owned(),
                "fulfilled".to_owned(),
                Some("A/26-27/0007".to_owned())
            )
        );
    }

    async fn second_branch(db: &Database) -> String {
        db.create_branch(
            &BranchDraft {
                name: "Second pharmacy".to_owned(),
                address: "Coimbatore".to_owned(),
                state: "Tamil Nadu".to_owned(),
                gstin: None,
                drug_license_number: None,
                invoice_prefix: "B2P1".to_owned(),
            },
            &TerminalDraft {
                name: "POS 02".to_owned(),
                code: "POS-02".to_owned(),
            },
            None,
        )
        .await
        .unwrap()
        .id
    }

    async fn switch_active_branch(db: &Database, branch_id: &str) {
        sqlx::query("UPDATE app_settings SET value = ? WHERE setting_key = 'active_branch'")
            .bind(branch_id)
            .execute(db.pool())
            .await
            .unwrap();
    }

    fn transfer_create_payload(
        from_branch: &str,
        to_branch: &str,
        medicine: &str,
        batch: &str,
    ) -> String {
        format!(
            r#"{{"transfer_number":"TR/26-27/0001","from_branch_id":"{from_branch}","to_branch_id":"{to_branch}","status":"in_transit","notes":null,"created_at":100,"lines":[{{"id":"tline-1","source_medicine_id":"{medicine}","source_batch_id":"{batch}","medicine_name":"Paracetamol","generic_name":null,"manufacturer":null,"strength":null,"dosage_form":"Tablet","schedule":"general","hsn_code":"30049099","gst_rate":12,"units_per_strip":10,"strips_per_box":10,"reorder_level_units":1,"rack":null,"bin":null,"batch_number":"A1","expiry_date":"2999-12-31","units":3,"cost_per_unit_paise":100,"mrp_per_unit_paise":200}}]}}"#
        )
    }

    fn transfer_receive_payload(from_branch: &str, to_branch: &str) -> String {
        format!(
            r#"{{"transfer_number":"TR/26-27/0001","from_branch_id":"{from_branch}","to_branch_id":"{to_branch}","status":"received","received_at":110,"created_at":110,"lines":[{{"id":"tline-1","received_units":3,"medicine_id":"dest-med-1","batch_id":"dest-batch-1","medicine_name":"Paracetamol","generic_name":null,"manufacturer":null,"strength":null,"dosage_form":"Tablet","schedule":"general","hsn_code":"30049099","gst_rate":12,"units_per_strip":10,"strips_per_box":10,"reorder_level_units":1,"rack":null,"bin":null,"batch_number":"A1","expiry_date":"2999-12-31","cost_per_unit_paise":100,"mrp_per_unit_paise":200,"received_on":"2026-12-16"}}]}}"#
        )
    }

    #[tokio::test]
    async fn remote_transfer_create_and_cancel_replay_at_origin() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let dest_branch = second_branch(&db).await;
        let batch_id: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'A1'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        let create_payload =
            transfer_create_payload(&installation.branch_id, &dest_branch, &medicine, &batch_id);
        let create = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-tr-1",
            "stock_transfer",
            "transfer-remote-1",
            "create",
            &create_payload,
        );
        assert_eq!(
            db.apply_remote_event(&create, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(on_hand, 1, "origin replay decrements the source lot");
        let movements: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM stock_movements WHERE kind = 'transfer_out' AND reference = 'TR/26-27/0001'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(movements, 1);

        let cancel = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-tr-2",
            "stock_transfer",
            "transfer-remote-1",
            "update",
            &format!(
                r#"{{"transfer_number":"TR/26-27/0001","from_branch_id":"{}","to_branch_id":"{}","status":"cancelled","created_at":111,"lines":[{{"id":"tline-1","restore_units":3}}]}}"#,
                installation.branch_id, dest_branch
            ),
        );
        assert_eq!(
            db.apply_remote_event(&cancel, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(on_hand, 4, "cancel restores the unreceived units");
        let status: String =
            sqlx::query_scalar("SELECT status FROM stock_transfers WHERE id = 'transfer-remote-1'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(status, "cancelled");
        assert_eq!(
            db.apply_remote_event(&create, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(on_hand, 4, "re-apply must not decrement twice");
    }

    #[tokio::test]
    async fn remote_transfer_receive_replays_at_destination() {
        let (_dir, db, _owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let dest_branch = second_branch(&db).await;
        let batch_id: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'A1'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        switch_active_branch(&db, &dest_branch).await;

        let create = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-tr-1",
            "stock_transfer",
            "transfer-remote-1",
            "create",
            &transfer_create_payload(&installation.branch_id, &dest_branch, &medicine, &batch_id),
        );
        assert_eq!(
            db.apply_remote_event(&create, None).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(on_hand, 4, "destination applies the create descriptively");
        let transfer_out: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM stock_movements WHERE kind = 'transfer_out'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(transfer_out, 0);

        let receive = typed_event(
            &installation.tenant_id,
            &dest_branch,
            "evt-tr-receive-1",
            "stock_transfer",
            "transfer-remote-1",
            "update",
            &transfer_receive_payload(&installation.branch_id, &dest_branch),
        );
        assert_eq!(
            db.apply_remote_event(&receive, None).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let dest_medicine_branch: String =
            sqlx::query_scalar("SELECT branch_id FROM medicines WHERE id = 'dest-med-1'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(dest_medicine_branch, dest_branch);
        let dest_batch: (i64, i64, String) = sqlx::query_as(
            "SELECT units_on_hand, units_received, branch_id FROM batches WHERE id = 'dest-batch-1'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(dest_batch, (3, 3, dest_branch.clone()));
        let movement: (i64, i64) = sqlx::query_as(
            "SELECT units_delta, units_after FROM stock_movements WHERE kind = 'transfer_in'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(movement, (3, 3));
        let header: (String, i64, i64) = sqlx::query_as(
            "SELECT t.status, l.received_units, t.received_at
             FROM stock_transfers t JOIN stock_transfer_lines l ON l.stock_transfer_id = t.id
             WHERE t.id = 'transfer-remote-1'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(header, ("received".to_owned(), 3, 110));
    }

    #[tokio::test]
    async fn remote_transfer_receive_is_descriptive_at_origin_without_conflict() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let dest_branch = second_branch(&db).await;
        let batch_id: String =
            sqlx::query_scalar("SELECT id FROM batches WHERE batch_number = 'A1'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        let create_payload =
            transfer_create_payload(&installation.branch_id, &dest_branch, &medicine, &batch_id);
        let create = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-tr-1",
            "stock_transfer",
            "transfer-remote-1",
            "create",
            &create_payload,
        );
        assert_eq!(
            db.apply_remote_event(&create, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        // The sender's own create still sits pending/sent in this outbox, as
        // after a successful push: the receive follow-up must not conflict.
        let local = typed_event(
            &installation.tenant_id,
            &installation.branch_id,
            "evt-local-tr",
            "stock_transfer",
            "transfer-remote-1",
            "create",
            &create_payload,
        );
        let mut transaction = db.pool.begin().await.unwrap();
        super::insert_outbox_event(&mut transaction, &local, SyncStatus::Pending, 2, None)
            .await
            .unwrap();
        transaction.commit().await.unwrap();

        let receive = typed_event(
            &installation.tenant_id,
            &dest_branch,
            "evt-tr-receive-1",
            "stock_transfer",
            "transfer-remote-1",
            "update",
            &transfer_receive_payload(&installation.branch_id, &dest_branch),
        );
        assert_eq!(
            db.apply_remote_event(&receive, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Applied
        );
        let header: (String, i64) = sqlx::query_as(
            "SELECT t.status, l.received_units
             FROM stock_transfers t JOIN stock_transfer_lines l ON l.stock_transfer_id = t.id
             WHERE t.id = 'transfer-remote-1'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(header, ("received".to_owned(), 3));
        let dest_batch: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM batches WHERE id = 'dest-batch-1'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(
            dest_batch, 0,
            "origin applies the receive descriptively only"
        );
        let transfer_in: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM stock_movements WHERE kind = 'transfer_in'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(transfer_in, 0);
    }

    #[tokio::test]
    async fn locally_resolved_remote_conflict_is_idempotent_on_reapply() {
        let (_dir, db, owner, _medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let actor = sync_user(&db, &owner).await;
        let local = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "local-event-local-resolution",
            r#"{"total":200}"#,
        );
        let mut transaction = db.pool.begin().await.unwrap();
        super::insert_outbox_event(&mut transaction, &local, SyncStatus::Pending, 2, None)
            .await
            .unwrap();
        transaction.commit().await.unwrap();

        let remote = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "remote-event-local-resolution",
            r#"{"total":201}"#,
        );
        assert_eq!(
            db.apply_remote_event(&remote, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::Conflict
        );
        let conflict = db
            .sync_conflicts(Some(&actor))
            .await
            .unwrap()
            .into_iter()
            .find(|conflict| conflict.event_id == remote.event_id)
            .unwrap();
        db.resolve_sync_conflict(
            &conflict.id,
            SyncConflictResolution::Local,
            None,
            Some(&actor),
        )
        .await
        .unwrap();

        assert_eq!(
            db.apply_remote_event(&remote, Some(&actor)).await.unwrap(),
            RemoteApplyOutcome::AlreadyApplied
        );
        let conflict_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sync_conflicts WHERE event_id = ?")
                .bind(&remote.event_id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        let remote_outbox_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sync_outbox WHERE event_id = ?")
                .bind(&remote.event_id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(conflict_count, 1);
        assert_eq!(remote_outbox_count, 0);
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "permission, tenancy and cursor checks form one access scenario"
    )]
    async fn sync_access_is_permission_gated_and_tenant_scoped() {
        let (_dir, db, owner, medicine) = prepared().await;
        let installation = db.installation().await.unwrap().unwrap();
        let manager = sync_user(&db, &owner).await;
        let cashier = db
            .create_user(
                &UserDraft {
                    username: "sync.cashier".to_owned(),
                    display_name: "Cashier".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Cashier.code().to_owned()],
                },
                Some(&owner),
            )
            .await
            .unwrap();
        db.create_invoice(
            &InvoiceDraft {
                tenders: Vec::new(),
                customer_id: None,
                customer_name: None,
                customer_phone: None,
                patient_address: None,
                doctor_name: None,
                prescriber_registration_number: None,
                prescription_number: None,
                payment_mode: PaymentMode::Cash,
                lines: vec![SaleLineDraft {
                    medicine_id: medicine,
                    units: 1,
                    discount_bp: 0,
                }],
            },
            Some(&owner),
        )
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
             VALUES ('foreign-tenant', 'Foreign pharmacy', 'Owner', 0, 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO branches
                (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
             VALUES ('foreign-branch', 'foreign-tenant', 'Foreign branch', 'MAIN',
                     'Elsewhere', 'Tamil Nadu', 'X', 0, 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO sync_outbox
                (id, event_id, tenant_id, branch_id, entity_type, entity_id,
                 operation, payload_json, status, created_at)
             VALUES ('foreign-sync', 'foreign-event', 'foreign-tenant', 'foreign-branch',
                     'invoice', 'foreign-invoice', 'create', '{}', 'pending', 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();

        let pending = db.pending_sync_events(Some(&manager), 20).await.unwrap();
        assert_eq!(
            pending.len(),
            4,
            "local medicine + batch + stock receipt + invoice events, no foreign"
        );
        assert!(
            pending
                .iter()
                .all(|event| event.tenant_id == installation.tenant_id)
        );
        assert!(matches!(
            db.pending_sync_events(Some(&cashier.id), 20).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            db.sync_cursor(None, None, Some(&cashier.id)).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            db.mark_sync_event_sent(&pending[0].event_id, Some(&cashier.id))
                .await,
            Err(StorageError::Forbidden)
        ));
        let incoming = remote_event(
            &installation.tenant_id,
            &installation.branch_id,
            "unauthorized-event",
            r#"{"total":100}"#,
        );
        assert!(matches!(
            db.apply_remote_event(&incoming, Some(&cashier.id)).await,
            Err(StorageError::Forbidden)
        ));
        let foreign = remote_event(
            "foreign-tenant",
            "foreign-branch",
            "foreign-remote-event",
            r#"{"total":100}"#,
        );
        assert!(matches!(
            db.apply_remote_event(&foreign, Some(&manager)).await,
            Err(StorageError::BranchNotFound)
        ));
    }

    #[tokio::test]
    async fn cursors_advance_monotonically_and_failed_attempts_are_accounted() {
        let (_dir, db, owner, medicine) = prepared().await;
        let actor = sync_user(&db, &owner).await;
        db.create_invoice(
            &InvoiceDraft {
                tenders: Vec::new(),
                customer_id: None,
                customer_name: None,
                customer_phone: None,
                patient_address: None,
                doctor_name: None,
                prescriber_registration_number: None,
                prescription_number: None,
                payment_mode: PaymentMode::Cash,
                lines: vec![SaleLineDraft {
                    medicine_id: medicine,
                    units: 1,
                    discount_bp: 0,
                }],
            },
            Some(&owner),
        )
        .await
        .unwrap();
        assert_eq!(
            db.advance_sync_cursor(None, None, 12, Some(&actor))
                .await
                .unwrap(),
            12
        );
        assert_eq!(
            db.advance_sync_cursor(None, None, 7, Some(&actor))
                .await
                .unwrap(),
            12
        );
        assert_eq!(
            db.sync_cursor(None, None, Some(&actor)).await.unwrap(),
            Some(12)
        );
        let event = db
            .pending_sync_events(Some(&actor), 20)
            .await
            .unwrap()
            .remove(0);
        let event_id = event.event_id.clone();
        db.mark_sync_event_failed(&event.event_id, "offline", Some(&actor))
            .await
            .unwrap();
        let failed = db
            .pending_sync_events(Some(&actor), 20)
            .await
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.event_id == event_id)
            .unwrap();
        assert_eq!(failed.status, SyncStatus::Failed);
        assert_eq!(failed.attempts, 1);
        assert_eq!(failed.last_error.as_deref(), Some("offline"));
    }
}
