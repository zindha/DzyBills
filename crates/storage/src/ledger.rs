//! Pharmacist daily ledger summaries and sign-off.

use dzybills_domain::{BusinessDate, DailyLedgerSummary, Money, SignatureMethod};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

use super::{Database, StorageError, current_timestamp};

/// An active pharmacist in the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PharmacistRecord {
    /// The pharmacist identity.
    pub id: String,
    /// The pharmacist's name.
    pub name: String,
    /// The pharmacy council registration number.
    pub registration_number: String,
}

/// The recorded sign-off for a ledger day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerSignoff {
    /// The pharmacist who signed.
    pub pharmacist_name: String,
    /// The stable signature method code.
    pub signature_method_code: String,
    /// The fingerprint of the signed totals.
    pub record_hash: String,
    /// The sign-off timestamp in Unix seconds.
    pub signed_at: i64,
}

/// A daily ledger with its optional sign-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerDay {
    /// The sales totals and payment split.
    pub summary: DailyLedgerSummary,
    /// The recorded sign-off, when the day is closed.
    pub signoff: Option<LedgerSignoff>,
}

impl Database {
    /// Returns the local business date.
    ///
    /// # Errors
    ///
    /// Returns a database error when SQLite cannot report the date, or a
    /// validation error for an unusable clock value.
    pub async fn business_date(&self) -> Result<BusinessDate, StorageError> {
        self.today().await
    }

    /// Loads the active pharmacists in the branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the pharmacists cannot be read.
    pub async fn pharmacists(&self) -> Result<Vec<PharmacistRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, name, registration_number FROM pharmacists
             WHERE branch_id = ? AND is_active = 1
             ORDER BY name",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                Ok(PharmacistRecord {
                    id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    registration_number: row.try_get("registration_number")?,
                })
            })
            .collect()
    }

    /// Builds the sales totals for one business day.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the day cannot be summarized.
    pub async fn daily_ledger(&self, date: BusinessDate) -> Result<LedgerDay, StorageError> {
        let context = self.branch_context().await?;
        let mut connection = self.pool.acquire().await?;
        let summary = ledger_summary(&mut connection, &context.branch_id, date).await?;
        drop(connection);
        let signoff = self.signoff(&context.branch_id, date).await?;

        Ok(LedgerDay { summary, signoff })
    }

    /// Signs off a day and stores the totals fingerprint.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::PharmacistNotFound`] for an unknown pharmacist,
    /// [`StorageError::AlreadySignedOff`] when the day is closed, or a database
    /// error when the sign-off cannot be saved.
    pub async fn sign_daily_ledger(
        &self,
        date: BusinessDate,
        pharmacist_id: &str,
        signature_method: SignatureMethod,
        actor_user_id: &str,
    ) -> Result<LedgerDay, StorageError> {
        self.require_permission(Some(actor_user_id), dzybills_domain::Permission::SignLedger)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let pharmacist = sqlx::query(
            "SELECT name FROM pharmacists
             WHERE id = ? AND branch_id = ? AND is_active = 1",
        )
        .bind(pharmacist_id)
        .bind(&context.branch_id)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(pharmacist) = pharmacist else {
            return Err(StorageError::PharmacistNotFound);
        };
        let pharmacist_name: String = pharmacist.try_get("name")?;

        let already_signed: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM daily_ledger_signoffs
             WHERE branch_id = ? AND ledger_date = ?",
        )
        .bind(&context.branch_id)
        .bind(date.to_iso())
        .fetch_optional(&mut *transaction)
        .await?;
        if already_signed.is_some() {
            return Err(StorageError::AlreadySignedOff);
        }

        let summary = ledger_summary(&mut transaction, &context.branch_id, date).await?;
        let record_hash = summary.record_hash();
        let signoff_id = Uuid::new_v4().to_string();

        sqlx::query(
            "INSERT INTO daily_ledger_signoffs
                (id, tenant_id, branch_id, pharmacist_id, ledger_date, record_hash,
                 signature_method, signed_at, signed_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&signoff_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(pharmacist_id)
        .bind(date.to_iso())
        .bind(&record_hash)
        .bind(signature_method.code())
        .bind(now)
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, 'LEDGER_SIGNED_OFF', 'ledger', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(actor_user_id)
        .bind(&signoff_id)
        .bind(now)
        .bind(format!(
            r#"{{"ledger_date":"{}","record_hash":"{record_hash}"}}"#,
            date.to_iso()
        ))
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;

        Ok(LedgerDay {
            summary,
            signoff: Some(LedgerSignoff {
                pharmacist_name,
                signature_method_code: signature_method.code().to_owned(),
                record_hash,
                signed_at: now,
            }),
        })
    }

    async fn signoff(
        &self,
        branch_id: &str,
        date: BusinessDate,
    ) -> Result<Option<LedgerSignoff>, StorageError> {
        let row = sqlx::query(
            "SELECT p.name AS pharmacist_name, s.signature_method, s.record_hash, s.signed_at
             FROM daily_ledger_signoffs s
             JOIN pharmacists p ON p.id = s.pharmacist_id
             WHERE s.branch_id = ? AND s.ledger_date = ?
             LIMIT 1",
        )
        .bind(branch_id)
        .bind(date.to_iso())
        .fetch_optional(&self.pool)
        .await?;

        row.map(|row| {
            Ok(LedgerSignoff {
                pharmacist_name: row.try_get("pharmacist_name")?,
                signature_method_code: row.try_get("signature_method")?,
                record_hash: row.try_get("record_hash")?,
                signed_at: row.try_get("signed_at")?,
            })
        })
        .transpose()
    }
}

async fn ledger_summary(
    connection: &mut SqliteConnection,
    branch_id: &str,
    date: BusinessDate,
) -> Result<DailyLedgerSummary, StorageError> {
    let row = sqlx::query(
        "SELECT COUNT(*) AS invoice_count,
                COALESCE(SUM(taxable_paise), 0) AS taxable,
                COALESCE(SUM(cgst_paise), 0) AS cgst,
                COALESCE(SUM(sgst_paise), 0) AS sgst,
                COALESCE(SUM(round_off_paise), 0) AS round_off,
                COALESCE(SUM(total_paise), 0) AS total,
                COALESCE(SUM(CASE WHEN payment_mode = 'cash' THEN total_paise ELSE 0 END), 0) AS cash,
                COALESCE(SUM(CASE WHEN payment_mode = 'upi' THEN total_paise ELSE 0 END), 0) AS upi,
                COALESCE(SUM(CASE WHEN payment_mode = 'card' THEN total_paise ELSE 0 END), 0) AS card,
                COALESCE(SUM(CASE WHEN payment_mode = 'credit' THEN total_paise ELSE 0 END), 0) AS credit
         FROM invoices
         WHERE branch_id = ? AND status = 'completed'
           AND date(created_at, 'unixepoch', 'localtime') = ?",
    )
    .bind(branch_id)
    .bind(date.to_iso())
    .fetch_one(&mut *connection)
    .await?;

    Ok(DailyLedgerSummary {
        date,
        invoice_count: row.try_get("invoice_count")?,
        taxable: Money::from_paise(row.try_get("taxable")?),
        cgst: Money::from_paise(row.try_get("cgst")?),
        sgst: Money::from_paise(row.try_get("sgst")?),
        round_off: Money::from_paise(row.try_get("round_off")?),
        total: Money::from_paise(row.try_get("total")?),
        cash: Money::from_paise(row.try_get("cash")?),
        upi: Money::from_paise(row.try_get("upi")?),
        card: Money::from_paise(row.try_get("card")?),
        credit: Money::from_paise(row.try_get("credit")?),
    })
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money, PackConfiguration,
        PaymentMode, SaleLineDraft, SignatureMethod, StockReceipt,
    };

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

    fn medicine_draft() -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol 500".to_owned(),
            generic_name: Some("Paracetamol".to_owned()),
            manufacturer: Some("Dzy Labs".to_owned()),
            strength: Some("500 mg".to_owned()),
            dosage_form: "Tablet".to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 20,
            barcode: Some("8901234567890".to_owned()),
        }
    }

    fn receipt() -> StockReceipt {
        StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units: 40,
            cost_per_unit: Money::from_paise(12_500),
            mrp_per_unit: Money::from_paise(20_000),
        }
    }

    fn bill(medicine_id: &str, units: i64, payment_mode: PaymentMode) -> InvoiceDraft {
        InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            patient_address: Some("12 Anna Salai, Chennai".to_owned()),
            doctor_name: Some("Dr. Priya".to_owned()),
            prescriber_registration_number: Some("TN-MC-1234".to_owned()),
            prescription_number: Some("RX-100".to_owned()),
            payment_mode,
            lines: vec![SaleLineDraft {
                medicine_id: medicine_id.to_owned(),
                units,
                discount_bp: 0,
            }],
        }
    }

    async fn configured_database() -> (tempfile::TempDir, Database, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        let medicine_id = database.create_medicine(&medicine_draft()).await.unwrap();
        database
            .receive_stock(&medicine_id, &receipt(), None)
            .await
            .unwrap();
        (directory, database, medicine_id)
    }

    async fn actor_id(database: &Database) -> String {
        sqlx::query_scalar("SELECT id FROM users LIMIT 1")
            .fetch_one(&database.pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_daily_ledger_splits_payments() {
        let (_directory, database, medicine_id) = configured_database().await;
        database
            .create_invoice(&bill(&medicine_id, 1, PaymentMode::Cash), None)
            .await
            .unwrap();
        database
            .create_invoice(&bill(&medicine_id, 2, PaymentMode::Upi), None)
            .await
            .unwrap();

        let date = database.business_date().await.unwrap();
        let day = database.daily_ledger(date).await.unwrap();

        assert_eq!(day.summary.invoice_count, 2);
        assert_eq!(day.summary.cash, Money::from_paise(20_000));
        assert_eq!(day.summary.upi, Money::from_paise(40_000));
        assert_eq!(day.summary.card, Money::ZERO);
        assert_eq!(day.summary.total, Money::from_paise(60_000));
        assert!(day.signoff.is_none());
    }

    #[tokio::test]
    async fn signing_off_records_the_pharmacist_and_fingerprint() {
        let (_directory, database, medicine_id) = configured_database().await;
        database
            .create_invoice(&bill(&medicine_id, 1, PaymentMode::Cash), None)
            .await
            .unwrap();
        let pharmacists = database.pharmacists().await.unwrap();
        assert_eq!(pharmacists.len(), 1);
        let date = database.business_date().await.unwrap();
        let actor = actor_id(&database).await;

        let day = database
            .sign_daily_ledger(
                date,
                &pharmacists[0].id,
                SignatureMethod::Electronic,
                &actor,
            )
            .await
            .unwrap();

        let signoff = day.signoff.as_ref().unwrap();
        assert_eq!(signoff.pharmacist_name, "Dr. Priya");
        assert_eq!(signoff.signature_method_code, "electronic");
        assert_eq!(signoff.record_hash.len(), 16);

        let reloaded = database.daily_ledger(date).await.unwrap();
        assert_eq!(
            reloaded.signoff.as_ref().unwrap().record_hash,
            signoff.record_hash
        );
        let audit_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs WHERE event_type = 'LEDGER_SIGNED_OFF'",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(audit_count, 1);
    }

    #[tokio::test]
    async fn a_day_can_only_be_signed_off_once() {
        let (_directory, database, _medicine_id) = configured_database().await;
        let pharmacists = database.pharmacists().await.unwrap();
        let date = database.business_date().await.unwrap();
        let actor = actor_id(&database).await;
        database
            .sign_daily_ledger(date, &pharmacists[0].id, SignatureMethod::Printed, &actor)
            .await
            .unwrap();

        let second = database
            .sign_daily_ledger(date, &pharmacists[0].id, SignatureMethod::Printed, &actor)
            .await;

        assert!(matches!(second, Err(StorageError::AlreadySignedOff)));
    }

    #[tokio::test]
    async fn an_unknown_pharmacist_cannot_sign() {
        let (_directory, database, _medicine_id) = configured_database().await;
        let date = database.business_date().await.unwrap();
        let actor = actor_id(&database).await;

        let result = database
            .sign_daily_ledger(
                date,
                "missing-pharmacist",
                SignatureMethod::Electronic,
                &actor,
            )
            .await;

        assert!(matches!(result, Err(StorageError::PharmacistNotFound)));
    }
}
