//! Presentation preferences for this computer, independent of tenant business data.

use dzybills_domain::UiLanguage;

use crate::{Database, StorageError};

impl Database {
    /// Loads this computer's shell language. Available before local sign-in.
    ///
    /// # Errors
    /// Returns a database error if the existing settings table cannot be read.
    pub async fn ui_language(&self) -> Result<UiLanguage, StorageError> {
        let code: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE setting_key = 'ui_language'")
                .fetch_optional(&self.pool)
                .await?;
        Ok(code
            .as_deref()
            .map_or(UiLanguage::default(), UiLanguage::from_code))
    }

    /// Saves only the local presentation preference; no business permissions change.
    ///
    /// # Errors
    /// Returns a database error when the preference cannot be stored.
    pub async fn set_ui_language(&self, language: UiLanguage) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO app_settings (setting_key, value) VALUES ('ui_language', ?)
             ON CONFLICT(setting_key) DO UPDATE SET value = excluded.value",
        )
        .bind(language.code())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn language_defaults_to_english_before_onboarding() {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::connect(directory.path().join("settings.sqlite"))
            .await
            .unwrap();
        assert_eq!(db.ui_language().await.unwrap(), UiLanguage::English);
    }

    #[tokio::test]
    async fn language_persists_when_the_database_is_reopened() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.sqlite");
        let db = Database::connect(&path).await.unwrap();
        db.set_ui_language(UiLanguage::Tamil).await.unwrap();
        db.pool.close().await;
        let reopened = Database::connect(&path).await.unwrap();
        assert_eq!(reopened.ui_language().await.unwrap(), UiLanguage::Tamil);
        reopened.set_ui_language(UiLanguage::English).await.unwrap();
        assert_eq!(reopened.ui_language().await.unwrap(), UiLanguage::English);
    }

    #[tokio::test]
    async fn language_changes_preserve_the_active_branch_setting() {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::connect(directory.path().join("settings.sqlite"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO app_settings VALUES ('active_branch', 'branch-untouched')")
            .execute(&db.pool)
            .await
            .unwrap();
        db.set_ui_language(UiLanguage::Tamil).await.unwrap();
        let branch: String = sqlx::query_scalar(
            "SELECT value FROM app_settings WHERE setting_key = 'active_branch'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(branch, "branch-untouched");
    }

    #[tokio::test]
    async fn unknown_stored_language_falls_back_without_rewriting_it() {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::connect(directory.path().join("settings.sqlite"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO app_settings VALUES ('ui_language', 'future-language')")
            .execute(&db.pool)
            .await
            .unwrap();
        assert_eq!(db.ui_language().await.unwrap(), UiLanguage::English);
        let raw: String =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE setting_key = 'ui_language'")
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(raw, "future-language");
    }
}
