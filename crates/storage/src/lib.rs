//! SQLite persistence for `DzyBills`.

#![recursion_limit = "256"]

mod access;
mod audit;
mod backup;
mod billing;
mod branch;
mod catalog;
mod customers;
mod dashboard;
mod daybook;
mod doctors;
mod eway_portal;
mod gst;
mod gstr2_archive;
mod gstr2_reconcile;
mod held_bills;
mod inventory;
mod irp_portal;
mod itc;
mod ledger;
mod loyalty;
mod mobile;
mod offers;
mod portal_retry;
mod print_settings;
mod promise_orders;
mod purchasing;
#[cfg(test)]
mod purchasing_bill_tests;
mod recovery;
pub mod recovery_crypto;
#[cfg(test)]
mod recovery_tests;
mod remote_settings;
mod remote_transport;
mod remote_worker;
mod reports;
mod returns;
mod secret_store;
mod shortbook;
mod statutory;
mod sync;
mod transfers;
mod ui_settings;

pub use access::UserRecord;
pub use audit::{AuditEntry, AuditFilter, audit_entries_csv};
pub use backup::{BackupInspection, inspect_backup};
pub use billing::{
    CompletedInvoice, InvoiceLineRecord, InvoiceRecord, PrescriptionItemRecord, PrescriptionRecord,
    Quote, QuoteLine, TenderRecord,
};
pub use branch::{ActiveBranch, BranchRecord, TerminalRecord};
pub use catalog::{
    CATALOG_VERSION, CatalogMedicine, CatalogStatus, SeedReport, catalog_status,
    get_catalog_medicine, search_medicine_catalog, seed_medicine_catalog,
    seed_medicine_catalog_with_progress,
};
pub use customers::CustomerOutstanding;
/// Re-exported for the Customers ageing card.
pub use dzybills_domain::CustomerAgeing;
pub use eway_portal::{EwayAction, EwayPortalConfig, EwaySubmission};
pub use gst::{GstHsnRow, GstRateRow, GstReport, gst_report_csv};
pub use gstr2_archive::{ArchivedGstr2, Gstr2ArchiveMeta, Gstr2ArchiveOutcome, Gstr2BlockedTax};
pub use gstr2_reconcile::{
    Gstr2MatchStatus, Gstr2ReconcileRow, Gstr2Reconciliation, Gstr2Summary, gstr2_csv,
};
pub use held_bills::HeldBillRecord;
pub use inventory::{
    BarcodeRegistration, BatchCandidate, DispensedLine, MedicineRecord, MrpHistoryRecord,
    ReceivedStock, ReturnedStock, StockAuditRecord, StockMovementRecord,
};
pub use irp_portal::{IrpPortalConfig, IrpSubmission};
pub use itc::{ItcReversalRecord, ItcReversalTotals};
pub use ledger::{LedgerDay, LedgerSignoff, PharmacistRecord};
pub use mobile::{
    MobileBillDraftLine, MobileBillPage, MobileBillReview, MobileBillUpload, MobileCartAddition,
    retarget_mobile_evidence_paths,
};
pub use portal_retry::{PortalRetryKind, PortalRetryRecord, PortalRetryReport};
pub use promise_orders::{PromiseOrderRecord, SubstituteRecord};
pub use purchasing::{
    PurchaseBillLineRecord, PurchaseBillRecord, PurchaseOrderLineRecord, PurchaseOrderRecord,
    SupplierPaymentRecord, SupplierRecord,
};
pub use recovery::{RecoveryEnrollment, support};
pub use remote_settings::{RemoteSyncConfig, RemoteSyncSettings};
pub use remote_transport::RemoteTransport;
pub use remote_worker::{RemoteSyncAction, RemoteSyncReport};
pub use reports::{reports_csv, trading_report_csv};
pub use returns::{InvoiceDetail, InvoiceDetailLine, SalesReturnRecord};
pub use shortbook::{ShortbookCreatedOrder, ShortbookItem, ShortbookOrderOutcome};
pub use statutory::Gstr9cInput;
pub use sync::{LoopbackTransport, RemoteApplyOutcome, SyncTransport};
pub use transfers::{
    InTransitTransferValuation, StockTransferItem, StockTransferRecord, TransferDirection,
};

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use dzybills_domain::{
    AccessError, BillingError, BranchError, BusinessDate, CustomerError, DayBookError, DoctorError,
    GstReturnError, InventoryError, ItcReversalError, LoyaltyError, OfferError, OnboardingDraft,
    OnboardingValidationError, PrintSettingsError, PurchaseBillError, PurchasingError, ReportError,
    SyncError, TransferError,
};
use rand::rngs::OsRng;
use sqlx::{Row, SqlitePool, migrate::MigrateError, sqlite::SqlitePoolOptions};
use thiserror::Error;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Errors returned while opening or changing the local pharmacy database.
#[derive(Debug, Error)]
pub enum StorageError {
    /// A SQL operation failed.
    #[error("database operation failed: {0}")]
    Database(#[from] sqlx::Error),
    /// A migration could not be applied.
    #[error("database migration failed: {0}")]
    Migration(#[from] MigrateError),
    /// A password could not be hashed.
    #[error("password hashing failed: {0}")]
    PasswordHash(String),
    /// The onboarding form did not satisfy domain rules.
    #[error("onboarding validation failed: {0}")]
    Validation(#[from] OnboardingValidationError),
    /// The local database already contains a pharmacy identity.
    #[error("this database already has an onboarding record")]
    AlreadyConfigured,
    /// The username or password did not match an active account.
    #[error("username or password is incorrect")]
    AuthenticationFailed,
    /// Generic rejection for invalid, inactive, expired, replayed or throttled recovery.
    #[error("account recovery could not be verified")]
    RecoveryRejected,
    /// Enrollment could not securely generate or protect credentials.
    #[error("secure account recovery setup is unavailable")]
    RecoveryUnavailable,
    /// The local clock returned a value that cannot be stored.
    #[error("system clock returned an unsupported timestamp")]
    InvalidTimestamp,
    /// An inventory rule was violated.
    #[error("inventory validation failed: {0}")]
    Inventory(#[from] InventoryError),
    /// The local database has no completed pharmacy setup.
    #[error("the local pharmacy setup has not finished")]
    NotConfigured,
    /// A barcode is already assigned to a medicine.
    #[error("barcode {0} is already assigned to another medicine")]
    DuplicateBarcode(String),
    /// The referenced medicine does not exist in the active branch.
    #[error("medicine not found")]
    MedicineNotFound,
    /// Inventory rows changed unexpectedly during a transaction.
    #[error("inventory data changed while saving")]
    InventoryInconsistent,
    /// A billing rule was violated.
    #[error("billing validation failed: {0}")]
    Billing(#[from] BillingError),
    /// A customer rule was violated.
    #[error("customer validation failed: {0}")]
    Customer(#[from] CustomerError),
    /// The referenced batch does not exist or has no stock.
    #[error("batch not found for this medicine")]
    BatchNotFound,
    /// The branch already signed off this ledger day.
    #[error("this ledger day is already signed off")]
    AlreadySignedOff,
    /// The referenced pharmacist does not exist in the active branch.
    #[error("pharmacist not found")]
    PharmacistNotFound,
    /// The referenced invoice line does not exist on that bill.
    #[error("invoice line not found")]
    InvoiceLineNotFound,
    /// A purchasing rule was violated.
    #[error("purchasing validation failed: {0}")]
    Purchasing(#[from] PurchasingError),
    /// The referenced supplier does not exist in the active branch.
    #[error("supplier not found")]
    SupplierNotFound,
    /// A direct purchase bill failed domain validation.
    #[error("purchase bill validation failed: {0}")]
    PurchaseBill(#[from] PurchaseBillError),
    /// A held bill failed domain validation.
    #[error("held bill validation failed: {0}")]
    HeldBill(#[from] dzybills_domain::HeldBillError),
    /// A promise order failed domain validation.
    #[error("promise order validation failed: {0}")]
    PromiseOrder(#[from] dzybills_domain::PromiseOrderError),
    /// Split tenders do not sum to the amount payable on the bill.
    #[error("payment amounts total {actual} paise but the bill payable is {expected} paise")]
    TenderMismatch {
        /// The post-loyalty payable amount in paise.
        expected: i64,
        /// The sum of tender amounts in paise.
        actual: i64,
    },
    /// This supplier invoice was already posted in the active branch.
    #[error("this supplier invoice has already been posted")]
    DuplicatePurchaseInvoice,
    /// The referenced purchase order does not exist in the active branch.
    #[error("purchase order not found")]
    PurchaseOrderNotFound,
    /// The purchase order is no longer open.
    #[error("purchase order is already closed")]
    PurchaseOrderClosed,
    /// A branch administration rule was violated.
    #[error("branch administration failed: {0}")]
    Administration(#[from] BranchError),
    /// The referenced branch does not exist.
    #[error("branch not found")]
    BranchNotFound,
    /// A user administration rule was violated.
    #[error("user administration failed: {0}")]
    Access(#[from] AccessError),
    /// A user account with that username already exists.
    #[error("username {0} is already taken")]
    DuplicateUsername(String),
    /// A role with that code does not exist in the tenant.
    #[error("role {0} does not exist")]
    RoleNotFound(String),
    /// The referenced user does not exist.
    #[error("user not found")]
    UserNotFound,
    /// The referenced customer does not exist in the active branch.
    #[error("customer not found")]
    CustomerNotFound,
    /// An offer rule was violated.
    #[error("offer validation failed: {0}")]
    Offer(#[from] OfferError),
    /// The referenced offer does not exist in the active branch.
    #[error("offer not found")]
    OfferNotFound,
    /// A loyalty rule was violated.
    #[error("loyalty validation failed: {0}")]
    Loyalty(#[from] LoyaltyError),
    /// A backup snapshot is missing, invalid, or incompatible.
    #[error("backup validation failed: {0}")]
    Backup(String),
    /// A day-book rule was violated.
    #[error("day book validation failed: {0}")]
    DayBook(#[from] DayBookError),
    /// The referenced expense does not exist in the active branch.
    #[error("expense not found")]
    ExpenseNotFound,
    /// A doctor master or payout rule was violated.
    #[error("doctor validation failed: {0}")]
    Doctor(#[from] DoctorError),
    /// The referenced doctor does not exist in the active branch.
    #[error("doctor not found")]
    DoctorNotFound,
    /// A stock transfer request was invalid.
    #[error("transfer validation failed: {0}")]
    Transfer(#[from] TransferError),
    /// The transfer does not exist for the active branch.
    #[error("stock transfer not found")]
    TransferNotFound,
    /// Only an in-transit transfer can be received or cancelled.
    #[error("this stock transfer is no longer in transit")]
    TransferNotInTransit,
    /// A statutory GST export could not be prepared.
    #[error("GST return: {0}")]
    GstReturn(#[from] GstReturnError),
    /// The GSTR-2A/2B statement is for a different return month.
    #[error("GSTR-2A/2B period does not match the selected return month")]
    Gstr2PeriodMismatch,
    /// The GSTR-2A/2B statement belongs to another GSTIN.
    #[error("GSTR-2A/2B recipient GSTIN does not match this branch")]
    Gstr2GstinMismatch,
    /// An ITC reversal draft failed validation.
    #[error("ITC reversal validation failed: {0}")]
    ItcReversal(#[from] ItcReversalError),
    /// The e-way portal adapter is not configured.
    #[error("configure the e-way portal endpoint and token first")]
    EwayPortalNotConfigured,
    /// The referenced completed invoice does not exist in the active branch.
    #[error("invoice not found")]
    InvoiceNotFound,
    /// The e-way portal adapter returned an error.
    #[error("e-way portal: {0}")]
    EwayPortal(String),
    /// The IRP adapter is not configured.
    #[error("configure the IRP endpoint and token first")]
    IrpPortalNotConfigured,
    /// The IRP adapter returned an error.
    #[error("IRP portal: {0}")]
    IrpPortal(String),
    /// The invoice has no complete Part B transport to submit.
    #[error("enter and save vehicle number and distance before submitting the e-way bill")]
    EwayTransportRequired,
    /// A wholesale bill is below the account minimum.
    #[error("wholesale minimum is {minimum} paise but this bill is {actual} paise")]
    MinimumOrderNotMet {
        /// The configured minimum in paise.
        minimum: i64,
        /// The current bill value in paise.
        actual: i64,
    },
    /// A credit sale would exceed the customer's limit.
    #[error(
        "credit limit exceeded: outstanding {outstanding} paise plus this bill exceeds {limit} paise"
    )]
    CreditLimitExceeded {
        /// The existing outstanding balance in paise.
        outstanding: i64,
        /// The configured limit in paise.
        limit: i64,
    },
    /// The doctor registration number is already used in this branch.
    #[error("this doctor registration number is already used in the branch")]
    DuplicateDoctorRegistration,
    /// No roles were supplied.
    #[error("assign at least one role")]
    NoRoles,
    /// The signed-in user lacks the permission for this action.
    #[error("your role does not allow this action")]
    Forbidden,
    /// A report filter is invalid.
    #[error("report validation failed: {0}")]
    Report(#[from] ReportError),
    /// Receipt customization failed validation.
    #[error("print settings validation failed: {0}")]
    PrintSettings(#[from] PrintSettingsError),
    /// Receipt customization could not be serialized.
    #[error("print settings serialization failed: {0}")]
    PrintSettingsSerialization(String),
    /// A synchronization event is invalid.
    #[error("sync validation failed: {0}")]
    Sync(#[from] SyncError),
    /// The requested synchronization record does not exist.
    #[error("sync record not found")]
    SyncRecordNotFound,
    /// A synchronization conflict is already resolved.
    #[error("this synchronization conflict is already resolved")]
    SyncConflictResolved,
    /// The resolution needs a valid JSON object or array.
    #[error("the merged conflict payload must be valid JSON")]
    InvalidMergedPayload,
    /// Remote synchronization settings are missing, stale, or invalid.
    #[error("remote sync configuration: {0}")]
    RemoteConfiguration(String),
    /// The bundled catalogue gzip could not be decoded as UTF-8 TSV.
    #[error("medicine catalogue could not be read: {0}")]
    CatalogRead(#[from] std::io::Error),
    /// A catalogue row or its saved version marker is invalid.
    #[error("invalid medicine catalogue: {0}")]
    InvalidCatalog(String),
    /// A bounded catalogue parsing task could not finish.
    #[error("medicine catalogue parsing task failed: {0}")]
    CatalogTask(#[from] tokio::task::JoinError),
}

/// The identities created by the first-run onboarding flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallationSummary {
    /// The organization identity.
    pub tenant_id: String,
    /// The branch identity.
    pub branch_id: String,
    /// The terminal identity.
    pub terminal_id: String,
    /// The configured pharmacy name.
    pub pharmacy_name: String,
    /// The default branch name.
    pub branch_name: String,
    /// The registered terminal name.
    pub terminal_name: String,
    /// The pharmacy street address.
    pub address: String,
    /// The state where the pharmacy operates.
    pub state: String,
    /// The optional GST registration number.
    pub gstin: Option<String>,
}

/// The result of creating a first pharmacy installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingResult {
    /// The created tenant, branch, and terminal records.
    pub installation: InstallationSummary,
    /// The primary user identity.
    pub primary_user_id: String,
    /// The registered pharmacist identity.
    pub pharmacist_id: String,
}

/// The verified local account returned after successful sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedUser {
    /// The local user identity.
    pub user_id: String,
    /// The user's display name.
    pub display_name: String,
    /// The pharmacy organization identity.
    pub tenant_id: String,
    /// The branch identity.
    pub branch_id: String,
    /// The assigned role codes.
    pub role_codes: Vec<String>,
}

/// The active branch identity shared by inventory and billing operations.
#[derive(Debug, Clone)]
pub(crate) struct BranchContext {
    pub(crate) tenant_id: String,
    pub(crate) branch_id: String,
    pub(crate) terminal_id: Option<String>,
    pub(crate) invoice_prefix: String,
}

/// A local SQLite database and its schema migrator.
#[derive(Clone)]
pub struct Database {
    pool: SqlitePool,
    pinned_context: Option<BranchContext>,
}

impl Database {
    /// Opens or creates a SQLite database and applies pending migrations.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be opened or migrations fail.
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open(path.as_ref(), true).await
    }

    /// Opens an existing business database without creating a second installation.
    ///
    /// # Errors
    /// Returns an error for a missing path, an inaccessible database, or failed migrations.
    pub async fn connect_existing(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open(path.as_ref(), false).await
    }

    async fn open(path: &Path, create: bool) -> Result<Self, StorageError> {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(create)
            .foreign_keys(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        MIGRATOR.run(&pool).await?;

        Ok(Self {
            pool,
            pinned_context: None,
        })
    }

    /// Borrows the existing local pool for trusted integration queries.
    #[must_use]
    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Pins branch operations to a validated branch and terminal on this same pool.
    ///
    /// This is a trusted integration helper, not an authorization gate. Callers
    /// must authorize the actor and tenant before exposing it to a device.
    ///
    /// # Errors
    /// Returns `BranchNotFound` for a missing branch/terminal, or a database error.
    pub async fn scoped_to_branch(
        &self,
        branch_id: &str,
        terminal_id: &str,
    ) -> Result<Self, StorageError> {
        let mut context = self.branch_context_for(branch_id).await?;
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM terminals WHERE id = ? AND branch_id = ?)",
        )
        .bind(terminal_id)
        .bind(branch_id)
        .fetch_one(&self.pool)
        .await?;
        if !valid {
            return Err(StorageError::BranchNotFound);
        }
        context.terminal_id = Some(terminal_id.to_owned());
        Ok(Self {
            pool: self.pool.clone(),
            pinned_context: Some(context),
        })
    }

    /// Loads the active branch identity used by branch-scoped operations.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the branch cannot be read.
    pub(crate) async fn branch_context(&self) -> Result<BranchContext, StorageError> {
        if let Some(context) = &self.pinned_context {
            return Ok(context.clone());
        }
        let stored: Option<String> = sqlx::query_scalar(
            "SELECT value FROM app_settings WHERE setting_key = 'active_branch'",
        )
        .fetch_optional(&self.pool)
        .await?;
        let branch_id = match stored {
            Some(branch_id) => branch_id,
            None => {
                sqlx::query_scalar("SELECT id FROM branches ORDER BY created_at, rowid LIMIT 1")
                    .fetch_optional(&self.pool)
                    .await?
                    .ok_or(StorageError::NotConfigured)?
            }
        };
        self.branch_context_for(&branch_id).await
    }

    /// Returns the local business date.
    ///
    /// # Errors
    ///
    /// Returns a database error when SQLite cannot report the date, or a
    /// validation error for an unusable clock value.
    pub(crate) async fn today(&self) -> Result<BusinessDate, StorageError> {
        let text: String = sqlx::query_scalar("SELECT date('now', 'localtime')")
            .fetch_one(&self.pool)
            .await?;
        Ok(BusinessDate::parse(&text)?)
    }

    /// Reads the first installation, if onboarding has already completed.
    ///
    /// # Errors
    ///
    /// Returns an error when the installation query fails.
    pub async fn installation(&self) -> Result<Option<InstallationSummary>, StorageError> {
        let row = sqlx::query(
            "SELECT t.id AS tenant_id, b.id AS branch_id, tr.id AS terminal_id,
                    t.name AS pharmacy_name, b.name AS branch_name, tr.name AS terminal_name,
                    b.address, b.state, b.gstin
             FROM tenants t
             JOIN branches b ON b.tenant_id = t.id
             JOIN terminals tr ON tr.branch_id = b.id
             ORDER BY t.created_at, t.rowid ASC
             LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        Ok(Some(InstallationSummary {
            tenant_id: row.try_get("tenant_id")?,
            branch_id: row.try_get("branch_id")?,
            terminal_id: row.try_get("terminal_id")?,
            pharmacy_name: row.try_get("pharmacy_name")?,
            branch_name: row.try_get("branch_name")?,
            terminal_name: row.try_get("terminal_name")?,
            address: row.try_get("address")?,
            state: row.try_get("state")?,
            gstin: row.try_get("gstin")?,
        }))
    }

    /// Verifies a local username and password and loads the user's role codes.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::AuthenticationFailed`] for an unknown or inactive user or a
    /// password mismatch, and a database error if account data cannot be read.
    pub async fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> Result<AuthenticatedUser, StorageError> {
        let normalized_username = username.trim().to_lowercase();
        let row = sqlx::query(
            "SELECT id, tenant_id, branch_id, display_name, password_hash
             FROM users
             WHERE username = ? AND is_active = 1
             LIMIT 1",
        )
        .bind(normalized_username)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::AuthenticationFailed)?;

        let password_hash: String = row.try_get("password_hash")?;
        let parsed_hash =
            PasswordHash::new(&password_hash).map_err(|_| StorageError::AuthenticationFailed)?;
        if Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_err()
        {
            return Err(StorageError::AuthenticationFailed);
        }

        let user_id: String = row.try_get("id")?;
        let role_rows = sqlx::query(
            "SELECT roles.code
             FROM roles
             JOIN user_roles ON user_roles.role_id = roles.id
             WHERE user_roles.user_id = ?
             ORDER BY roles.code",
        )
        .bind(&user_id)
        .fetch_all(&self.pool)
        .await?;
        let role_codes = role_rows
            .iter()
            .map(|role_row| role_row.try_get("code"))
            .collect::<Result<Vec<String>, sqlx::Error>>()?;

        Ok(AuthenticatedUser {
            user_id,
            display_name: row.try_get("display_name")?,
            tenant_id: row.try_get("tenant_id")?,
            branch_id: row.try_get("branch_id")?,
            role_codes,
        })
    }

    /// Creates the initial tenant, branch, terminal, user, pharmacist, and audit records atomically.
    ///
    /// # Errors
    ///
    /// Returns an error when validation, password hashing, or any database operation fails.
    #[expect(
        clippy::too_many_lines,
        reason = "onboarding is one atomic transaction with ordered identity inserts"
    )]
    pub async fn onboard(&self, draft: &OnboardingDraft) -> Result<OnboardingResult, StorageError> {
        draft.validate()?;

        if self.installation().await?.is_some() {
            return Err(StorageError::AlreadyConfigured);
        }

        let now = current_timestamp()?;
        let tenant_id = Uuid::new_v4().to_string();
        let branch_id = Uuid::new_v4().to_string();
        let terminal_id = Uuid::new_v4().to_string();
        let primary_user_id = Uuid::new_v4().to_string();
        let owner_role_id = Uuid::new_v4().to_string();
        let auditor_role_id = Uuid::new_v4().to_string();
        let pharmacist_id = Uuid::new_v4().to_string();
        let password_hash = hash_password(&draft.password)?;

        let mut transaction = self.pool.begin().await?;
        let existing_tenant: Option<String> = sqlx::query_scalar("SELECT id FROM tenants LIMIT 1")
            .fetch_optional(&mut *transaction)
            .await?;
        if existing_tenant.is_some() {
            return Err(StorageError::AlreadyConfigured);
        }

        sqlx::query(
            "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&tenant_id)
        .bind(draft.pharmacy_name.trim())
        .bind(draft.proprietor_name.trim())
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO branches
                (id, tenant_id, name, code, address, state, gstin, drug_license_number,
                 invoice_prefix, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&branch_id)
        .bind(&tenant_id)
        .bind("Main pharmacy")
        .bind("MAIN")
        .bind(draft.address.trim())
        .bind(draft.state.trim())
        .bind(draft.gstin.as_deref().map(str::trim))
        .bind(draft.drug_license_number.as_deref().map(str::trim))
        .bind(draft.invoice_prefix.trim())
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO terminals (id, branch_id, name, code, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&terminal_id)
        .bind(&branch_id)
        .bind("POS 01")
        .bind("POS-01")
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO app_settings (setting_key, value)
             VALUES ('active_branch', ?)
             ON CONFLICT(setting_key) DO UPDATE SET value = excluded.value",
        )
        .bind(&branch_id)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO users (id, tenant_id, branch_id, username, display_name,
                                password_hash, is_active, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?)",
        )
        .bind(&primary_user_id)
        .bind(&tenant_id)
        .bind(&branch_id)
        .bind(draft.username.trim().to_lowercase())
        .bind(draft.proprietor_name.trim())
        .bind(password_hash)
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        for role in [
            (owner_role_id.as_str(), "OWNER", "Owner"),
            ("pharmacist-role", "PHARMACIST", "Pharmacist"),
            ("cashier-role", "CASHIER", "Cashier"),
            ("manager-role", "MANAGER", "Manager"),
            (auditor_role_id.as_str(), "AUDITOR", "Auditor"),
        ] {
            sqlx::query(
                "INSERT INTO roles (id, tenant_id, code, name, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(role.0)
            .bind(&tenant_id)
            .bind(role.1)
            .bind(role.2)
            .bind(now)
            .execute(&mut *transaction)
            .await?;
        }

        sqlx::query("INSERT INTO user_roles (user_id, role_id, assigned_at) VALUES (?, ?, ?)")
            .bind(&primary_user_id)
            .bind(&owner_role_id)
            .bind(now)
            .execute(&mut *transaction)
            .await?;

        sqlx::query(
            "INSERT INTO pharmacists
                (id, branch_id, name, registration_number, is_active, created_at, updated_at)
             VALUES (?, ?, ?, ?, 1, ?, ?)",
        )
        .bind(&pharmacist_id)
        .bind(&branch_id)
        .bind(draft.pharmacist_name.trim())
        .bind(draft.pharmacist_registration_number.trim())
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&tenant_id)
        .bind(&branch_id)
        .bind(&terminal_id)
        .bind(&primary_user_id)
        .bind("PHARMACY_ONBOARDED")
        .bind("tenant")
        .bind(&tenant_id)
        .bind(now)
        .bind("{}")
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;

        Ok(OnboardingResult {
            installation: InstallationSummary {
                tenant_id,
                branch_id,
                terminal_id,
                pharmacy_name: draft.pharmacy_name.trim().to_owned(),
                branch_name: "Main pharmacy".to_owned(),
                terminal_name: "POS 01".to_owned(),
                address: draft.address.trim().to_owned(),
                state: draft.state.trim().to_owned(),
                gstin: draft.gstin.as_deref().map(str::trim).map(str::to_owned),
            },
            primary_user_id,
            pharmacist_id,
        })
    }
}

fn current_timestamp() -> Result<i64, StorageError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StorageError::InvalidTimestamp)?
        .as_secs();
    i64::try_from(seconds).map_err(|_| StorageError::InvalidTimestamp)
}

pub(crate) fn hash_password(password: &str) -> Result<String, StorageError> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|error| StorageError::PasswordHash(error.to_string()))?
        .to_string())
}

#[cfg(test)]
mod migration_tests {
    use sqlx::sqlite::SqlitePoolOptions;
    use sqlx::{Row, SqlitePool};

    const SEED: &str = "
        INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
        VALUES ('tenant', 'Dzy Pharmacy', 'Kumar', 0, 0);
        INSERT INTO branches
            (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
        VALUES ('branch', 'tenant', 'Main pharmacy', 'MAIN', 'Chennai', 'Tamil Nadu', 'B1P1', 0, 0);
        INSERT INTO medicines
            (id, tenant_id, branch_id, name, dosage_form, schedule, hsn_code, gst_rate,
             units_per_strip, strips_per_box, reorder_level_units, created_at, updated_at)
        VALUES ('medicine', 'tenant', 'branch', 'Paracetamol 500', 'Tablet', 'general',
                '30049099', 12, 10, 10, 20, 0, 0);
        INSERT INTO batches
            (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
             units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise,
             created_at, updated_at)
        VALUES ('batch', 'branch', 'medicine', 'B-001', '2999-12-31', '2026-11-28',
                5, 4, 12500, 20000, 0, 0);
        INSERT INTO stock_movements
            (id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
             reference, actor_user_id, occurred_at)
        VALUES ('movement-1', 'branch', 'medicine', 'batch', 'sale', -1, 4, 'INV-1', NULL, 0);
    ";

    async fn pool_with_milestone_three_schema() -> (tempfile::TempDir, SqlitePool) {
        let directory = tempfile::tempdir().unwrap();
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(directory.path().join("migration.sqlite"))
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();

        for migration in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_inventory.sql"),
            include_str!("../migrations/0003_billing.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&pool).await.unwrap();
        }
        sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
        (directory, pool)
    }

    #[tokio::test]
    async fn the_ledger_rebuild_keeps_existing_movements() {
        let (_directory, pool) = pool_with_milestone_three_schema().await;

        sqlx::raw_sql(include_str!(
            "../migrations/0004_prescriptions_and_returns.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let row = sqlx::query(
            "SELECT kind, units_delta, reference FROM stock_movements WHERE id = 'movement-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.try_get::<String, _>("kind").unwrap(), "sale");
        assert_eq!(row.try_get::<i64, _>("units_delta").unwrap(), -1);
        assert_eq!(
            row.try_get::<Option<String>, _>("reference")
                .unwrap()
                .as_deref(),
            Some("INV-1")
        );

        let index: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'index' AND name = 'stock_movements_medicine'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(index, 1);
    }

    #[tokio::test]
    async fn the_new_schema_accepts_purchase_returns() {
        let (_directory, pool) = pool_with_milestone_three_schema().await;
        sqlx::raw_sql(include_str!(
            "../migrations/0004_prescriptions_and_returns.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();

        sqlx::raw_sql(
            "INSERT INTO stock_movements
                (id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
                 reference, actor_user_id, occurred_at)
             VALUES ('movement-2', 'branch', 'medicine', 'batch', 'purchase_return',
                     -1, 0, 'Damaged strip', NULL, 1);",
        )
        .execute(&pool)
        .await
        .unwrap();

        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM stock_movements WHERE kind = 'purchase_return'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 1);

        let rejected = sqlx::raw_sql(
            "INSERT INTO stock_movements
                (id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
                 reference, actor_user_id, occurred_at)
             VALUES ('movement-3', 'branch', 'medicine', 'batch', 'unexpected', -1, 0, NULL, NULL, 2);",
        )
        .execute(&pool)
        .await;
        assert!(rejected.is_err());
    }

    #[tokio::test]
    async fn the_sync_migration_seeds_auditor_for_existing_tenants() {
        let directory = tempfile::tempdir().unwrap();
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(directory.path().join("migration.sqlite"))
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();

        for migration in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_inventory.sql"),
            include_str!("../migrations/0003_billing.sql"),
            include_str!("../migrations/0004_prescriptions_and_returns.sql"),
            include_str!("../migrations/0005_returns.sql"),
            include_str!("../migrations/0006_purchasing.sql"),
            include_str!("../migrations/0007_stock_audits_and_payments.sql"),
            include_str!("../migrations/0008_active_branch.sql"),
            include_str!("../migrations/0009_roles.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&pool).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
             VALUES ('existing-tenant', 'Existing pharmacy', 'Owner', 0, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::raw_sql(include_str!("../migrations/0010_sync.sql"))
            .execute(&pool)
            .await
            .unwrap();

        let auditor_name: String = sqlx::query_scalar(
            "SELECT name FROM roles WHERE tenant_id = 'existing-tenant' AND code = 'AUDITOR'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(auditor_name, "Auditor");
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::OnboardingDraft;

    use super::{Database, StorageError};

    pub(super) fn valid_draft() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            proprietor_name: "Kumar".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: Some("TN-12345".to_owned()),
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    #[tokio::test]
    async fn onboarding_creates_the_initial_installation_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();

        let result = database.onboard(&valid_draft()).await.unwrap();
        let installation = database.installation().await.unwrap().unwrap();

        assert_eq!(result.installation, installation);
        assert_eq!(installation.branch_name, "Main pharmacy");
        assert_eq!(installation.terminal_name, "POS 01");
    }

    #[tokio::test]
    async fn onboarding_rejects_a_second_installation() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();

        database.onboard(&valid_draft()).await.unwrap();

        assert!(matches!(
            database.onboard(&valid_draft()).await,
            Err(StorageError::AlreadyConfigured)
        ));
    }

    #[tokio::test]
    async fn owner_can_authenticate_with_the_created_password() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&valid_draft()).await.unwrap();

        let user = database
            .authenticate("owner", "correct-horse")
            .await
            .unwrap();

        assert_eq!(user.display_name, "Kumar");
    }

    #[tokio::test]
    async fn authentication_uses_the_same_error_for_unknown_user_and_wrong_password() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&valid_draft()).await.unwrap();

        let unknown_user = database.authenticate("missing", "guess").await;
        let wrong_password = database.authenticate("owner", "wrong-password").await;

        assert!(matches!(
            unknown_user,
            Err(StorageError::AuthenticationFailed)
        ));
        assert!(matches!(
            wrong_password,
            Err(StorageError::AuthenticationFailed)
        ));
    }

    #[tokio::test]
    async fn onboarding_assigns_owner_role_to_the_primary_user() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&valid_draft()).await.unwrap();

        let user = database
            .authenticate(" OWNER ", "correct-horse")
            .await
            .unwrap();

        assert_eq!(user.role_codes, ["OWNER"]);
    }
}
