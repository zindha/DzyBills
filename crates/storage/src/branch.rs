//! Branch and terminal administration.

use dzybills_domain::{BranchDraft, Permission, TerminalDraft};
use sqlx::Row;
use uuid::Uuid;

use super::inventory::record_audit;
use super::{BranchContext, Database, StorageError, current_timestamp};

/// A branch in the tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchRecord {
    /// The branch identity.
    pub id: String,
    /// The branch name shown on invoices.
    pub name: String,
    /// The branch code.
    pub code: String,
    /// The branch street address.
    pub address: String,
    /// The state where the branch operates.
    pub state: String,
    /// The optional branch GSTIN.
    pub gstin: Option<String>,
    /// The optional retail drug licence number.
    pub drug_license_number: Option<String>,
    /// The invoice-series prefix.
    pub invoice_prefix: String,
}

/// A terminal registered to a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalRecord {
    /// The terminal identity.
    pub id: String,
    /// The branch identity.
    pub branch_id: String,
    /// The terminal name.
    pub name: String,
    /// The terminal code.
    pub code: String,
}

/// The persisted active branch identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveBranch {
    /// The active branch identity.
    pub branch_id: String,
    /// The active branch name.
    pub branch_name: String,
    /// The active terminal identity.
    pub terminal_id: Option<String>,
    /// The active terminal name.
    pub terminal_name: Option<String>,
}

impl Database {
    /// Creates a branch with a first terminal in the tenant.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::BranchNotFound`] when the
    /// tenant is not configured, or a database error.
    pub async fn create_branch(
        &self,
        draft: &BranchDraft,
        terminal: &TerminalDraft,
        actor_user_id: Option<&str>,
    ) -> Result<BranchRecord, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        terminal.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let branch_id = Uuid::new_v4().to_string();
        let terminal_id = Uuid::new_v4().to_string();
        let existing_branches: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM branches WHERE tenant_id = ?")
                .bind(&context.tenant_id)
                .fetch_one(&self.pool)
                .await?;
        let branch_code = format!("BR{:02}", existing_branches + 1);
        let mut transaction = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO branches
                (id, tenant_id, name, code, address, state, gstin, drug_license_number,
                 invoice_prefix, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&branch_id)
        .bind(&context.tenant_id)
        .bind(draft.name.trim())
        .bind(&branch_code)
        .bind(draft.address.trim())
        .bind(draft.state.trim())
        .bind(optional_trimmed(draft.gstin.as_deref()))
        .bind(optional_trimmed(draft.drug_license_number.as_deref()))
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
        .bind(terminal.name.trim())
        .bind(terminal.code.trim())
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        record_audit(
            &mut *transaction,
            &context,
            "BRANCH_CREATED",
            "branch",
            &branch_id,
            &format!(r#"{{"branch_name":"{}"}}"#, draft.name.trim()),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(BranchRecord {
            id: branch_id,
            name: draft.name.trim().to_owned(),
            code: branch_code,
            address: draft.address.trim().to_owned(),
            state: draft.state.trim().to_owned(),
            gstin: optional_trimmed(draft.gstin.as_deref()),
            drug_license_number: optional_trimmed(draft.drug_license_number.as_deref()),
            invoice_prefix: draft.invoice_prefix.trim().to_owned(),
        })
    }

    /// Registers an additional terminal to a branch.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::BranchNotFound`] for an
    /// unknown branch, or a database error.
    pub async fn create_terminal(
        &self,
        branch_id: &str,
        draft: &TerminalDraft,
        actor_user_id: Option<&str>,
    ) -> Result<TerminalRecord, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;

        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM branches WHERE id = ?")
            .bind(branch_id)
            .fetch_optional(&self.pool)
            .await?;
        if exists.is_none() {
            return Err(StorageError::BranchNotFound);
        }

        let terminal_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO terminals (id, branch_id, name, code, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&terminal_id)
        .bind(branch_id)
        .bind(draft.name.trim())
        .bind(draft.code.trim())
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;

        record_audit(
            &self.pool,
            &context,
            "TERMINAL_CREATED",
            "terminal",
            &terminal_id,
            &format!(
                r#"{{"branch_id":"{branch_id}","code":"{}"}}"#,
                draft.code.trim()
            ),
            actor_user_id,
            now,
        )
        .await?;

        Ok(TerminalRecord {
            id: terminal_id,
            branch_id: branch_id.to_owned(),
            name: draft.name.trim().to_owned(),
            code: draft.code.trim().to_owned(),
        })
    }

    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::NotConfigured`] before
    /// onboarding, or a database error.
    pub async fn branches(&self) -> Result<Vec<BranchRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, name, code, address, state, gstin, drug_license_number, invoice_prefix
             FROM branches WHERE tenant_id = ? ORDER BY created_at, rowid",
        )
        .bind(&context.tenant_id)
        .fetch_all(&self.pool)
        .await?;
        if rows.is_empty() {
            return Err(StorageError::NotConfigured);
        }

        rows.iter()
            .map(|row| {
                Ok(BranchRecord {
                    id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    code: row.try_get("code")?,
                    address: row.try_get("address")?,
                    state: row.try_get("state")?,
                    gstin: row.try_get("gstin")?,
                    drug_license_number: row.try_get("drug_license_number")?,
                    invoice_prefix: row.try_get("invoice_prefix")?,
                })
            })
            .collect()
    }

    /// Lists terminals registered to a branch.
    ///
    /// # Errors
    ///
    /// Returns a database error when the terminals cannot be read.
    pub async fn terminals(&self, branch_id: &str) -> Result<Vec<TerminalRecord>, StorageError> {
        let rows = sqlx::query(
            "SELECT id, branch_id, name, code FROM terminals
             WHERE branch_id = ? ORDER BY created_at, rowid",
        )
        .bind(branch_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                Ok(TerminalRecord {
                    id: row.try_get("id")?,
                    branch_id: row.try_get("branch_id")?,
                    name: row.try_get("name")?,
                    code: row.try_get("code")?,
                })
            })
            .collect()
    }

    /// Returns the currently active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding,
    /// [`StorageError::BranchNotFound`] for a stale setting, or a database error.
    pub async fn active_branch(&self) -> Result<ActiveBranch, StorageError> {
        let stored: Option<String> = sqlx::query_scalar(
            "SELECT value FROM app_settings WHERE setting_key = 'active_branch'",
        )
        .fetch_optional(&self.pool)
        .await?;

        let row = match stored {
            Some(branch_id) => {
                sqlx::query(
                    "SELECT b.id AS branch_id, b.name AS branch_name,
                            (SELECT t.id FROM terminals t WHERE t.branch_id = b.id
                                ORDER BY t.created_at, t.rowid LIMIT 1) AS terminal_id,
                            (SELECT t.name FROM terminals t WHERE t.branch_id = b.id
                                ORDER BY t.created_at, t.rowid LIMIT 1) AS terminal_name
                     FROM branches b WHERE b.id = ? LIMIT 1",
                )
                .bind(branch_id)
                .fetch_optional(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT b.id AS branch_id, b.name AS branch_name,
                            (SELECT t.id FROM terminals t WHERE t.branch_id = b.id
                                ORDER BY t.created_at, t.rowid LIMIT 1) AS terminal_id,
                            (SELECT t.name FROM terminals t WHERE t.branch_id = b.id
                                ORDER BY t.created_at, t.rowid LIMIT 1) AS terminal_name
                     FROM branches b ORDER BY b.created_at, b.rowid LIMIT 1",
                )
                .fetch_optional(&self.pool)
                .await?
            }
        };
        let Some(row) = row else {
            return Err(StorageError::BranchNotFound);
        };

        Ok(ActiveBranch {
            branch_id: row.try_get("branch_id")?,
            branch_name: row.try_get("branch_name")?,
            terminal_id: row.try_get("terminal_id")?,
            terminal_name: row.try_get("terminal_name")?,
        })
    }

    /// Switches the active branch and terminal.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::BranchNotFound`] for an unknown branch or
    /// terminal, or a database error.
    pub async fn switch_branch(
        &self,
        branch_id: &str,
        terminal_id: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<ActiveBranch, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        let active_context = self.branch_context().await?;
        let context = self.branch_context_for(branch_id).await?;
        if context.tenant_id != active_context.tenant_id {
            return Err(StorageError::BranchNotFound);
        }
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let resolved_terminal = match terminal_id {
            Some(terminal_id) => {
                let row = sqlx::query(
                    "SELECT id, name FROM terminals WHERE id = ? AND branch_id = ? LIMIT 1",
                )
                .bind(terminal_id)
                .bind(branch_id)
                .fetch_optional(&mut *transaction)
                .await?;
                let Some(row) = row else {
                    return Err(StorageError::BranchNotFound);
                };
                Some((
                    row.try_get::<String, _>("id")?,
                    row.try_get::<String, _>("name")?,
                ))
            }
            None => None,
        };

        sqlx::query(
            "INSERT INTO app_settings (setting_key, value) VALUES ('active_branch', ?)
             ON CONFLICT(setting_key) DO UPDATE SET value = excluded.value",
        )
        .bind(branch_id)
        .execute(&mut *transaction)
        .await?;

        record_audit(
            &mut *transaction,
            &context,
            "BRANCH_SWITCHED",
            "branch",
            branch_id,
            &format!(
                r#"{{"terminal_id":"{}"}}"#,
                resolved_terminal
                    .as_ref()
                    .map_or("", |terminal| terminal.0.as_str())
            ),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;

        let branch_name: String = sqlx::query_scalar("SELECT name FROM branches WHERE id = ?")
            .bind(branch_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(ActiveBranch {
            branch_id: branch_id.to_owned(),
            branch_name,
            terminal_id: resolved_terminal
                .as_ref()
                .map(|terminal| terminal.0.clone()),
            terminal_name: resolved_terminal.map(|terminal| terminal.1),
        })
    }

    pub(crate) async fn branch_context_for(
        &self,
        branch_id: &str,
    ) -> Result<BranchContext, StorageError> {
        let row = sqlx::query(
            "SELECT b.tenant_id, b.id AS branch_id, b.invoice_prefix,
                    (SELECT id FROM terminals WHERE branch_id = b.id
                        ORDER BY created_at, rowid LIMIT 1) AS terminal_id
             FROM branches b WHERE b.id = ?
             LIMIT 1",
        )
        .bind(branch_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(StorageError::BranchNotFound);
        };

        Ok(BranchContext {
            tenant_id: row.try_get("tenant_id")?,
            branch_id: row.try_get("branch_id")?,
            terminal_id: row.try_get("terminal_id")?,
            invoice_prefix: row.try_get("invoice_prefix")?,
        })
    }
}

fn optional_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{BranchDraft, TerminalDraft};

    use super::Database;
    use crate::OnboardingDraft;

    fn onboarding_draft() -> OnboardingDraft {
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

    fn branch_draft() -> BranchDraft {
        BranchDraft {
            name: "Koyambedu".to_owned(),
            address: "Koyambedu Market, Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: Some("TN-20002".to_owned()),
            invoice_prefix: "B2".to_owned(),
        }
    }

    fn terminal_draft() -> TerminalDraft {
        TerminalDraft {
            name: "POS 02".to_owned(),
            code: "POS-02".to_owned(),
        }
    }

    async fn configured_database() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        (directory, database)
    }

    #[tokio::test]
    async fn a_branch_can_be_created_with_a_terminal() {
        let (_directory, database) = configured_database().await;

        let branch = database
            .create_branch(&branch_draft(), &terminal_draft(), None)
            .await
            .unwrap();

        assert_eq!(branch.name, "Koyambedu");
        assert_eq!(branch.code, "BR02");
        assert_eq!(branch.invoice_prefix, "B2");
        let branches = database.branches().await.unwrap();
        assert_eq!(branches.len(), 2);
        let terminals = database.terminals(&branch.id).await.unwrap();
        assert_eq!(terminals.len(), 1);
        assert_eq!(terminals[0].code, "POS-02");
        let audit_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs WHERE event_type = 'BRANCH_CREATED' AND entity_id = ?",
        )
        .bind(&branch.id)
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(audit_count, 1);
    }

    #[tokio::test]
    async fn the_active_branch_can_be_switched() {
        let (_directory, database) = configured_database().await;
        let branch = database
            .create_branch(&branch_draft(), &terminal_draft(), None)
            .await
            .unwrap();
        let original = database.active_branch().await.unwrap();

        let switched = database
            .switch_branch(&branch.id, None, None)
            .await
            .unwrap();

        assert_eq!(switched.branch_id, branch.id);
        assert_eq!(switched.branch_name, "Koyambedu");
        assert_eq!(database.active_branch().await.unwrap().branch_id, branch.id);
        assert_ne!(original.branch_id, branch.id);

        let context = database.branch_context().await.unwrap();
        assert_eq!(context.branch_id, branch.id);
        assert_eq!(context.invoice_prefix, "B2");
    }

    #[tokio::test]
    async fn an_additional_terminal_can_be_registered() {
        let (_directory, database) = configured_database().await;
        let branch = database
            .create_branch(&branch_draft(), &terminal_draft(), None)
            .await
            .unwrap();

        let terminal = database
            .create_terminal(
                &branch.id,
                &TerminalDraft {
                    name: "POS 03".to_owned(),
                    code: "POS-03".to_owned(),
                },
                None,
            )
            .await
            .unwrap();

        assert_eq!(terminal.branch_id, branch.id);
        assert_eq!(database.terminals(&branch.id).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn switching_to_an_unknown_branch_fails() {
        let (_directory, database) = configured_database().await;

        let result = database.switch_branch("missing-branch", None, None).await;

        assert!(matches!(result, Err(crate::StorageError::BranchNotFound)));
    }
}
