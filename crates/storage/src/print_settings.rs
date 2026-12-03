//! Persisted receipt customization stored in the local app settings table.

use dzybills_domain::{Permission, PrintSettings};

use super::{Database, StorageError};

const PRINT_SETTINGS_KEY: &str = "print_settings";

impl Database {
    /// Loads receipt settings, falling back to defaults for absent or invalid JSON.
    ///
    /// An explicit actor must have [`Permission::ViewReports`]. `None` is the
    /// trusted system context used by local setup and rendering services.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an unauthorized actor or a database
    /// error when the settings table cannot be read.
    pub async fn print_settings(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<PrintSettings, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let raw: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE setting_key = ?")
                .bind(PRINT_SETTINGS_KEY)
                .fetch_optional(&self.pool)
                .await?;

        Ok(raw
            .as_deref()
            .and_then(|value| serde_json::from_str::<PrintSettings>(value).ok())
            .filter(|settings| settings.validate().is_ok())
            .unwrap_or_default())
    }

    /// Validates and persists receipt customization in the local settings table.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor without
    /// [`Permission::Administer`], [`StorageError::PrintSettings`] for invalid
    /// values, or a database/serialization error when the setting cannot be stored.
    pub async fn set_print_settings(
        &self,
        settings: &PrintSettings,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        settings.validate()?;
        let json = serde_json::to_string(settings)
            .map_err(|error| StorageError::PrintSettingsSerialization(error.to_string()))?;
        sqlx::query(
            "INSERT INTO app_settings (setting_key, value) VALUES (?, ?)
             ON CONFLICT(setting_key) DO UPDATE SET value = excluded.value",
        )
        .bind(PRINT_SETTINGS_KEY)
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{PrintSettings, Role, UserDraft};

    use super::{Database, StorageError};
    use crate::OnboardingDraft;

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Print Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: None,
            pharmacist_name: "Pharmacist".to_owned(),
            pharmacist_registration_number: "TN-1".to_owned(),
            invoice_prefix: "P".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    async fn database() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::connect(directory.path().join("print.sqlite"))
            .await
            .unwrap();
        db.onboard(&onboarding()).await.unwrap();
        (directory, db)
    }

    #[tokio::test]
    async fn missing_and_malformed_settings_use_defaults() {
        let (_directory, db) = database().await;
        assert_eq!(
            db.print_settings(None).await.unwrap(),
            PrintSettings::default()
        );

        sqlx::query("INSERT INTO app_settings (setting_key, value) VALUES ('print_settings', ?)")
            .bind("not-json")
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(
            db.print_settings(None).await.unwrap(),
            PrintSettings::default()
        );

        sqlx::query("UPDATE app_settings SET value = ? WHERE setting_key = 'print_settings'")
            .bind(r#"{"paper_width_chars":99}"#)
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(
            db.print_settings(None).await.unwrap(),
            PrintSettings::default()
        );
    }

    #[tokio::test]
    async fn settings_persist_and_writes_require_administer() {
        let (_directory, db) = database().await;
        let cashier = db
            .create_user(
                &UserDraft {
                    username: "cashier.print".to_owned(),
                    display_name: "Cashier".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Cashier.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        let settings = PrintSettings {
            pharmacy_name: "Custom Pharmacy".to_owned(),
            paper_width_chars: 58,
            copies: 2,
            auto_print: true,
            ..PrintSettings::default()
        };
        assert!(matches!(
            db.set_print_settings(&settings, Some(&cashier.id)).await,
            Err(StorageError::Forbidden)
        ));

        db.set_print_settings(&settings, None).await.unwrap();
        assert_eq!(
            db.print_settings(Some(&cashier.id)).await.unwrap(),
            settings
        );
    }

    #[tokio::test]
    async fn invalid_settings_are_rejected_before_persistence() {
        let (_directory, db) = database().await;
        let invalid = PrintSettings {
            paper_width_chars: 31,
            ..PrintSettings::default()
        };
        assert!(matches!(
            db.set_print_settings(&invalid, None).await,
            Err(StorageError::PrintSettings(_))
        ));
    }
}
