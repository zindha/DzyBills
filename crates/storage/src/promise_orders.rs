//! Promise orders for medicines that cannot be supplied today, plus
//! substitute suggestions by salt, strength and dosage form.

use dzybills_domain::{Money, Permission, PromiseOrderDraft, PromiseOrderError};
use sqlx::Row;
use uuid::Uuid;

use super::{Database, StorageError, current_timestamp};

/// One stored promise order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromiseOrderRecord {
    /// The promise identity.
    pub id: String,
    /// The requested medicine master, when resolved.
    pub medicine_id: Option<String>,
    /// The medicine name as requested.
    pub medicine_name: String,
    /// Units the customer asked for.
    pub quantity: i64,
    /// The customer master identity, when linked.
    pub customer_id: Option<String>,
    /// The customer name as entered.
    pub customer_name: Option<String>,
    /// The customer mobile number as entered.
    pub customer_phone: Option<String>,
    /// The suggested in-stock substitute, when one was found.
    pub substitute_medicine_id: Option<String>,
    /// The substitute's name at recording time.
    pub substitute_name: Option<String>,
    /// `open`, `fulfilled` or `cancelled`.
    pub status_code: String,
    /// Optional staff notes.
    pub notes: Option<String>,
    /// The user who recorded the promise, when known.
    pub created_by_user_id: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: i64,
    /// Fulfilment timestamp in Unix seconds.
    pub fulfilled_at: Option<i64>,
    /// The invoice that fulfilled the promise, when linked.
    pub fulfilled_invoice_number: Option<String>,
}

/// One in-stock substitute candidate for a requested medicine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubstituteRecord {
    /// The substitute medicine identity.
    pub medicine_id: String,
    /// The brand or label name.
    pub name: String,
    /// The manufacturer shown on the pack.
    pub manufacturer: Option<String>,
    /// The generic or salt name.
    pub generic_name: Option<String>,
    /// The strength such as `500 mg`.
    pub strength: Option<String>,
    /// The dosage form such as `Tablet`.
    pub dosage_form: String,
    /// The stable drug schedule code.
    pub schedule_code: String,
    /// Unexpired units on hand.
    pub units_on_hand: i64,
    /// MRP of the earliest-expiry batch on hand.
    pub nearest_mrp: Option<Money>,
    /// Earliest expiry among batches on hand.
    pub nearest_expiry: Option<String>,
}

async fn enqueue_promise_update(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    context: &super::BranchContext,
    promise_id: &str,
    now: i64,
) -> Result<(), StorageError> {
    let row = sqlx::query(
        "SELECT medicine_id, medicine_name, quantity, customer_id, customer_name,
                customer_phone, substitute_medicine_id, status, notes,
                fulfilled_invoice_number, fulfilled_at
         FROM promise_orders WHERE id = ? AND branch_id = ?",
    )
    .bind(promise_id)
    .bind(&context.branch_id)
    .fetch_one(&mut **transaction)
    .await?;
    let payload = serde_json::json!({
        "medicine_id": row.try_get::<Option<String>, _>("medicine_id")?,
        "medicine_name": row.try_get::<String, _>("medicine_name")?,
        "quantity": row.try_get::<i64, _>("quantity")?,
        "customer_id": row.try_get::<Option<String>, _>("customer_id")?,
        "customer_name": row.try_get::<Option<String>, _>("customer_name")?,
        "customer_phone": row.try_get::<Option<String>, _>("customer_phone")?,
        "substitute_medicine_id": row.try_get::<Option<String>, _>("substitute_medicine_id")?,
        "status": row.try_get::<String, _>("status")?,
        "notes": row.try_get::<Option<String>, _>("notes")?,
        "fulfilled_invoice_number": row.try_get::<Option<String>, _>("fulfilled_invoice_number")?,
        "fulfilled_at": row.try_get::<Option<i64>, _>("fulfilled_at")?,
        "created_at": now,
    })
    .to_string();
    super::sync::enqueue_sync_event(
        transaction,
        context,
        "promise_order",
        promise_id,
        "update",
        &payload,
        now,
    )
    .await
}

const PROMISE_COLUMNS: &str = "p.id, p.medicine_id, p.medicine_name, p.quantity,
    p.customer_id, p.customer_name, p.customer_phone, p.substitute_medicine_id,
    sub.name AS substitute_name, p.status, p.notes, p.created_by_user_id,
    p.created_at, p.fulfilled_at, p.fulfilled_invoice_number";

fn map_promise(row: &sqlx::sqlite::SqliteRow) -> Result<PromiseOrderRecord, StorageError> {
    Ok(PromiseOrderRecord {
        id: row.try_get("id")?,
        medicine_id: row.try_get("medicine_id")?,
        medicine_name: row.try_get("medicine_name")?,
        quantity: row.try_get("quantity")?,
        customer_id: row.try_get("customer_id")?,
        customer_name: row.try_get("customer_name")?,
        customer_phone: row.try_get("customer_phone")?,
        substitute_medicine_id: row.try_get("substitute_medicine_id")?,
        substitute_name: row.try_get("substitute_name")?,
        status_code: row.try_get("status")?,
        notes: row.try_get("notes")?,
        created_by_user_id: row.try_get("created_by_user_id")?,
        created_at: row.try_get("created_at")?,
        fulfilled_at: row.try_get("fulfilled_at")?,
        fulfilled_invoice_number: row.try_get("fulfilled_invoice_number")?,
    })
}

fn normalize_key(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Database {
    /// Records customer demand that cannot be met today.
    ///
    /// When the draft resolves to a medicine, the best in-stock substitute
    /// (if any) is stored alongside it. Requires `Bill`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access, a
    /// promise validation error, [`StorageError::MedicineNotFound`] or
    /// [`StorageError::CustomerNotFound`] for unknown links, or a database
    /// error.
    pub async fn create_promise_order(
        &self,
        draft: &PromiseOrderDraft,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;

        if let Some(medicine_id) = draft.medicine_id.as_deref() {
            let found: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM medicines WHERE id = ? AND branch_id = ? AND is_active = 1",
            )
            .bind(medicine_id.trim())
            .bind(&context.branch_id)
            .fetch_optional(&self.pool)
            .await?;
            if found.is_none() {
                return Err(StorageError::MedicineNotFound);
            }
        }
        if let Some(customer_id) = draft.customer_id.as_deref() {
            let found: Option<i64> = sqlx::query_scalar(
                "SELECT 1 FROM customers WHERE id = ? AND branch_id = ? AND is_active = 1",
            )
            .bind(customer_id.trim())
            .bind(&context.branch_id)
            .fetch_optional(&self.pool)
            .await?;
            if found.is_none() {
                return Err(StorageError::CustomerNotFound);
            }
        }

        let substitute_id = match draft.medicine_id.as_deref() {
            Some(medicine_id) => {
                let substitutes = self.find_substitutes(medicine_id, actor_user_id).await?;
                substitutes.first().map(|item| item.medicine_id.clone())
            }
            None => None,
        };

        let now = current_timestamp()?;
        let id = Uuid::new_v4().to_string();
        let medicine_id = draft.medicine_id.as_deref().map(str::trim);
        let customer_id = draft.customer_id.as_deref().map(str::trim);
        let customer_name = draft.customer_name.as_deref().map(str::trim);
        let customer_phone = draft.customer_phone.as_deref().map(str::trim);
        let notes = draft.notes.as_deref().map(str::trim);
        let substitute_id = substitute_id.as_deref();
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO promise_orders
                (id, tenant_id, branch_id, medicine_id, medicine_name, quantity,
                 customer_id, customer_name, customer_phone, substitute_medicine_id,
                 status, notes, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'open', ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(medicine_id)
        .bind(draft.medicine_name.trim())
        .bind(draft.quantity)
        .bind(customer_id)
        .bind(customer_name)
        .bind(customer_phone)
        .bind(substitute_id)
        .bind(notes)
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({
            "medicine_id": medicine_id,
            "medicine_name": draft.medicine_name.trim(),
            "quantity": draft.quantity,
            "customer_id": customer_id,
            "customer_name": customer_name,
            "customer_phone": customer_phone,
            "substitute_medicine_id": substitute_id,
            "status": "open",
            "notes": notes,
            "fulfilled_invoice_number": null,
            "fulfilled_at": null,
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "promise_order",
            &id,
            "create",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    /// Lists promise orders in the active branch, open ones first.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access or a
    /// database error.
    pub async fn promise_orders(
        &self,
        include_closed: bool,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<PromiseOrderRecord>, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(&format!(
            "SELECT {PROMISE_COLUMNS}
             FROM promise_orders p
             LEFT JOIN medicines sub ON sub.id = p.substitute_medicine_id
             WHERE p.branch_id = ? AND (? OR p.status = 'open')
             ORDER BY CASE WHEN p.status = 'open' THEN 0 ELSE 1 END,
                      p.created_at DESC, p.id DESC
             LIMIT 100"
        ))
        .bind(&context.branch_id)
        .bind(i64::from(include_closed))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(map_promise).collect()
    }

    /// Marks an open promise fulfilled, optionally linking the invoice that
    /// supplied it. Returns whether a row changed.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access, a
    /// promise validation error for an oversized invoice number, or a
    /// database error.
    pub async fn fulfil_promise_order(
        &self,
        id: &str,
        invoice_number: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<bool, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let invoice_number = invoice_number.map(str::trim).filter(|v| !v.is_empty());
        if invoice_number.is_some_and(|value| value.chars().count() > 200) {
            return Err(StorageError::PromiseOrder(
                PromiseOrderError::FieldTooLong {
                    field: "invoice number",
                    max: 200,
                },
            ));
        }
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE promise_orders
             SET status = 'fulfilled', fulfilled_at = ?, fulfilled_invoice_number = ?
             WHERE id = ? AND branch_id = ? AND status = 'open'",
        )
        .bind(now)
        .bind(invoice_number)
        .bind(id.trim())
        .bind(&context.branch_id)
        .execute(&mut *transaction)
        .await?;
        let changed = updated.rows_affected() > 0;
        if changed {
            enqueue_promise_update(&mut transaction, &context, id.trim(), now).await?;
        }
        transaction.commit().await?;
        Ok(changed)
    }

    /// Cancels an open promise order. Returns whether a row changed.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without billing access or a
    /// database error.
    pub async fn cancel_promise_order(
        &self,
        id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<bool, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE promise_orders SET status = 'cancelled'
             WHERE id = ? AND branch_id = ? AND status = 'open'",
        )
        .bind(id.trim())
        .bind(&context.branch_id)
        .execute(&mut *transaction)
        .await?;
        let changed = updated.rows_affected() > 0;
        if changed {
            enqueue_promise_update(&mut transaction, &context, id.trim(), now).await?;
        }
        transaction.commit().await?;
        Ok(changed)
    }

    /// Finds in-stock substitutes for a medicine: same normalised generic
    /// name, and matching strength/dosage form when both sides carry them.
    ///
    /// Requires `Bill` or `ManageInventory` for an explicit actor.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor without billing or
    /// inventory access, [`StorageError::MedicineNotFound`] for an unknown
    /// medicine, or a database error.
    pub async fn find_substitutes(
        &self,
        medicine_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<SubstituteRecord>, StorageError> {
        self.require_bill_or_inventory(actor_user_id).await?;
        let context = self.branch_context().await?;
        let target = sqlx::query(
            "SELECT generic_name, strength, dosage_form FROM medicines
             WHERE id = ? AND branch_id = ? AND is_active = 1",
        )
        .bind(medicine_id.trim())
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::MedicineNotFound)?;
        let target_generic: Option<String> = target.try_get("generic_name")?;
        let target_key = target_generic
            .as_deref()
            .map(normalize_key)
            .filter(|value| !value.is_empty());
        let Some(target_key) = target_key else {
            return Ok(Vec::new());
        };
        let target_strength: Option<String> = target
            .try_get::<Option<String>, _>("strength")?
            .map(|value| normalize_key(&value))
            .filter(|value| !value.is_empty());
        let target_form: String = target.try_get("dosage_form")?;
        let target_form_key = normalize_key(&target_form);

        let rows = sqlx::query(
            "SELECT m.id, m.name, m.manufacturer, m.generic_name, m.strength,
                    m.dosage_form, m.schedule,
                    COALESCE((SELECT SUM(b.units_on_hand) FROM batches b
                              WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                                AND b.expiry_date >= date('now', 'localtime')), 0) AS units_on_hand,
                    (SELECT b.mrp_per_unit_paise FROM batches b
                     WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                       AND b.units_on_hand > 0
                       AND b.expiry_date >= date('now', 'localtime')
                     ORDER BY b.expiry_date, b.id LIMIT 1) AS nearest_mrp,
                    (SELECT MIN(b.expiry_date) FROM batches b
                     WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                       AND b.units_on_hand > 0
                       AND b.expiry_date >= date('now', 'localtime')) AS nearest_expiry
             FROM medicines m
             WHERE m.branch_id = ? AND m.is_active = 1 AND m.id != ?
             ORDER BY units_on_hand DESC, m.name COLLATE NOCASE, m.id",
        )
        .bind(&context.branch_id)
        .bind(medicine_id.trim())
        .fetch_all(&self.pool)
        .await?;

        let mut substitutes = Vec::new();
        for row in &rows {
            let units_on_hand: i64 = row.try_get("units_on_hand")?;
            if units_on_hand <= 0 {
                continue;
            }
            let generic_key: Option<String> = row
                .try_get::<Option<String>, _>("generic_name")?
                .map(|value| normalize_key(&value))
                .filter(|value| !value.is_empty());
            if generic_key.as_deref() != Some(target_key.as_str()) {
                continue;
            }
            let strength_key: Option<String> = row
                .try_get::<Option<String>, _>("strength")?
                .map(|value| normalize_key(&value))
                .filter(|value| !value.is_empty());
            if let (Some(want), Some(have)) = (&target_strength, &strength_key) {
                if want != have {
                    continue;
                }
            }
            let form: String = row.try_get("dosage_form")?;
            let form_key = normalize_key(&form);
            if !target_form_key.is_empty() && !form_key.is_empty() && form_key != target_form_key {
                continue;
            }
            substitutes.push(SubstituteRecord {
                medicine_id: row.try_get("id")?,
                name: row.try_get("name")?,
                manufacturer: row.try_get("manufacturer")?,
                generic_name: row.try_get("generic_name")?,
                strength: row.try_get("strength")?,
                dosage_form: form,
                schedule_code: row.try_get("schedule")?,
                units_on_hand,
                nearest_mrp: row
                    .try_get::<Option<i64>, _>("nearest_mrp")?
                    .map(Money::from_paise),
                nearest_expiry: row.try_get("nearest_expiry")?,
            });
        }
        Ok(substitutes)
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DrugSchedule, MedicineDraft, Money, PackConfiguration, PromiseOrderDraft,
        Role, StockReceipt, UserDraft,
    };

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

    fn medicine(name: &str, generic: &str, strength: Option<&str>, form: &str) -> MedicineDraft {
        MedicineDraft {
            name: name.to_owned(),
            generic_name: Some(generic.to_owned()),
            manufacturer: Some("Dzy Labs".to_owned()),
            strength: strength.map(str::to_owned),
            dosage_form: form.to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 0,
            barcode: None,
        }
    }

    fn receipt(units: i64) -> StockReceipt {
        StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units,
            cost_per_unit: Money::from_paise(100),
            mrp_per_unit: Money::from_paise(200),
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

    fn promise(medicine_id: Option<&str>, name: &str) -> PromiseOrderDraft {
        PromiseOrderDraft {
            medicine_id: medicine_id.map(str::to_owned),
            medicine_name: name.to_owned(),
            quantity: 2,
            customer_id: None,
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            notes: None,
        }
    }

    async fn substitute_fixture(database: &Database) -> (String, String) {
        let target = database
            .create_medicine(&medicine(
                "BrandA 500",
                "Paracetamol",
                Some("500 mg"),
                "Tablet",
            ))
            .await
            .unwrap();
        let substitute = database
            .create_medicine(&medicine(
                "GenericP",
                "paracetamol",
                Some("500 mg"),
                "Tablet",
            ))
            .await
            .unwrap();
        database
            .receive_stock(&substitute, &receipt(10), None)
            .await
            .unwrap();
        let wrong_strength = database
            .create_medicine(&medicine(
                "Para250",
                "Paracetamol",
                Some("250 mg"),
                "Tablet",
            ))
            .await
            .unwrap();
        database
            .receive_stock(&wrong_strength, &receipt(10), None)
            .await
            .unwrap();
        let wrong_form = database
            .create_medicine(&medicine(
                "ParaSyrup",
                "Paracetamol",
                Some("500 mg"),
                "Syrup",
            ))
            .await
            .unwrap();
        database
            .receive_stock(&wrong_form, &receipt(10), None)
            .await
            .unwrap();
        database
            .create_medicine(&medicine(
                "ParaEmpty",
                "Paracetamol",
                Some("500 mg"),
                "Tablet",
            ))
            .await
            .unwrap();
        (target, substitute)
    }

    #[tokio::test]
    async fn substitutes_match_salt_strength_and_form_with_stock() {
        let (_directory, database) = configured_database().await;
        let (target, substitute) = substitute_fixture(&database).await;

        let found = database.find_substitutes(&target, None).await.unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].medicine_id, substitute);
        assert_eq!(found[0].units_on_hand, 10);
        assert_eq!(found[0].nearest_mrp, Some(Money::from_paise(200)));

        assert!(matches!(
            database.find_substitutes("missing", None).await,
            Err(StorageError::MedicineNotFound)
        ));
    }

    #[tokio::test]
    async fn promise_lifecycle_records_substitute_and_transitions_once() {
        let (_directory, database) = configured_database().await;
        let (target, substitute) = substitute_fixture(&database).await;

        let first = database
            .create_promise_order(&promise(Some(&target), "BrandA 500"), None)
            .await
            .unwrap();
        let second = database
            .create_promise_order(&promise(None, "Unknown-X"), None)
            .await
            .unwrap();

        let open = database.promise_orders(false, None).await.unwrap();
        assert_eq!(open.len(), 2);
        let first_record = open.iter().find(|item| item.id == first).unwrap();
        assert_eq!(
            first_record.substitute_medicine_id.as_deref(),
            Some(substitute.as_str())
        );
        assert_eq!(first_record.substitute_name.as_deref(), Some("GenericP"));

        assert!(
            database
                .fulfil_promise_order(&first, Some("B1/26-27/0007"), None)
                .await
                .unwrap()
        );
        assert!(
            !database
                .fulfil_promise_order(&first, None, None)
                .await
                .unwrap()
        );

        let all = database.promise_orders(true, None).await.unwrap();
        assert_eq!(all[0].id, second, "open promises list first");
        let fulfilled = all.iter().find(|item| item.id == first).unwrap();
        assert_eq!(fulfilled.status_code, "fulfilled");
        assert_eq!(
            fulfilled.fulfilled_invoice_number.as_deref(),
            Some("B1/26-27/0007")
        );
        assert!(fulfilled.fulfilled_at.is_some());

        assert!(database.cancel_promise_order(&second, None).await.unwrap());
        assert!(!database.cancel_promise_order(&second, None).await.unwrap());
        assert!(
            database
                .promise_orders(false, None)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn promises_require_bill_permission_and_valid_links() {
        let (_directory, database) = configured_database().await;
        let auditor = database
            .create_user(
                &UserDraft {
                    username: "auditor.promise".to_owned(),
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
                .create_promise_order(&promise(None, "Dolo 650"), Some(&auditor.id))
                .await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.promise_orders(false, Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database
                .fulfil_promise_order("x", None, Some(&auditor.id))
                .await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.cancel_promise_order("x", Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.find_substitutes("x", Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database
                .create_promise_order(&promise(Some("missing-med"), "Dolo 650"), None)
                .await,
            Err(StorageError::MedicineNotFound)
        ));
    }
}
