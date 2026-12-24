//! Local Android companion bridge. See `docs/mobile-bridge.md` for transport limits.

mod auth;
mod bills;
mod held_bills;
mod http;
mod mobile_returns;
mod parser;
mod routes;
mod sales;
mod tls;

use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use dzybills_storage::{Database, StorageError};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::{
    net::TcpListener,
    sync::{Mutex, oneshot},
    task::JoinHandle,
};

pub use auth::{MobileDevice, PairingToken};

/// Default trusted-LAN HTTPS port.
pub const DEFAULT_PORT: u16 = 7345;
/// Largest accepted decoded JPEG page.
pub const MAX_PAGE_BYTES: usize = 750 * 1024;
/// Largest accepted JSON body, including base64, text, blocks and hints.
pub const MAX_BODY_BYTES: usize = 6 * 1024 * 1024;

/// Configuration for a bridge sharing the desktop's existing SQLite database.
#[derive(Debug, Clone)]
pub struct BridgeConfig {
    /// Existing desktop business database path; absent files are rejected.
    pub database_path: PathBuf,
    /// Trusted signed-in desktop actor; checked again for each device request.
    pub actor_user_id: String,
    /// Listen on `0.0.0.0:port`; zero asks the OS for a port in tests.
    pub port: u16,
    /// Address the phone will use, included in the HTTPS certificate.
    pub advertised_ip: Ipv4Addr,
    /// Mobile data root, normally `%LOCALAPPDATA%\DzyBills\mobile`.
    pub data_root: Option<PathBuf>,
}

impl BridgeConfig {
    /// Uses the default LAN port and installation mobile data root.
    #[must_use]
    pub fn new(database_path: impl AsRef<Path>, actor_user_id: impl Into<String>) -> Self {
        Self {
            database_path: database_path.as_ref().to_owned(),
            actor_user_id: actor_user_id.into(),
            port: DEFAULT_PORT,
            advertised_ip: Ipv4Addr::LOCALHOST,
            data_root: None,
        }
    }
}

/// Immutable ownership captured when the bridge starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeScope {
    /// Pharmacy identity.
    pub tenant_id: String,
    /// Branch identity.
    pub branch_id: String,
    /// Desktop terminal identity.
    pub terminal_id: String,
}

/// Bridge startup, storage and protocol failures. Network responses redact internal errors.
#[derive(Debug, Error)]
pub enum BridgeError {
    /// Invalid HTTP framing or JSON syntax/shape.
    #[error("invalid HTTP or JSON request")]
    BadRequest,
    /// Invalid, expired, revoked or wrongly scoped credential/actor.
    #[error("pair again on the active desktop branch")]
    Unauthorized,
    /// A valid request conflicts with current stock or device state.
    #[error("{0}")]
    Conflict(String),
    /// Payload exceeds a documented size/count limit.
    #[error("{0}")]
    TooLarge(&'static str),
    /// Request fields fail business validation.
    #[error("{0}")]
    Validation(String),
    /// Pairing throttle reached its short rolling window.
    #[error("too many pairing attempts; wait one minute")]
    PairingRateLimited,
    /// Existing local storage failed.
    #[error("local database unavailable: {0}")]
    Storage(#[from] StorageError),
    /// A bridge SQL operation failed.
    #[error("bridge database operation failed: {0}")]
    Database(#[from] sqlx::Error),
    /// Local listener/file IO failed.
    #[error("bridge IO failed: {0}")]
    Io(#[from] std::io::Error),
    /// An owned worker failed.
    #[error("bridge worker failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

impl BridgeError {
    pub(crate) fn response(&self) -> (u16, Value) {
        let (status, code) = match self {
            Self::BadRequest => (400, "bad_request"),
            Self::Unauthorized => (401, "unauthorized"),
            Self::PairingRateLimited => (401, "pairing_rate_limited"),
            Self::Conflict(_) => (409, "conflict"),
            Self::TooLarge(_) => (413, "payload_too_large"),
            Self::Validation(_) => (422, "validation_error"),
            _ => (500, "internal_error"),
        };
        let message = if status == 500 {
            "desktop bridge unavailable; check the desktop".to_owned()
        } else {
            self.to_string()
        };
        (status, json!({"error":code,"message":message}))
    }
}

pub(crate) struct State {
    tls_pin: String,
    database: Database,
    scope: BridgeScope,
    actor: String,
    root: PathBuf,
    pairing_attempts: Mutex<auth::PairingAttempts>,
}

/// Owns the listener and desktop-side pairing/revocation controls.
/// Call `shutdown().await` to stop accepting and drain all owned connections.
pub struct BridgeHandle {
    certificate: Vec<u8>,
    address: SocketAddr,
    state: Arc<State>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<Result<(), BridgeError>>>,
}

impl BridgeHandle {
    /// Public DER certificate for clients with a trusted local handle.
    #[must_use]
    pub fn certificate_der(&self) -> &[u8] {
        &self.certificate
    }

    /// Actual listener address; its IP is unspecified, so advertise the desktop LAN IP.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.address
    }

    /// Tenant, branch and terminal captured at startup.
    #[must_use]
    pub fn scope(&self) -> &BridgeScope {
        &self.state.scope
    }

    /// Creates a one-use, five-minute token. Only its hash is persisted.
    ///
    /// # Errors
    /// Returns an authorization, local database, random source or clock error.
    pub async fn create_pairing_token(&self) -> Result<PairingToken, BridgeError> {
        self.state.create_pairing_token().await
    }

    /// Lists scoped devices without exposing token hashes or bearer credentials.
    ///
    /// # Errors
    /// Returns an authorization or local database error.
    pub async fn devices(&self) -> Result<Vec<MobileDevice>, BridgeError> {
        self.state.devices().await
    }

    /// Revokes a scoped device immediately; false means no such unrevoked device.
    ///
    /// # Errors
    /// Returns an authorization or local database error.
    pub async fn revoke_device(&self, id: &str) -> Result<bool, BridgeError> {
        self.state.revoke_device(id).await
    }

    /// Stops the listener, drains accepted requests, and joins its worker.
    ///
    /// # Errors
    /// Returns the listener or worker error if serving failed.
    pub async fn shutdown(mut self) -> Result<(), BridgeError> {
        if let Some(stop) = self.stop.take() {
            stop.send(()).ok();
        }
        if let Some(task) = self.task.take() {
            task.await??;
        }
        Ok(())
    }
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send(()).ok();
        }
    }
}

/// Opens the same existing desktop database and starts an HTTPS listener.
///
/// Uses the current active branch and its first registered terminal. Restart on
/// desktop branch/actor changes. Foreign device scopes are always rejected.
///
/// # Errors
/// Returns an error for missing onboarding/actor permissions, data directory setup,
/// migrations, a missing existing database, or a busy/unavailable port.
pub async fn start_bridge(config: BridgeConfig) -> Result<BridgeHandle, BridgeError> {
    let database = Database::connect_existing(&config.database_path).await?;
    let active = database.active_branch().await?;
    let terminal = active.terminal_id.ok_or(BridgeError::Unauthorized)?;
    let tenant: String = sqlx::query_scalar("SELECT tenant_id FROM branches WHERE id = ?")
        .bind(&active.branch_id)
        .fetch_one(database.pool())
        .await?;
    let scope = BridgeScope {
        tenant_id: tenant,
        branch_id: active.branch_id,
        terminal_id: terminal,
    };
    let root = match config.data_root {
        Some(root) => root,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(|| {
            BridgeError::Validation("LOCALAPPDATA is unavailable; configure data_root".to_owned())
        })?)
        .join("DzyBills")
        .join("mobile"),
    };
    let mobile_root = root;
    let root = mobile_root.join("bills");
    tokio::fs::create_dir_all(&root).await?;
    let root = tokio::fs::canonicalize(root).await?;
    let identity =
        tokio::task::spawn_blocking(move || tls::load(&mobile_root, config.advertised_ip))
            .await??;
    let state = Arc::new(State {
        tls_pin: identity.pin,
        database: database
            .scoped_to_branch(&scope.branch_id, &scope.terminal_id)
            .await?,
        scope,
        actor: config.actor_user_id,
        root,
        pairing_attempts: Mutex::new(auth::PairingAttempts::default()),
    });
    state.authorize_actor(None).await?;
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, config.port)).await?;
    let address = listener.local_addr()?;
    let (stop, stopped) = oneshot::channel();
    let serve_state = Arc::clone(&state);
    let task = tokio::spawn(http::serve(
        listener,
        identity.acceptor,
        serve_state,
        stopped,
    ));
    Ok(BridgeHandle {
        certificate: identity.certificate,
        address,
        state,
        stop: Some(stop),
        task: Some(task),
    })
}

pub(crate) fn now() -> Result<i64, BridgeError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .ok_or_else(|| BridgeError::Validation("desktop clock is invalid".to_owned()))
}

pub(crate) fn invalid(message: &str) -> BridgeError {
    BridgeError::Validation(message.to_owned())
}
