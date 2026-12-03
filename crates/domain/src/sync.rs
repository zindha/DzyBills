//! Local-first synchronization value objects and validation.

use thiserror::Error;

/// A synchronization validation failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// A required event field was empty.
    #[error("sync {field} is required")]
    RequiredField { field: &'static str },
    /// An unsupported operation was supplied.
    #[error("sync operation must be create, update, or delete")]
    InvalidOperation,
    /// The payload does not look like a JSON object or array.
    #[error("sync payload must be a JSON object or array")]
    InvalidPayload,
    /// A remote cursor cannot be negative.
    #[error("sync cursor must be zero or greater")]
    InvalidCursor,
}

/// The lifecycle state of an outbox event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    /// Waiting to be sent.
    Pending,
    /// Accepted by the transport.
    Sent,
    /// The last send attempt failed.
    Failed,
    /// Applied locally from a remote source.
    Applied,
}

impl SyncStatus {
    /// Returns the stable database code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sent => "sent",
            Self::Failed => "failed",
            Self::Applied => "applied",
        }
    }

    /// Reads a status from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "pending" => Some(Self::Pending),
            "sent" => Some(Self::Sent),
            "failed" => Some(Self::Failed),
            "applied" => Some(Self::Applied),
            _ => None,
        }
    }
}

/// One durable business event in the local sync outbox.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyncEvent {
    /// Globally unique event identity.
    pub event_id: String,
    /// Tenant identity.
    pub tenant_id: String,
    /// Origin branch identity.
    pub branch_id: String,
    /// Origin terminal identity, when available.
    pub terminal_id: Option<String>,
    /// Business entity kind.
    pub entity_type: String,
    /// Business entity identity.
    pub entity_id: String,
    /// `create`, `update`, or `delete`.
    pub operation: String,
    /// JSON business payload.
    pub payload_json: String,
    /// Current outbox state.
    pub status: SyncStatus,
    /// Number of send attempts.
    pub attempts: i64,
    /// Last transport failure, if any.
    pub last_error: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: i64,
    /// Successful send timestamp.
    pub sent_at: Option<i64>,
    /// Local apply timestamp.
    pub applied_at: Option<i64>,
}

impl SyncEvent {
    /// Validates the invariant fields of an event before persistence.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] when an identity, operation, or JSON payload is invalid.
    pub fn validate(&self) -> Result<(), SyncError> {
        for (value, field) in [
            (&self.event_id, "event_id"),
            (&self.tenant_id, "tenant_id"),
            (&self.branch_id, "branch_id"),
            (&self.entity_type, "entity_type"),
            (&self.entity_id, "entity_id"),
        ] {
            if value.trim().is_empty() {
                return Err(SyncError::RequiredField { field });
            }
        }
        if self
            .terminal_id
            .as_deref()
            .is_some_and(|terminal_id| terminal_id.trim().is_empty())
        {
            return Err(SyncError::RequiredField {
                field: "terminal_id",
            });
        }
        if !matches!(self.operation.as_str(), "create" | "update" | "delete") {
            return Err(SyncError::InvalidOperation);
        }
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(&self.payload_json) else {
            return Err(SyncError::InvalidPayload);
        };
        if !payload.is_object() && !payload.is_array() {
            return Err(SyncError::InvalidPayload);
        }
        Ok(())
    }
}

/// The explicit resolution selected for a synchronization conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncConflictResolution {
    /// No resolution has been selected.
    Pending,
    /// Keep the local finalized record.
    Local,
    /// Explicitly accept the remote record.
    Remote,
    /// Resolve using a separately merged payload.
    Merged,
}

impl SyncConflictResolution {
    /// Returns the stable database code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Local => "local",
            Self::Remote => "remote",
            Self::Merged => "merged",
        }
    }
}

/// A conflict that requires a human decision before a remote change is trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConflict {
    /// Conflict identity.
    pub id: String,
    /// Conflicting event identity.
    pub event_id: String,
    /// Tenant identity.
    pub tenant_id: String,
    /// Branch identity.
    pub branch_id: String,
    /// Origin terminal identity, when available.
    pub terminal_id: Option<String>,
    /// Entity kind.
    pub entity_type: String,
    /// Entity identity.
    pub entity_id: String,
    /// Remote event operation.
    pub operation: String,
    /// Locally recorded payload.
    pub local_payload_json: String,
    /// Payload received from the remote source.
    pub remote_payload_json: String,
    /// Current resolution state.
    pub resolution: SyncConflictResolution,
    /// Conflict creation timestamp.
    pub created_at: i64,
    /// Resolution timestamp, when resolved.
    pub resolved_at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::{SyncError, SyncEvent, SyncStatus};

    fn valid_event() -> SyncEvent {
        SyncEvent {
            event_id: "event-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            branch_id: "branch-1".to_owned(),
            terminal_id: None,
            entity_type: "invoice".to_owned(),
            entity_id: "invoice-1".to_owned(),
            operation: "create".to_owned(),
            payload_json: r#"{"total":100}"#.to_owned(),
            status: SyncStatus::Pending,
            attempts: 0,
            last_error: None,
            created_at: 0,
            sent_at: None,
            applied_at: None,
        }
    }

    #[test]
    fn sync_events_require_ids_operations_and_json_payloads() {
        assert_eq!(valid_event().validate(), Ok(()));
        let mut invalid = valid_event();
        invalid.operation = "upsert".to_owned();
        assert_eq!(invalid.validate(), Err(SyncError::InvalidOperation));
        invalid = valid_event();
        invalid.payload_json = "not json".to_owned();
        assert_eq!(invalid.validate(), Err(SyncError::InvalidPayload));
        invalid = valid_event();
        invalid.event_id.clear();
        assert_eq!(
            invalid.validate(),
            Err(SyncError::RequiredField { field: "event_id" })
        );
    }
}
