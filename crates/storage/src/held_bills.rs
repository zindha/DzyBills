//! Durable held bills saved at the counter and resumed later.

use dzybills_domain::{HeldBillDraft, Permission};
use sqlx::Row;
use uuid::Uuid;

use super::{Database, StorageError, current_timestamp};

/// Maximum serialized held-bill payload accepted from the counter.
const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
/// Maximum label length after trimming.
const MAX_LABEL_CHARS: usize = 120;
/// Maximum held bills returned by one list call.
const MAX_LISTED: i64 = 100;

/// One stored held bill with its cart snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBillRecord {
    /// The held-bill identity.
    pub id: String,
    /// The staff-facing label shown in the held-bills list.
    pub label: String,
    /// The cart snapshot to resume.
    pub draft: HeldBillDraft,
    /// The user who held the bill, when known.
    pub created_by_user_id: Option<String>,
    /// The creation timestamp in Unix seconds.
    pub created_at: i64,
}

impl Database {
    /// Saves a counter draft for later resumption.
    ///
    /// Requires `Bill`. The label is trimmed and capped; an empty label
    /// becomes `Held bill`. The payload is the validated domain draft,
    /// serialized as JSON and size-capped.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access, a
    /// held-bill validation error, or a database error.
    pub async fn save_held_bill(
        &self,
        draft: &HeldBillDraft,
        label: &str,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        draft.validate()?;
        let payload = serde_json::to_string(draft)
            .map_err(|error| StorageError::Database(sqlx::Error::Encode(error.into())))?;
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(StorageError::InventoryInconsistent);
        }
        let label = label.trim();
        let label = if label.is_empty() {
            "Held bill"
        } else if label.chars().count() > MAX_LABEL_CHARS {
            &label[..label
                .char_indices()
                .nth(MAX_LABEL_CHARS)
                .map_or(label.len(), |(index, _)| index)]
        } else {
            label
        };
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO held_bills
                (id, tenant_id, branch_id, label, payload, created_by_user_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(label)
        .bind(payload)
        .bind(actor_user_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    /// Lists held bills in the active branch, newest first (at most 100).
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access or a
    /// database error. A stored payload that no longer decodes surfaces as
    /// a database error rather than being silently dropped.
    pub async fn held_bills(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<HeldBillRecord>, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, label, payload, created_by_user_id, created_at
             FROM held_bills
             WHERE branch_id = ?
             ORDER BY created_at DESC, id DESC
             LIMIT ?",
        )
        .bind(&context.branch_id)
        .bind(MAX_LISTED)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let payload: String = row.try_get("payload")?;
                let draft: HeldBillDraft = serde_json::from_str(&payload)
                    .map_err(|error| StorageError::Database(sqlx::Error::Decode(error.into())))?;
                Ok(HeldBillRecord {
                    id: row.try_get("id")?,
                    label: row.try_get("label")?,
                    draft,
                    created_by_user_id: row.try_get("created_by_user_id")?,
                    created_at: row.try_get("created_at")?,
                })
            })
            .collect()
    }

    /// Deletes a held bill by identity in the active branch.
    ///
    /// Returns whether a row was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access or a
    /// database error.
    pub async fn delete_held_bill(
        &self,
        id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<bool, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let deleted = sqlx::query("DELETE FROM held_bills WHERE id = ? AND branch_id = ?")
            .bind(id.trim())
            .bind(&context.branch_id)
            .execute(&self.pool)
            .await?;
        Ok(deleted.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{HeldBillDraft, HeldBillLineDraft, Role, UserDraft};

    use super::{Database, StorageError};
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

    fn draft() -> HeldBillDraft {
        HeldBillDraft {
            customer_id: Some("customer-1".to_owned()),
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            patient_address: Some("12 Anna Salai".to_owned()),
            doctor_id: Some("doctor-1".to_owned()),
            doctor_name: Some("Dr. Priya".to_owned()),
            prescriber_registration_number: Some("TN-PH-001".to_owned()),
            prescription_number: Some("RX-9".to_owned()),
            place_of_supply_state: Some("33".to_owned()),
            payment_mode_code: "credit".to_owned(),
            loyalty_points: 7,
            tenders: Vec::new(),
            lines: vec![HeldBillLineDraft {
                medicine_id: "med-1".to_owned(),
                units: 3,
                discount_bp: 250,
            }],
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
    async fn held_bill_round_trips_and_deletes() {
        let (_directory, database) = configured_database().await;
        let id = database
            .save_held_bill(&draft(), "  Meena · morning  ", None)
            .await
            .unwrap();

        let bills = database.held_bills(None).await.unwrap();
        assert_eq!(bills.len(), 1);
        assert_eq!(bills[0].id, id);
        assert_eq!(bills[0].label, "Meena · morning");
        assert_eq!(bills[0].draft, draft());

        assert!(database.delete_held_bill(&id, None).await.unwrap());
        assert!(!database.delete_held_bill(&id, None).await.unwrap());
        assert!(database.held_bills(None).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn held_bill_label_defaults_when_blank() {
        let (_directory, database) = configured_database().await;
        database
            .save_held_bill(&draft(), "   ", None)
            .await
            .unwrap();
        let bills = database.held_bills(None).await.unwrap();
        assert_eq!(bills[0].label, "Held bill");
    }

    #[tokio::test]
    async fn held_bills_require_bill_permission() {
        let (_directory, database) = configured_database().await;
        let auditor = database
            .create_user(
                &UserDraft {
                    username: "auditor.held".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Auditor.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(matches!(
            database
                .save_held_bill(&draft(), "", Some(&auditor.id))
                .await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.held_bills(Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.delete_held_bill("x", Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
    }
}
