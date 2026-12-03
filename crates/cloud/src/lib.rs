//! Authenticated SQLite reference cloud service for `DzyBills`.

mod auth;
mod http;
mod materialize;
mod store;

pub use http::serve;
pub use store::CloudStore;

/// Failures at the cloud service boundary.
#[derive(Debug, thiserror::Error)]
pub enum CloudError {
    /// Request framing or JSON is malformed.
    #[error("malformed request")]
    BadRequest,
    /// Credentials or a bearer token are invalid, revoked, or expired.
    #[error("authentication required")]
    Unauthorized,
    /// An authenticated device requested a different identity scope.
    #[error("device scope does not permit this operation")]
    Forbidden,
    /// No route matches the method and path.
    #[error("route not found")]
    NotFound,
    /// A finalized event or entity differs from the accepted version.
    #[error("finalized entity conflict; cloud review required")]
    Conflict,
    /// The event or business payload violates the reference contract.
    #[error("invalid sync data: {0}")]
    Validation(String),
    /// SQLite failed to execute an operation.
    #[error("cloud database operation failed: {0}")]
    Database(#[from] sqlx::Error),
    /// A cloud migration failed.
    #[error("cloud migration failed: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    /// Stored JSON could not be encoded or decoded.
    #[error("cloud event encoding failed: {0}")]
    Json(#[from] serde_json::Error),
    /// The operating system could not perform an IO operation.
    #[error("cloud IO failed: {0}")]
    Io(#[from] std::io::Error),
}

pub(crate) fn invalid(field: &str) -> CloudError {
    CloudError::Validation(field.to_owned())
}
