//! Version-one JSON contracts shared by remote sync clients and the cloud.

use serde::{Deserialize, Serialize};

use crate::SyncEvent;

/// The identity a provisioned device may use when publishing events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncScope {
    /// Pharmacy tenant identity.
    pub tenant_id: String,
    /// Origin branch identity.
    pub branch_id: String,
    /// Origin terminal identity.
    pub terminal_id: String,
}

/// Device authentication request. Secrets must not be logged.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceCredentials {
    /// Provisioned device identity.
    pub device_id: String,
    /// High-entropy device secret.
    pub secret: String,
    /// Requested scope, which must exactly match device registration.
    pub scope: SyncScope,
}

/// A short-lived opaque bearer token. Never persisted by the desktop.
#[derive(Clone, Serialize, Deserialize)]
pub struct TokenResponse {
    /// Bearer token to present on authenticated routes.
    pub access_token: String,
    /// Token lifetime in seconds.
    pub expires_in: i64,
}

/// A bounded batch of already-committed business events.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushRequest {
    /// Events in transmission order.
    pub events: Vec<SyncEvent>,
}

/// How a cloud push handled an individual event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushOutcome {
    /// New event and business rows committed together.
    Applied,
    /// The event or identical entity was already materialized.
    AlreadyApplied,
}

/// The acknowledgement for one event identity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushResult {
    /// Accepted event identity.
    pub event_id: String,
    /// Idempotent processing result.
    pub outcome: PushOutcome,
}

/// Acknowledgements returned only after the entire push commits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushResponse {
    /// One result per submitted event.
    pub outcomes: Vec<PushResult>,
}

/// An accepted event and its server-assigned cursor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PulledEvent {
    /// Monotonic cloud sequence; gaps between tenant events are valid.
    pub cursor: i64,
    /// The original business event envelope.
    pub event: SyncEvent,
}

/// A tenant-scoped page of accepted events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullResponse {
    /// Accepted events ordered by cursor.
    pub events: Vec<PulledEvent>,
    /// Last returned cursor, or the requested cursor for an empty page.
    pub next_cursor: i64,
}
