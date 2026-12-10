//! Durable local synchronization outbox and conflict handling.

use std::sync::{Arc, Mutex};

use dzybills_domain::{Permission, SyncConflict, SyncConflictResolution, SyncEvent, SyncStatus};
use sqlx::{Row, Sqlite, Transaction};
use uuid::Uuid;

use super::inventory::record_audit;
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
        if let Some(local) = local {
            let local_payload: String = local.try_get("payload_json")?;
            let local_value = serde_json::from_str::<serde_json::Value>(&local_payload)
                .map_err(|_| StorageError::InventoryInconsistent)?;
            let remote_value = serde_json::from_str::<serde_json::Value>(&event.payload_json)
                .map_err(|_| StorageError::InventoryInconsistent)?;
            if local_value != remote_value {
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
        if event.entity_type == "invoice" && event.operation == "create" {
            insert_bootstrap_invoice(&mut transaction, event, now).await?;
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
        BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money, PackConfiguration,
        PaymentMode, Permission, Role, SaleLineDraft, StockReceipt, SyncConflictResolution,
        SyncEvent, SyncStatus, UserDraft,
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
        let events = db.pending_sync_events(Some(&owner), 10).await.unwrap();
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
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_outbox")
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
        let rolled_back: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_outbox")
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
            .remove(0);
        assert_eq!(failed.status, SyncStatus::Failed);
        assert_eq!(failed.attempts, 1);
        assert_eq!(failed.last_error.as_deref(), Some("temporary outage"));

        let transport = LoopbackTransport::default();
        assert_eq!(
            db.sync_pending(&transport, Some(&actor), 20).await.unwrap(),
            1
        );
        assert_eq!(transport.received().unwrap().len(), 1);
        let sent = transport.received().unwrap().remove(0);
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
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].tenant_id, installation.tenant_id);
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
