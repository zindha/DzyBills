use std::path::Path;

use dzybills_domain::{
    PullResponse, PulledEvent, PushOutcome, PushResponse, PushResult, SyncEvent, SyncScope,
};
use sqlx::{
    Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use uuid::Uuid;

use crate::{CloudError, invalid, materialize};

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The SQLite cloud reference store. Clones share a single connection so writes
/// are serialized, including conflict detection and materialization.
#[derive(Clone)]
pub struct CloudStore {
    pub(crate) pool: SqlitePool,
}

impl CloudStore {
    /// Opens the reference database and applies the cloud schema.
    ///
    /// # Errors
    /// Returns an error if opening SQLite or applying migrations fails.
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, CloudError> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);
        Self::open(options).await
    }

    /// Creates an isolated in-memory reference store.
    ///
    /// # Errors
    /// Returns an error if SQLite initialization fails.
    pub async fn in_memory() -> Result<Self, CloudError> {
        Self::open(
            SqliteConnectOptions::new()
                .in_memory(true)
                .foreign_keys(true),
        )
        .await
    }

    async fn open(options: SqliteConnectOptions) -> Result<Self, CloudError> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Self { pool })
    }

    /// Returns the operator's SQL pool for inspection and device administration.
    /// This is a trusted in-process interface, never exposed over HTTP.
    #[must_use]
    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Accepts a batch atomically, materializing each finalized entity once.
    /// Conflicts roll back the batch and are recorded in a separate transaction.
    /// The caller must obtain `scope` by authenticating a token.
    ///
    /// # Errors
    /// Returns a scope, payload, conflict, or database error.
    pub async fn push(
        &self,
        scope: &SyncScope,
        events: &[SyncEvent],
        now: i64,
    ) -> Result<PushResponse, CloudError> {
        if events.is_empty() || events.len() > 100 {
            return Err(invalid("push requires 1 to 100 events"));
        }
        for event in events {
            if event.tenant_id != scope.tenant_id
                || event.branch_id != scope.branch_id
                || event.terminal_id.as_deref() != Some(scope.terminal_id.as_str())
            {
                return Err(CloudError::Forbidden);
            }
            event
                .validate()
                .map_err(|error| invalid(&error.to_string()))?;
        }
        let mut transaction = self.pool.begin().await?;
        let mut outcomes = Vec::with_capacity(events.len());
        for event in events {
            let row = sqlx::query(
                "SELECT event_id, envelope_json FROM cloud_events WHERE tenant_id = ?
                 AND (event_id = ? OR (entity_type = ? AND entity_id = ?))
                 ORDER BY CASE WHEN event_id = ? THEN 0 ELSE 1 END, cursor LIMIT 1",
            )
            .bind(&scope.tenant_id)
            .bind(&event.event_id)
            .bind(&event.entity_type)
            .bind(&event.entity_id)
            .bind(&event.event_id)
            .fetch_optional(&mut *transaction)
            .await?;
            let outcome = if let Some(row) = row {
                let accepted: String = row.try_get("envelope_json")?;
                let existing: SyncEvent = serde_json::from_str(&accepted)?;
                // Master records legitimately evolve: a later `update`
                // event for the same entity upserts instead of conflicting.
                // Promise orders and cash reconciliations evolve the same
                // way, and an expense delete retires its create. Other
                // financial entities stay finalized-immutable.
                let lifecycle_update = existing.event_id != event.event_id
                    && matches!(
                        (event.entity_type.as_str(), event.operation.as_str()),
                        (
                            "medicine"
                                | "customer"
                                | "supplier"
                                | "doctor"
                                | "batch"
                                | "promise_order"
                                | "cash_reconciliation"
                                | "stock_transfer",
                            "update"
                        ) | ("promise_order" | "cash_reconciliation", "create")
                            | ("expense", "delete")
                    );
                if !same_business_event(&existing, event)? && !lifecycle_update {
                    transaction.rollback().await?;
                    self.record_conflict(event, &accepted, now).await?;
                    return Err(CloudError::Conflict);
                }
                if existing.event_id == event.event_id {
                    outcomes.push(PushResult {
                        event_id: event.event_id.clone(),
                        outcome: PushOutcome::AlreadyApplied,
                    });
                    continue;
                }
                if lifecycle_update {
                    materialize::validate(event)?;
                    materialize::insert(&mut transaction, event).await?;
                    PushOutcome::Applied
                } else {
                    PushOutcome::AlreadyApplied
                }
            } else {
                // An existing finalized identity takes precedence over business
                // revalidation: divergent totals must be retained as a conflict.
                materialize::validate(event)?;
                materialize::insert(&mut transaction, event).await?;
                PushOutcome::Applied
            };
            sqlx::query(
                "INSERT INTO cloud_events (event_id, tenant_id, branch_id, terminal_id, entity_type,
                 entity_id, operation, payload_json, envelope_json, accepted_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            ).bind(&event.event_id).bind(&event.tenant_id).bind(&event.branch_id).bind(&event.terminal_id)
                .bind(&event.entity_type).bind(&event.entity_id).bind(&event.operation)
                .bind(&event.payload_json).bind(serde_json::to_string(event)?).bind(now)
                .execute(&mut *transaction).await?;
            outcomes.push(PushResult {
                event_id: event.event_id.clone(),
                outcome,
            });
        }
        transaction.commit().await?;
        Ok(PushResponse { outcomes })
    }

    async fn record_conflict(
        &self,
        event: &SyncEvent,
        accepted: &str,
        now: i64,
    ) -> Result<(), CloudError> {
        sqlx::query(
            "INSERT INTO cloud_conflicts (id, tenant_id, event_id, entity_type, entity_id,
             accepted_envelope_json, remote_envelope_json, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(tenant_id, event_id) DO NOTHING",
        ).bind(Uuid::new_v4().to_string()).bind(&event.tenant_id).bind(&event.event_id)
            .bind(&event.entity_type).bind(&event.entity_id).bind(accepted)
            .bind(serde_json::to_string(event)?).bind(now).execute(&self.pool).await?;
        Ok(())
    }

    /// Reads accepted events in cursor order for the authenticated tenant.
    /// Other branches and terminals within the same tenant are included.
    ///
    /// # Errors
    /// Returns a validation error for invalid bounds or a database error.
    pub async fn pull(
        &self,
        scope: &SyncScope,
        after: i64,
        limit: i64,
    ) -> Result<PullResponse, CloudError> {
        if after < 0 || !(1..=1000).contains(&limit) {
            return Err(invalid(
                "after must be nonnegative; limit must be 1 to 1000",
            ));
        }
        let rows = sqlx::query("SELECT cursor, envelope_json FROM cloud_events WHERE tenant_id = ? AND cursor > ? ORDER BY cursor LIMIT ?")
            .bind(&scope.tenant_id).bind(after).bind(limit).fetch_all(&self.pool).await?;
        let events = rows
            .iter()
            .map(|row| {
                Ok(PulledEvent {
                    cursor: row.try_get("cursor")?,
                    event: serde_json::from_str(&row.try_get::<String, _>("envelope_json")?)?,
                })
            })
            .collect::<Result<Vec<_>, CloudError>>()?;
        let next_cursor = events.last().map_or(after, |item| item.cursor);
        Ok(PullResponse {
            events,
            next_cursor,
        })
    }
}

fn same_business_event(left: &SyncEvent, right: &SyncEvent) -> Result<bool, CloudError> {
    Ok(left.tenant_id == right.tenant_id
        && left.branch_id == right.branch_id
        && left.terminal_id == right.terminal_id
        && left.entity_type == right.entity_type
        && left.entity_id == right.entity_id
        && left.operation == right.operation
        && left.created_at == right.created_at
        && serde_json::from_str::<serde_json::Value>(&left.payload_json)?
            == serde_json::from_str::<serde_json::Value>(&right.payload_json)?)
}
