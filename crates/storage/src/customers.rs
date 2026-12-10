//! Customer master, credit (udhaar) ledger, and account statements.

use dzybills_domain::{
    CustomerDraft, CustomerError, CustomerKind, CustomerLedgerEntry, CustomerLedgerKind,
    CustomerRecord, CustomerStatement, Money, Permission,
};
use sqlx::{Row, Sqlite};
use uuid::Uuid;

use super::{BranchContext, Database, StorageError, current_timestamp};

/// The maximum number of ledger entries returned in one statement page.
const STATEMENT_PAGE: i64 = 100;

impl Database {
    /// Creates a customer and returns its identity.
    ///
    /// # Errors
    ///
    /// Returns [`CustomerError`] for an invalid draft,
    /// [`StorageError::NotConfigured`] before onboarding, or a database error.
    pub async fn create_customer(&self, draft: &CustomerDraft) -> Result<String, StorageError> {
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO customers
                (id, tenant_id, branch_id, name, phone, address, gstin, account_type,
                 trade_discount_bp, credit_limit_paise, minimum_order_paise, is_active,
                 created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.name.trim())
        .bind(draft.phone.trim())
        .bind(
            draft
                .address
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty()),
        )
        .bind(
            draft
                .gstin
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty()),
        )
        .bind(draft.kind.code())
        .bind(i64::from(draft.trade_discount_bp))
        .bind(draft.credit_limit.map(Money::paise))
        .bind(draft.minimum_order.map(Money::paise))
        .bind(i64::from(draft.is_active))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    /// Updates a customer's name, phone, address, GSTIN, and active flag.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CustomerNotFound`] for an unknown identity,
    /// [`CustomerError`] for an invalid draft, or a database error.
    pub async fn update_customer(
        &self,
        customer_id: &str,
        draft: &CustomerDraft,
    ) -> Result<(), StorageError> {
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let updated = sqlx::query(
            "UPDATE customers
             SET name = ?, phone = ?, address = ?, gstin = ?, account_type = ?,
                 trade_discount_bp = ?, credit_limit_paise = ?, minimum_order_paise = ?,
                 is_active = ?, updated_at = ?
             WHERE id = ? AND branch_id = ?",
        )
        .bind(draft.name.trim())
        .bind(draft.phone.trim())
        .bind(
            draft
                .address
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty()),
        )
        .bind(
            draft
                .gstin
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty()),
        )
        .bind(draft.kind.code())
        .bind(i64::from(draft.trade_discount_bp))
        .bind(draft.credit_limit.map(Money::paise))
        .bind(draft.minimum_order.map(Money::paise))
        .bind(i64::from(draft.is_active))
        .bind(now)
        .bind(customer_id)
        .bind(&context.branch_id)
        .execute(&self.pool)
        .await?;
        if updated.rows_affected() == 0 {
            return Err(StorageError::CustomerNotFound);
        }
        Ok(())
    }

    /// Lists active or all customers in the active branch, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database error.
    pub async fn customers(
        &self,
        include_inactive: bool,
    ) -> Result<Vec<CustomerRecord>, StorageError> {
        let context = self.branch_context().await?;
        let active_filter = if include_inactive {
            ""
        } else {
            " AND is_active = 1"
        };
        let sql = format!(
            "SELECT id, name, phone, address, gstin, account_type, trade_discount_bp, credit_limit_paise, minimum_order_paise, is_active, created_at
             FROM customers
             WHERE branch_id = ?{active_filter}
             ORDER BY name, id"
        );
        let rows = sqlx::query(&sql)
            .bind(&context.branch_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(map_customer).collect()
    }

    /// Finds one customer by identity in the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database error.
    pub async fn customer(
        &self,
        customer_id: &str,
    ) -> Result<Option<CustomerRecord>, StorageError> {
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT id, name, phone, address, gstin, account_type, trade_discount_bp, credit_limit_paise, minimum_order_paise, is_active, created_at
             FROM customers
             WHERE id = ? AND branch_id = ?",
        )
        .bind(customer_id)
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| map_customer(&row)).transpose()
    }

    /// Finds customers by name or phone substring, newest first.
    ///
    /// Empty or whitespace queries return all active customers so a billing
    /// pick list can show them before any keystroke.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database error.
    pub async fn search_customers(
        &self,
        query: &str,
        limit: i64,
    ) -> Result<Vec<CustomerRecord>, StorageError> {
        let context = self.branch_context().await?;
        let limit = limit.clamp(1, 100);
        let needle = format!("%{}%", query.trim());
        let rows = sqlx::query(
            "SELECT id, name, phone, address, gstin, account_type, trade_discount_bp, credit_limit_paise, minimum_order_paise, is_active, created_at
             FROM customers
             WHERE branch_id = ? AND is_active = 1
               AND (name LIKE ? OR phone LIKE ?)
             ORDER BY name, id
             LIMIT ?",
        )
        .bind(&context.branch_id)
        .bind(&needle)
        .bind(&needle)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(map_customer).collect()
    }

    /// Records a customer payment, reducing the outstanding balance.
    ///
    /// Requires the `Bill` permission for an explicit actor; a trusted system
    /// caller passes `None`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::PermissionDenied`] without `Bill` or `ManageInventory`,
    /// [`CustomerError::InvalidPayment`] for a non-positive amount, or a database error.
    pub async fn record_customer_payment(
        &self,
        customer_id: &str,
        amount: Money,
        note: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        if amount.paise() <= 0 {
            return Err(CustomerError::InvalidPayment.into());
        }
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        self.assert_customer_exists(&mut transaction, &context, customer_id)
            .await?;
        sqlx::query(
            "INSERT INTO customer_ledger_entries
                (id, tenant_id, branch_id, customer_id, kind, amount_paise,
                 invoice_id, note, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, 'payment', ?, NULL, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(customer_id)
        .bind(amount.paise())
        .bind(note.map(str::trim).filter(|value| !value.is_empty()))
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Reads a customer's outstanding balance and newest ledger entries.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database error.
    pub async fn customer_statement(
        &self,
        customer_id: &str,
    ) -> Result<CustomerStatement, StorageError> {
        self.customer_statement_page(customer_id, 0).await
    }

    /// Reads one page of a customer's ledger, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database error.
    pub async fn customer_statement_page(
        &self,
        customer_id: &str,
        page: u32,
    ) -> Result<CustomerStatement, StorageError> {
        let context = self.branch_context().await?;
        let Some(customer) = self.customer(customer_id).await? else {
            return Err(StorageError::CustomerNotFound);
        };

        let outstanding: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(CASE
                    WHEN kind = 'credit_purchase' THEN amount_paise
                    ELSE -amount_paise END), 0)
             FROM customer_ledger_entries
             WHERE customer_id = ? AND branch_id = ?",
        )
        .bind(customer_id)
        .bind(&context.branch_id)
        .fetch_one(&self.pool)
        .await?;

        let total_entries: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM customer_ledger_entries
             WHERE customer_id = ? AND branch_id = ?",
        )
        .bind(customer_id)
        .bind(&context.branch_id)
        .fetch_one(&self.pool)
        .await?;

        let rows = sqlx::query(
            "SELECT e.id, e.kind, e.amount_paise, i.invoice_number, e.note, e.created_at
             FROM customer_ledger_entries e
             LEFT JOIN invoices i ON i.id = e.invoice_id
             WHERE e.customer_id = ? AND e.branch_id = ?
             ORDER BY e.created_at DESC, e.id DESC
             LIMIT ? OFFSET ?",
        )
        .bind(customer_id)
        .bind(&context.branch_id)
        .bind(STATEMENT_PAGE)
        .bind(i64::from(page).saturating_mul(STATEMENT_PAGE))
        .fetch_all(&self.pool)
        .await?;

        let entries = rows
            .iter()
            .map(map_ledger_entry)
            .collect::<Result<Vec<_>, StorageError>>()?;

        let page_size = u32::try_from(STATEMENT_PAGE).unwrap_or(100);
        let has_more = i64::from(page)
            .saturating_add(1)
            .saturating_mul(STATEMENT_PAGE)
            < total_entries;
        Ok(CustomerStatement {
            customer,
            outstanding: Money::from_paise(outstanding),
            entries,
            total_entries,
            page,
            page_size,
            has_more,
        })
    }

    /// Reads every customer's outstanding balance, newest activity first.
    ///
    /// Returns zero-balance customers only when `include_zero` is true.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database error.
    pub async fn customer_outstandings(
        &self,
        include_zero: bool,
    ) -> Result<Vec<CustomerOutstanding>, StorageError> {
        let context = self.branch_context().await?;
        let zero_filter = if include_zero {
            ""
        } else {
            " HAVING outstanding <> 0"
        };
        let sql = format!(
            "SELECT c.id, c.name, c.phone, c.account_type, c.trade_discount_bp,
                    c.credit_limit_paise,
                    COALESCE(SUM(CASE WHEN e.kind = 'credit_purchase' THEN e.amount_paise
                                      ELSE -e.amount_paise END), 0) AS outstanding,
                    MAX(e.created_at) AS last_activity
             FROM customers c
             LEFT JOIN customer_ledger_entries e ON e.customer_id = c.id
             WHERE c.branch_id = ? AND c.is_active = 1
             GROUP BY c.id, c.name, c.phone, c.account_type, c.trade_discount_bp,
                      c.credit_limit_paise{zero_filter}
             ORDER BY last_activity DESC, c.name, c.id"
        );
        let rows = sqlx::query(&sql)
            .bind(&context.branch_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| {
                Ok(CustomerOutstanding {
                    customer_id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    phone: row.try_get("phone")?,
                    outstanding: Money::from_paise(row.try_get("outstanding")?),
                    last_activity: row.try_get("last_activity")?,
                    kind: CustomerKind::from_code(
                        row.try_get::<String, _>("account_type")?.as_str(),
                    )
                    .unwrap_or(CustomerKind::Retail),
                    trade_discount_bp: u16::try_from(row.try_get::<i64, _>("trade_discount_bp")?)
                        .map_err(|_| StorageError::InventoryInconsistent)?,
                    credit_limit: row
                        .try_get::<Option<i64>, _>("credit_limit_paise")?
                        .map(Money::from_paise),
                })
            })
            .collect()
    }

    async fn assert_customer_exists(
        &self,
        transaction: &mut sqlx::Transaction<'_, Sqlite>,
        context: &BranchContext,
        customer_id: &str,
    ) -> Result<(), StorageError> {
        let found: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM customers WHERE id = ? AND branch_id = ?")
                .bind(customer_id)
                .bind(&context.branch_id)
                .fetch_optional(&mut **transaction)
                .await?;
        if found.is_none() {
            return Err(StorageError::CustomerNotFound);
        }
        Ok(())
    }
}

/// One customer's total outstanding and last activity, for a list view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerOutstanding {
    /// The customer identity.
    pub customer_id: String,
    /// The customer name.
    pub name: String,
    /// The phone, empty when not supplied.
    pub phone: String,
    /// The outstanding balance in paise; positive means the customer owes.
    pub outstanding: Money,
    /// The newest ledger activity in Unix seconds, or `None` for a fresh account.
    pub last_activity: Option<i64>,
    /// Retail or wholesale account.
    pub kind: CustomerKind,
    /// Trade discount in basis points.
    pub trade_discount_bp: u16,
    /// Optional credit limit.
    pub credit_limit: Option<Money>,
}

fn map_customer(row: &sqlx::sqlite::SqliteRow) -> Result<CustomerRecord, StorageError> {
    Ok(CustomerRecord {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        phone: row.try_get("phone")?,
        address: row.try_get("address")?,
        gstin: row.try_get("gstin")?,
        kind: CustomerKind::from_code(row.try_get::<String, _>("account_type")?.as_str())
            .unwrap_or(CustomerKind::Retail),
        trade_discount_bp: u16::try_from(row.try_get::<i64, _>("trade_discount_bp")?)
            .map_err(|_| StorageError::InventoryInconsistent)?,
        credit_limit: row
            .try_get::<Option<i64>, _>("credit_limit_paise")?
            .map(Money::from_paise),
        minimum_order: row
            .try_get::<Option<i64>, _>("minimum_order_paise")?
            .map(Money::from_paise),
        is_active: row.try_get::<i64, _>("is_active")? == 1,
        created_at: row.try_get("created_at")?,
    })
}

fn map_ledger_entry(row: &sqlx::sqlite::SqliteRow) -> Result<CustomerLedgerEntry, StorageError> {
    let kind_code: String = row.try_get("kind")?;
    let kind =
        CustomerLedgerKind::from_code(&kind_code).ok_or(StorageError::InventoryInconsistent)?;
    let amount = Money::from_paise(row.try_get("amount_paise")?);
    Ok(CustomerLedgerEntry {
        id: row.try_get("id")?,
        kind,
        amount,
        invoice_number: row.try_get("invoice_number")?,
        note: row.try_get("note")?,
        created_at: row.try_get("created_at")?,
        signed_effect: kind.signed(amount.paise()),
    })
}

/// Writes the ledger row for one credit-mode invoice inside the caller's
/// transaction, so the ledger and the invoice share one atomic commit.
pub(crate) async fn write_credit_purchase_entry(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    invoice_id: &str,
    customer_id: &str,
    total: Money,
    now: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO customer_ledger_entries
            (id, tenant_id, branch_id, customer_id, kind, amount_paise,
             invoice_id, note, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, 'credit_purchase', ?, ?, NULL, NULL, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(customer_id)
    .bind(total.paise())
    .bind(invoice_id)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, CustomerDraft, CustomerError, CustomerLedgerKind, DrugSchedule, InvoiceDraft,
        MedicineDraft, Money, PackConfiguration, PaymentMode, SaleLineDraft, StockReceipt,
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

    fn receipt(units: i64) -> StockReceipt {
        StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units,
            cost_per_unit: Money::from_paise(12_500),
            mrp_per_unit: Money::from_paise(20_000),
        }
    }

    fn credit_bill(medicine_id: &str, units: i64, customer_id: &str) -> InvoiceDraft {
        InvoiceDraft {
            customer_id: Some(customer_id.to_owned()),
            customer_name: Some("Arun Kumar".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Credit,
            lines: vec![SaleLineDraft::new(medicine_id, units)],
        }
    }

    async fn configured_database() -> (tempfile::TempDir, Database, String, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        let medicine_id = database.create_medicine(&medicine_draft()).await.unwrap();
        database
            .receive_stock(&medicine_id, &receipt(40), None)
            .await
            .unwrap();
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Arun Kumar".to_owned(),
                phone: "9876543210".to_owned(),
                address: Some("12 Anna Salai, Chennai".to_owned()),
                gstin: None,
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        (directory, database, medicine_id, customer_id)
    }

    #[tokio::test]
    async fn customer_master_is_created_and_updated() {
        let (_directory, database, _medicine_id, _customer_id) = configured_database().await;

        let customers = database.customers(true).await.unwrap();
        assert_eq!(customers.len(), 1);
        assert_eq!(customers[0].name, "Arun Kumar");
        assert_eq!(customers[0].phone, "9876543210");

        let updated = database
            .update_customer(
                &customers[0].id,
                &CustomerDraft {
                    name: "Arun K".to_owned(),
                    phone: String::new(),
                    address: None,
                    gstin: Some("33ABCDE1234F1Z5".to_owned()),
                    kind: dzybills_domain::CustomerKind::Retail,
                    trade_discount_bp: 0,
                    credit_limit: None,
                    minimum_order: None,
                    is_active: false,
                },
            )
            .await;
        assert!(updated.is_ok(), "update failed: {updated:?}");

        // Deactivated customers stay out of the default (active-only) list but
        // remain readable when inactive accounts are requested.
        assert!(database.customers(false).await.unwrap().is_empty());
        let after = database.customers(true).await.unwrap();
        assert_eq!(after[0].name, "Arun K");
        assert_eq!(after[0].phone, "");
        assert!(!after[0].is_active);
    }

    #[tokio::test]
    async fn customer_rejects_invalid_phone_and_gstin() {
        let (_directory, database, _medicine_id, _customer_id) = configured_database().await;

        let bad_phone = database
            .create_customer(&CustomerDraft {
                name: "Test".to_owned(),
                phone: "12345".to_owned(),
                address: None,
                gstin: None,
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await;
        assert!(matches!(
            bad_phone,
            Err(StorageError::Customer(CustomerError::InvalidPhone))
        ));

        let bad_gstin = database
            .create_customer(&CustomerDraft {
                name: "Test".to_owned(),
                phone: String::new(),
                address: None,
                gstin: Some("SHORT".to_owned()),
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await;
        assert!(matches!(
            bad_gstin,
            Err(StorageError::Customer(CustomerError::InvalidGstin))
        ));
    }

    #[tokio::test]
    async fn customer_search_finds_by_name_and_phone() {
        let (_directory, database, _medicine_id, _customer_id) = configured_database().await;

        database
            .create_customer(&CustomerDraft {
                name: "Bala Murugan".to_owned(),
                phone: "9123456780".to_owned(),
                address: None,
                gstin: None,
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();

        let by_name = database.search_customers("Bala", 10).await.unwrap();
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].name, "Bala Murugan");

        let by_phone = database.search_customers("9123", 10).await.unwrap();
        assert_eq!(by_phone.len(), 1);
        assert_eq!(by_phone[0].phone, "9123456780");

        let all = database.search_customers("", 10).await.unwrap();
        assert_eq!(all.len(), 2);
    }

    #[tokio::test]
    async fn statements_page_at_one_hundred_entries() {
        let (_directory, database, _medicine_id, customer_id) = configured_database().await;
        for _ in 0..105 {
            database
                .record_customer_payment(
                    &customer_id,
                    Money::from_paise(100),
                    Some("page test"),
                    None,
                )
                .await
                .unwrap();
        }
        let first = database
            .customer_statement_page(&customer_id, 0)
            .await
            .unwrap();
        assert_eq!(first.entries.len(), 100);
        assert_eq!(first.total_entries, 105);
        assert!(first.has_more);
        let second = database
            .customer_statement_page(&customer_id, 1)
            .await
            .unwrap();
        assert_eq!(second.entries.len(), 5);
        assert!(!second.has_more);
        assert_eq!(second.page, 1);
    }

    #[tokio::test]
    async fn credit_invoice_creates_ledger_entry_and_outstanding() {
        let (_directory, database, medicine_id, customer_id) = configured_database().await;

        let bill = credit_bill(&medicine_id, 2, &customer_id);
        let invoice = database.create_invoice(&bill, None).await.unwrap();

        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.customer.id, customer_id);
        assert_eq!(statement.entries.len(), 1);
        assert_eq!(
            statement.entries[0].kind,
            CustomerLedgerKind::CreditPurchase
        );
        assert_eq!(
            statement.entries[0].invoice_number.as_deref(),
            Some(invoice.invoice.invoice_number.as_str())
        );
        // 2 units at ₹200 MRP = ₹400
        assert_eq!(statement.outstanding, Money::from_paise(40_000));
        assert_eq!(statement.total_entries, 1);

        let outstandings = database.customer_outstandings(false).await.unwrap();
        assert_eq!(outstandings.len(), 1);
        assert_eq!(outstandings[0].customer_id, customer_id);
        assert_eq!(outstandings[0].outstanding, Money::from_paise(40_000));
    }

    #[tokio::test]
    async fn payment_reduces_the_outstanding_balance() {
        let (_directory, database, medicine_id, customer_id) = configured_database().await;

        let bill = credit_bill(&medicine_id, 2, &customer_id);
        database.create_invoice(&bill, None).await.unwrap();

        database
            .record_customer_payment(
                &customer_id,
                Money::from_paise(25_000),
                Some("partial"),
                None,
            )
            .await
            .unwrap();

        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.entries.len(), 2);
        assert_eq!(statement.outstanding, Money::from_paise(15_000));

        // Full payment clears the balance.
        database
            .record_customer_payment(&customer_id, Money::from_paise(15_000), None, None)
            .await
            .unwrap();

        let cleared = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(cleared.outstanding, Money::ZERO);

        // Zero-balance customers are excluded by default.
        let outstandings = database.customer_outstandings(false).await.unwrap();
        assert_eq!(outstandings.len(), 0);
        let all = database.customer_outstandings(true).await.unwrap();
        assert_eq!(all.len(), 1);
    }

    #[tokio::test]
    async fn zero_amount_payment_is_rejected() {
        let (_directory, database, _medicine_id, customer_id) = configured_database().await;

        let result = database
            .record_customer_payment(&customer_id, Money::ZERO, None, None)
            .await;
        assert!(matches!(
            result,
            Err(StorageError::Customer(CustomerError::InvalidPayment))
        ));
    }

    #[tokio::test]
    async fn statement_for_unknown_customer_returns_not_found() {
        let (_directory, database, _medicine_id, _customer_id) = configured_database().await;

        let result = database.customer_statement("missing-id").await;
        assert!(
            matches!(result, Err(StorageError::CustomerNotFound)),
            "expected CustomerNotFound, got {result:?}"
        );
    }

    #[tokio::test]
    async fn cash_invoice_does_not_create_ledger_entry() {
        let (_directory, database, medicine_id, customer_id) = configured_database().await;

        let mut bill = credit_bill(&medicine_id, 1, &customer_id);
        bill.payment_mode = PaymentMode::Cash;
        database.create_invoice(&bill, None).await.unwrap();

        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.entries.len(), 0);
        assert_eq!(statement.outstanding, Money::ZERO);
    }

    #[tokio::test]
    async fn credit_invoice_without_a_customer_posts_no_ledger_entry() {
        let (_directory, database, medicine_id, customer_id) = configured_database().await;

        // Legacy behavior: a credit bill with no customer keeps working but
        // creates no account balance. The desktop blocks this case; storage
        // stays permissive so older callers and fixtures keep their result.
        let mut bill = credit_bill(&medicine_id, 1, &customer_id);
        bill.customer_id = None;
        database.create_invoice(&bill, None).await.unwrap();

        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.entries.len(), 0);
        assert_eq!(statement.outstanding, Money::ZERO);
    }
}
