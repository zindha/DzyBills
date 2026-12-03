//! Local user accounts and role assignments.

use dzybills_domain::{
    AccessError, Permission, Role, UserDraft, permits_any, validate_password_change,
};
use sqlx::Row;
use uuid::Uuid;

use super::inventory::record_audit;
use super::{Database, StorageError, current_timestamp, hash_password};

/// A user account in the tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRecord {
    /// The user identity.
    pub id: String,
    /// The login username.
    pub username: String,
    /// The display name.
    pub display_name: String,
    /// Whether the account can sign in.
    pub is_active: bool,
    /// The assigned role codes.
    pub role_codes: Vec<String>,
}

impl UserRecord {
    /// Reports whether the user grants a capability.
    #[must_use]
    pub fn permits(&self, permission: Permission) -> bool {
        permits_any(&self.role_codes, permission)
    }
}

impl Database {
    /// Allows catalogue selection by purchasing or inventory-capable actors.
    pub(crate) async fn require_purchase_or_inventory(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        let Some(actor_user_id) = actor_user_id else {
            return Ok(());
        };
        let roles = self.user_roles(actor_user_id).await?;
        if permits_any(&roles, Permission::Purchase)
            || permits_any(&roles, Permission::ManageInventory)
        {
            Ok(())
        } else {
            Err(StorageError::Forbidden)
        }
    }

    /// Allows medicine search by billing or inventory-capable actors.
    pub(crate) async fn require_bill_or_inventory(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        let Some(actor_user_id) = actor_user_id else {
            return Ok(());
        };
        let roles = self.user_roles(actor_user_id).await?;
        if permits_any(&roles, Permission::Bill) || permits_any(&roles, Permission::ManageInventory)
        {
            Ok(())
        } else {
            Err(StorageError::Forbidden)
        }
    }

    /// Checks that the acting user may perform a permission-gated action.
    ///
    /// A missing actor means a trusted system context such as onboarding.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] when the actor's roles do not grant
    /// the permission, or a database error when roles cannot be read.
    pub(crate) async fn require_permission(
        &self,
        actor_user_id: Option<&str>,
        permission: Permission,
    ) -> Result<(), StorageError> {
        let Some(actor_user_id) = actor_user_id else {
            return Ok(());
        };
        let roles = self.user_roles(actor_user_id).await?;
        if permits_any(&roles, permission) {
            Ok(())
        } else {
            Err(StorageError::Forbidden)
        }
    }

    /// Allows read-only inspection by auditors and sync operation by sync-capable roles.
    pub(crate) async fn require_audit_or_sync(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        let Some(actor_user_id) = actor_user_id else {
            return Ok(());
        };
        let roles = self.user_roles(actor_user_id).await?;
        if permits_any(&roles, Permission::Audit) || permits_any(&roles, Permission::Sync) {
            Ok(())
        } else {
            Err(StorageError::Forbidden)
        }
    }

    /// Creates a local user with one or more roles.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::DuplicateUsername`] when the
    /// username is taken, [`StorageError::RoleNotFound`] for an unknown role, or
    /// a database error.
    pub async fn create_user(
        &self,
        draft: &UserDraft,
        actor_user_id: Option<&str>,
    ) -> Result<UserRecord, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let username = draft.username.trim().to_lowercase();

        let existing: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM users WHERE tenant_id = ? AND username = ?")
                .bind(&context.tenant_id)
                .bind(&username)
                .fetch_optional(&self.pool)
                .await?;
        if existing.is_some() {
            return Err(StorageError::DuplicateUsername(username));
        }

        let mut transaction = self.pool.begin().await?;
        let user_id = Uuid::new_v4().to_string();
        let password_hash = hash_password(&draft.password)?;

        sqlx::query(
            "INSERT INTO users
                (id, tenant_id, branch_id, username, display_name, password_hash,
                 is_active, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?)",
        )
        .bind(&user_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&username)
        .bind(draft.display_name.trim())
        .bind(password_hash)
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        for code in &draft.role_codes {
            let normalized = code.trim();
            let role_id: Option<String> =
                sqlx::query_scalar("SELECT id FROM roles WHERE tenant_id = ? AND code = ?")
                    .bind(&context.tenant_id)
                    .bind(normalized)
                    .fetch_optional(&mut *transaction)
                    .await?;
            let Some(role_id) = role_id else {
                return Err(StorageError::RoleNotFound(normalized.to_owned()));
            };
            sqlx::query("INSERT INTO user_roles (user_id, role_id, assigned_at) VALUES (?, ?, ?)")
                .bind(&user_id)
                .bind(&role_id)
                .bind(now)
                .execute(&mut *transaction)
                .await?;
        }

        record_audit(
            &mut *transaction,
            &context,
            "USER_CREATED",
            "user",
            &user_id,
            &format!(r#"{{"username":"{username}"}}"#),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(UserRecord {
            id: user_id,
            username,
            display_name: draft.display_name.trim().to_owned(),
            is_active: true,
            role_codes: draft
                .role_codes
                .iter()
                .map(|code| code.trim().to_owned())
                .collect(),
        })
    }

    /// Lists users in the tenant with their assigned roles.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when users cannot be read.
    pub async fn users(&self) -> Result<Vec<UserRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, username, display_name, is_active FROM users
             WHERE tenant_id = ? ORDER BY display_name, username",
        )
        .bind(&context.tenant_id)
        .fetch_all(&self.pool)
        .await?;

        let mut users = Vec::with_capacity(rows.len());
        for row in rows {
            let user_id: String = row.try_get("id")?;
            let role_rows = sqlx::query(
                "SELECT roles.code FROM roles
                 JOIN user_roles ON user_roles.role_id = roles.id
                 WHERE user_roles.user_id = ? ORDER BY roles.code",
            )
            .bind(&user_id)
            .fetch_all(&self.pool)
            .await?;
            let role_codes = role_rows
                .iter()
                .map(|role_row| role_row.try_get("code"))
                .collect::<Result<Vec<String>, sqlx::Error>>()?;
            users.push(UserRecord {
                id: user_id,
                username: row.try_get("username")?,
                display_name: row.try_get("display_name")?,
                is_active: row.try_get::<i64, _>("is_active")? == 1,
                role_codes,
            });
        }

        Ok(users)
    }

    /// Replaces a user's role assignments.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NoRoles`] when no roles are supplied,
    /// [`StorageError::RoleNotFound`] for an unknown role, or a database error.
    pub async fn set_user_roles(
        &self,
        user_id: &str,
        role_codes: &[String],
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        if role_codes.is_empty() {
            return Err(AccessError::NoRoles.into());
        }
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM users WHERE id = ? AND tenant_id = ?")
                .bind(user_id)
                .bind(&context.tenant_id)
                .fetch_optional(&mut *transaction)
                .await?;
        if exists.is_none() {
            return Err(StorageError::UserNotFound);
        }

        let mut role_ids = Vec::with_capacity(role_codes.len());
        for code in role_codes {
            let normalized = code.trim();
            let role_id: Option<String> =
                sqlx::query_scalar("SELECT id FROM roles WHERE tenant_id = ? AND code = ?")
                    .bind(&context.tenant_id)
                    .bind(normalized)
                    .fetch_optional(&mut *transaction)
                    .await?;
            let Some(role_id) = role_id else {
                return Err(StorageError::RoleNotFound(normalized.to_owned()));
            };
            role_ids.push(role_id);
        }

        sqlx::query("DELETE FROM user_roles WHERE user_id = ?")
            .bind(user_id)
            .execute(&mut *transaction)
            .await?;
        for role_id in role_ids {
            sqlx::query("INSERT INTO user_roles (user_id, role_id, assigned_at) VALUES (?, ?, ?)")
                .bind(user_id)
                .bind(&role_id)
                .bind(now)
                .execute(&mut *transaction)
                .await?;
        }

        record_audit(
            &mut *transaction,
            &context,
            "USER_ROLES_CHANGED",
            "user",
            user_id,
            &format!(r#"{{"roles":{}}}"#, role_codes.len()),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Activates or deactivates a local user.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::UserNotFound`] for an unknown user, or a database
    /// error when the status cannot be changed.
    pub async fn set_user_active(
        &self,
        user_id: &str,
        is_active: bool,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE users SET is_active = ?, updated_at = ?
             WHERE id = ? AND tenant_id = ?",
        )
        .bind(i64::from(is_active))
        .bind(now)
        .bind(user_id)
        .bind(&context.tenant_id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() == 0 {
            return Err(StorageError::UserNotFound);
        }

        record_audit(
            &mut *transaction,
            &context,
            if is_active {
                "USER_ACTIVATED"
            } else {
                "USER_DEACTIVATED"
            },
            "user",
            user_id,
            &format!(r#"{{"is_active":{is_active}}}"#),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Changes a user's password.
    ///
    /// # Errors
    ///
    /// Returns a validation error for a short password,
    /// [`StorageError::UserNotFound`] for an unknown user, or a database error.
    pub async fn change_user_password(
        &self,
        user_id: &str,
        password: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        validate_password_change(password)?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let password_hash = hash_password(password)?;
        let mut transaction = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE users SET password_hash = ?, updated_at = ?
             WHERE id = ? AND tenant_id = ?",
        )
        .bind(password_hash)
        .bind(now)
        .bind(user_id)
        .bind(&context.tenant_id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() == 0 {
            return Err(StorageError::UserNotFound);
        }

        record_audit(
            &mut *transaction,
            &context,
            "USER_PASSWORD_RESET",
            "user",
            user_id,
            "{}",
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Loads the active user's role codes for permission checks.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::UserNotFound`] for an unknown or inactive user,
    /// or a database error.
    pub async fn user_roles(&self, user_id: &str) -> Result<Vec<String>, StorageError> {
        let roles = sqlx::query(
            "SELECT roles.code FROM roles
             JOIN user_roles ON user_roles.role_id = roles.id
             JOIN users ON users.id = user_roles.user_id
             WHERE user_roles.user_id = ? AND users.is_active = 1
             ORDER BY roles.code",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(roles
            .iter()
            .map(|row| row.try_get("code"))
            .collect::<Result<Vec<String>, sqlx::Error>>()?)
    }

    /// Returns the roles configured in the tenant.
    ///
    /// # Errors
    ///
    /// Returns a database error when roles cannot be read.
    pub async fn roles(&self) -> Result<Vec<Role>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query("SELECT code FROM roles WHERE tenant_id = ? ORDER BY code")
            .bind(&context.tenant_id)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .filter_map(|row| row.try_get::<String, _>("code").ok())
            .filter_map(|code| Role::from_code(&code))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{Permission, Role, UserDraft};

    use super::Database;
    use crate::{OnboardingDraft, StorageError};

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

    fn user_draft() -> UserDraft {
        UserDraft {
            username: "cashier.one".to_owned(),
            display_name: "Meena".to_owned(),
            password: "correct-horse".to_owned(),
            role_codes: vec![Role::Cashier.code().to_owned()],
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
    async fn onboarding_seeds_all_roles() {
        let (_directory, database) = configured_database().await;

        let roles = database.roles().await.unwrap();
        let codes: Vec<String> = roles.iter().map(|role| role.code().to_owned()).collect();

        assert_eq!(
            codes,
            ["AUDITOR", "CASHIER", "MANAGER", "OWNER", "PHARMACIST"]
        );
        let users = database.users().await.unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].role_codes, ["OWNER"]);
        assert!(users[0].permits(Permission::Administer));
    }

    #[tokio::test]
    async fn a_user_can_be_created_and_can_authenticate() {
        let (_directory, database) = configured_database().await;

        let user = database.create_user(&user_draft(), None).await.unwrap();

        assert_eq!(user.username, "cashier.one");
        assert_eq!(user.role_codes, ["CASHIER"]);
        assert!(user.permits(Permission::Bill));
        assert!(!user.permits(Permission::Administer));
        let authenticated = database
            .authenticate(" CASHIER.ONE ", "correct-horse")
            .await
            .unwrap();
        assert_eq!(authenticated.user_id, user.id);
        assert_eq!(authenticated.role_codes, ["CASHIER"]);
    }

    #[tokio::test]
    async fn duplicate_usernames_are_rejected() {
        let (_directory, database) = configured_database().await;
        database.create_user(&user_draft(), None).await.unwrap();

        let result = database.create_user(&user_draft(), None).await;

        assert!(matches!(result, Err(StorageError::DuplicateUsername(_))));
    }

    #[tokio::test]
    async fn roles_can_be_replaced_and_permissions_follow() {
        let (_directory, database) = configured_database().await;
        let user = database.create_user(&user_draft(), None).await.unwrap();

        database
            .set_user_roles(&user.id, &[Role::Pharmacist.code().to_owned()], None)
            .await
            .unwrap();

        let users = database.users().await.unwrap();
        let updated = users
            .iter()
            .find(|candidate| candidate.id == user.id)
            .unwrap();
        assert_eq!(updated.role_codes, ["PHARMACIST"]);
        assert!(updated.permits(Permission::SignLedger));
        assert!(!updated.permits(Permission::Administer));
    }

    #[tokio::test]
    async fn users_can_be_deactivated_and_have_passwords_changed() {
        let (_directory, database) = configured_database().await;
        let user = database.create_user(&user_draft(), None).await.unwrap();

        database
            .change_user_password(&user.id, "new-password", None)
            .await
            .unwrap();
        assert!(
            database
                .authenticate("cashier.one", "correct-horse")
                .await
                .is_err()
        );
        assert!(
            database
                .authenticate("cashier.one", "new-password")
                .await
                .is_ok()
        );

        database
            .set_user_active(&user.id, false, None)
            .await
            .unwrap();
        assert!(matches!(
            database.authenticate("cashier.one", "new-password").await,
            Err(StorageError::AuthenticationFailed)
        ));
        let users = database.users().await.unwrap();
        assert!(
            !users
                .iter()
                .find(|candidate| candidate.id == user.id)
                .unwrap()
                .is_active
        );
    }
}
