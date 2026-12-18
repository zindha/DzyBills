//! Doctor master, referral commission summaries, and payouts.

use dzybills_domain::{
    DoctorDraft, DoctorPayoutDraft, DoctorRecord, DoctorSummary, Money, Permission,
};
use sqlx::Row;
use uuid::Uuid;

use super::{Database, StorageError, current_timestamp};

impl Database {
    /// Creates a doctor in the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Administer,
    /// [`StorageError::DuplicateDoctorRegistration`] for a repeated registration,
    /// a doctor validation error, or a database error.
    pub async fn create_doctor(
        &self,
        draft: &DoctorDraft,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        ensure_doctor_registration(&self.pool, &context.branch_id, draft, None).await?;
        let now = current_timestamp()?;
        let id = Uuid::new_v4().to_string();
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO doctors
                (id, tenant_id, branch_id, name, registration_number, specialty, phone,
                 commission_bp, is_active, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.name.trim())
        .bind(draft.registration_number.trim())
        .bind(draft.specialty.trim())
        .bind(draft.phone.trim())
        .bind(i64::from(draft.commission_bp))
        .bind(i64::from(draft.is_active))
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        let sync_payload = doctor_sync_payload(&id, draft, now);
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "doctor",
            &id,
            "create",
            &sync_payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        let payload = serde_json::json!({
            "name": draft.name.trim(),
            "commission_bp": draft.commission_bp,
        });
        audit_doctor(
            &self.pool,
            &context,
            actor_user_id,
            "DOCTOR_CREATED",
            &id,
            now,
            &payload.to_string(),
        )
        .await?;
        Ok(id)
    }

    /// Updates a doctor master.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Administer,
    /// [`StorageError::DoctorNotFound`] for an unknown doctor,
    /// [`StorageError::DuplicateDoctorRegistration`], a validation error, or a
    /// database error.
    pub async fn update_doctor(
        &self,
        doctor_id: &str,
        draft: &DoctorDraft,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        ensure_doctor_registration(&self.pool, &context.branch_id, draft, Some(doctor_id)).await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE doctors
             SET name = ?, registration_number = ?, specialty = ?, phone = ?,
                 commission_bp = ?, is_active = ?, updated_at = ?
             WHERE id = ? AND branch_id = ?",
        )
        .bind(draft.name.trim())
        .bind(draft.registration_number.trim())
        .bind(draft.specialty.trim())
        .bind(draft.phone.trim())
        .bind(i64::from(draft.commission_bp))
        .bind(i64::from(draft.is_active))
        .bind(now)
        .bind(doctor_id)
        .bind(&context.branch_id)
        .execute(&mut *transaction)
        .await?;
        if updated.rows_affected() == 0 {
            return Err(StorageError::DoctorNotFound);
        }
        let sync_payload = doctor_sync_payload(doctor_id, draft, now);
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "doctor",
            doctor_id,
            "update",
            &sync_payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        let payload = serde_json::json!({
            "name": draft.name.trim(),
            "commission_bp": draft.commission_bp,
        });
        audit_doctor(
            &self.pool,
            &context,
            actor_user_id,
            "DOCTOR_UPDATED",
            doctor_id,
            now,
            &payload.to_string(),
        )
        .await?;
        Ok(())
    }

    /// Lists doctors in the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without `ViewReports` or a database error.
    pub async fn doctors(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<DoctorRecord>, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, name, registration_number, specialty, phone, commission_bp,
                    is_active, created_at
             FROM doctors
             WHERE branch_id = ?
             ORDER BY is_active DESC, name, id",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(map_doctor).collect()
    }

    /// Loads one doctor in the active branch.
    ///
    /// # Errors
    ///
    /// Returns a database error when the row cannot be read.
    pub async fn doctor(&self, doctor_id: &str) -> Result<Option<DoctorRecord>, StorageError> {
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT id, name, registration_number, specialty, phone, commission_bp,
                    is_active, created_at
             FROM doctors WHERE id = ? AND branch_id = ?",
        )
        .bind(doctor_id)
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(map_doctor).transpose()
    }

    /// Returns all-time earned, paid, and outstanding commission per doctor.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without `ViewReports` or a database error.
    pub async fn doctor_summaries(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<DoctorSummary>, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT d.id, d.name, d.registration_number, d.commission_bp, d.is_active,
                    COALESCE((SELECT SUM(e.amount_paise) FROM doctor_commission_entries e
                              WHERE e.doctor_id = d.id AND e.branch_id = d.branch_id), 0) AS earned,
                    COALESCE((SELECT SUM(p.amount_paise) FROM doctor_payouts p
                              WHERE p.doctor_id = d.id AND p.branch_id = d.branch_id), 0) AS paid
             FROM doctors d
             WHERE d.branch_id = ?
             ORDER BY d.is_active DESC, d.name, d.id",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let earned: i64 = row.try_get("earned")?;
                let paid: i64 = row.try_get("paid")?;
                Ok(DoctorSummary {
                    id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    registration_number: row.try_get("registration_number")?,
                    commission_bp: u16::try_from(row.try_get::<i64, _>("commission_bp")?)
                        .map_err(|_| StorageError::InventoryInconsistent)?,
                    is_active: row.try_get::<i64, _>("is_active")? == 1,
                    earned: Money::from_paise(earned),
                    paid: Money::from_paise(paid),
                    outstanding: Money::from_paise(earned - paid),
                })
            })
            .collect()
    }

    /// Records a referral commission payout.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Administer,
    /// [`StorageError::DoctorNotFound`] for an unknown doctor, a payout validation
    /// error, or a database error.
    pub async fn record_doctor_payout(
        &self,
        draft: &DoctorPayoutDraft,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM doctors WHERE id = ? AND branch_id = ?")
                .bind(draft.doctor_id.trim())
                .bind(&context.branch_id)
                .fetch_optional(&mut *transaction)
                .await?;
        if exists.is_none() {
            return Err(StorageError::DoctorNotFound);
        }
        let id = Uuid::new_v4().to_string();
        let reference = draft
            .reference
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let note = draft
            .note
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        sqlx::query(
            "INSERT INTO doctor_payouts
                (id, tenant_id, branch_id, doctor_id, amount_paise, mode, reference,
                 note, paid_on, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.doctor_id.trim())
        .bind(draft.amount.paise())
        .bind(draft.mode.code())
        .bind(reference)
        .bind(note)
        .bind(draft.paid_on.to_iso())
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({
            "doctor_id": draft.doctor_id.trim(),
            "amount_paise": draft.amount.paise(),
            "mode": draft.mode.code(),
        });
        audit_doctor(
            &mut *transaction,
            &context,
            actor_user_id,
            "DOCTOR_PAYOUT",
            &id,
            now,
            &payload.to_string(),
        )
        .await?;
        let sync_payload = serde_json::json!({
            "doctor_id": draft.doctor_id.trim(),
            "amount_paise": draft.amount.paise(),
            "mode": draft.mode.code(),
            "reference": reference,
            "note": note,
            "paid_on": draft.paid_on.to_iso(),
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "doctor_payout",
            &id,
            "create",
            &sync_payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(id)
    }
}

async fn ensure_doctor_registration(
    pool: &sqlx::SqlitePool,
    branch_id: &str,
    draft: &DoctorDraft,
    exclude_id: Option<&str>,
) -> Result<(), StorageError> {
    let registration = draft.registration_number.trim();
    if registration.is_empty() {
        return Ok(());
    }
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM doctors
         WHERE branch_id = ? AND registration_number = ? AND id <> COALESCE(?, '')",
    )
    .bind(branch_id)
    .bind(registration)
    .bind(exclude_id.unwrap_or(""))
    .fetch_optional(pool)
    .await?;
    if existing.is_some() {
        return Err(StorageError::DuplicateDoctorRegistration);
    }
    Ok(())
}

fn map_doctor(row: &sqlx::sqlite::SqliteRow) -> Result<DoctorRecord, StorageError> {
    Ok(DoctorRecord {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        registration_number: row.try_get("registration_number")?,
        specialty: row.try_get("specialty")?,
        phone: row.try_get("phone")?,
        commission_bp: u16::try_from(row.try_get::<i64, _>("commission_bp")?)
            .map_err(|_| StorageError::InventoryInconsistent)?,
        is_active: row.try_get::<i64, _>("is_active")? == 1,
        created_at: row.try_get("created_at")?,
    })
}

fn doctor_sync_payload(doctor_id: &str, draft: &DoctorDraft, now: i64) -> String {
    serde_json::json!({
        "doctor_id": doctor_id,
        "name": draft.name.trim(),
        "registration_number": draft.registration_number.trim(),
        "specialty": draft.specialty.trim(),
        "phone": draft.phone.trim(),
        "commission_bp": draft.commission_bp,
        "is_active": draft.is_active,
        "created_at": now,
    })
    .to_string()
}

async fn audit_doctor<'e, E>(
    executor: E,
    context: &super::BranchContext,
    actor_user_id: Option<&str>,
    event_type: &str,
    entity_id: &str,
    now: i64,
    payload: &str,
) -> Result<(), StorageError>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "INSERT INTO audit_logs
            (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
             entity_type, entity_id, occurred_at, payload_json)
         VALUES (?, ?, ?, ?, ?, ?, 'doctor', ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(&context.terminal_id)
    .bind(actor_user_id)
    .bind(event_type)
    .bind(entity_id)
    .bind(now)
    .bind(payload)
    .execute(executor)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DoctorDraft, DoctorPayoutDraft, DoctorPayoutMode, DoctorRecord, DrugSchedule,
        InvoiceDraft, MedicineDraft, Money, OnboardingDraft, PackConfiguration, PaymentMode,
        SaleLineDraft, StockReceipt,
    };

    use super::Database;
    use crate::StorageError;

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Doctor Test".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn doctor() -> DoctorDraft {
        DoctorDraft {
            name: "Priya".to_owned(),
            registration_number: "TN-MC-1234".to_owned(),
            specialty: "General medicine".to_owned(),
            phone: "9876543210".to_owned(),
            commission_bp: 500,
            is_active: true,
        }
    }

    async fn configured() -> (tempfile::TempDir, Database, String, DoctorRecord) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding()).await.unwrap();
        let medicine_id = database
            .create_medicine(&MedicineDraft {
                name: "Paracetamol 500".to_owned(),
                generic_name: None,
                manufacturer: None,
                strength: None,
                dosage_form: "Tablet".to_owned(),
                schedule: DrugSchedule::General,
                hsn_code: "30049099".to_owned(),
                gst_rate_percent: 12,
                pack: PackConfiguration {
                    units_per_strip: 10,
                    strips_per_box: 10,
                },
                reorder_level_units: 5,
                barcode: None,
            })
            .await
            .unwrap();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "B1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 20,
                    cost_per_unit: Money::from_paise(100),
                    mrp_per_unit: Money::from_paise(200),
                },
                None,
            )
            .await
            .unwrap();
        let doctor_id = database.create_doctor(&doctor(), None).await.unwrap();
        let record = database.doctor(&doctor_id).await.unwrap().unwrap();
        (directory, database, medicine_id, record)
    }

    fn bill(medicine_id: &str) -> InvoiceDraft {
        InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: None,
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Cash,
            lines: vec![SaleLineDraft::new(medicine_id, 2)],
        }
    }

    #[tokio::test]
    async fn invoice_commission_and_payout_derive_the_outstanding_balance() {
        let (_directory, database, medicine_id, doctor) = configured().await;
        let invoice = database
            .create_invoice_with_doctor(&bill(&medicine_id), &doctor.id, 0, None)
            .await
            .unwrap();
        assert_eq!(invoice.invoice.doctor_name.as_deref(), Some("Priya"));
        let summaries = database.doctor_summaries(None).await.unwrap();
        assert_eq!(summaries[0].earned, Money::from_paise(18));
        assert_eq!(summaries[0].outstanding, Money::from_paise(18));

        let date = database.business_date().await.unwrap();
        database
            .record_doctor_payout(
                &DoctorPayoutDraft {
                    doctor_id: doctor.id.clone(),
                    amount: Money::from_paise(5),
                    mode: DoctorPayoutMode::Upi,
                    reference: Some("UPI-1".to_owned()),
                    note: None,
                    paid_on: date,
                },
                None,
            )
            .await
            .unwrap();
        let after_payout = database.doctor_summaries(None).await.unwrap();
        assert_eq!(after_payout[0].paid, Money::from_paise(5));
        assert_eq!(after_payout[0].outstanding, Money::from_paise(13));

        let detail = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &detail.lines[0].id,
                1,
                None,
                None,
            )
            .await
            .unwrap();
        let after_return = database.doctor_summaries(None).await.unwrap();
        assert_eq!(after_return[0].earned, Money::from_paise(9));
        assert_eq!(after_return[0].outstanding, Money::from_paise(4));
    }

    #[tokio::test]
    async fn duplicate_registration_is_rejected() {
        let (_directory, database, _medicine_id, _doctor) = configured().await;
        assert!(matches!(
            database.create_doctor(&doctor(), None).await,
            Err(StorageError::DuplicateDoctorRegistration)
        ));
    }
}
