//! Shortbook: medicines below their reorder level, and purchase orders
//! generated from that list grouped by each medicine's last supplier.

use std::collections::BTreeMap;

use dzybills_domain::{Money, Permission, PurchaseOrderDraft, PurchaseOrderLineDraft};
use sqlx::Row;

use super::{Database, StorageError};

/// One medicine below its reorder level, with a suggested order quantity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortbookItem {
    /// The medicine identity.
    pub medicine_id: String,
    /// The brand or label name.
    pub name: String,
    /// The generic or salt name.
    pub generic_name: Option<String>,
    /// The manufacturer shown on the pack.
    pub manufacturer: Option<String>,
    /// The strength such as `500 mg`.
    pub strength: Option<String>,
    /// The dosage form such as `Tablet`.
    pub dosage_form: String,
    /// Unhexpired units on hand.
    pub units_on_hand: i64,
    /// The reorder trigger level.
    pub reorder_level_units: i64,
    /// Paid units sold in the last 30 days.
    pub sold_last_30d: i64,
    /// Suggested quantity: the larger of the top-up to the reorder level
    /// and the last 30 days of sales.
    pub suggested_units: i64,
    /// Supplier from the medicine's most recent purchase bill, when any.
    pub last_supplier_id: Option<String>,
    /// Name of that supplier.
    pub last_supplier_name: Option<String>,
    /// Unit cost on that purchase bill.
    pub last_unit_cost: Option<Money>,
    /// Earliest expiry among batches still on hand.
    pub nearest_expiry: Option<String>,
}

/// One purchase order created from the shortbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortbookCreatedOrder {
    /// The supplier identity.
    pub supplier_id: String,
    /// The supplier trading name.
    pub supplier_name: String,
    /// The purchase order number.
    pub order_number: String,
    /// Lines on the order.
    pub line_count: i64,
}

/// The outcome of creating purchase orders from the shortbook.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShortbookOrderOutcome {
    /// Orders created, one per supplier.
    pub created: Vec<ShortbookCreatedOrder>,
    /// Medicine names skipped because they have no purchase history.
    pub skipped_no_supplier: Vec<String>,
    /// Per-supplier creation failures, with the supplier name.
    pub failures: Vec<String>,
}

impl Database {
    /// Lists active medicines stocked below their reorder level.
    ///
    /// Only medicines with a configured reorder level (> 0) and fewer
    /// unexpired units on hand than that level are listed, biggest
    /// shortfall first. Requires `Purchase`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without purchase permission or a
    /// database error.
    pub async fn shortbook(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<ShortbookItem>, StorageError> {
        self.require_permission(actor_user_id, Permission::Purchase)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "WITH last_purchase AS (
                 SELECT pbl.medicine_id, pb.supplier_id, pbl.unit_cost_paise,
                        ROW_NUMBER() OVER (
                            PARTITION BY pbl.medicine_id
                            ORDER BY pb.created_at DESC, pb.id DESC
                        ) AS rn
                 FROM purchase_bill_lines pbl
                 JOIN purchase_bills pb ON pb.id = pbl.purchase_bill_id
                 WHERE pb.branch_id = ?1
             )
             SELECT m.id, m.name, m.generic_name, m.manufacturer, m.strength,
                    m.dosage_form, m.reorder_level_units,
                    COALESCE((SELECT SUM(b.units_on_hand) FROM batches b
                              WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                                AND b.expiry_date >= date('now', 'localtime')), 0) AS units_on_hand,
                    COALESCE((SELECT SUM(l.units - l.free_units) FROM invoice_lines l
                              JOIN invoices i ON i.id = l.invoice_id
                              WHERE l.medicine_id = m.id AND i.branch_id = m.branch_id
                                AND i.status = 'completed'
                                AND date(i.created_at, 'unixepoch', 'localtime')
                                    >= date('now', 'localtime', '-30 days')), 0) AS sold_last_30d,
                    (SELECT MIN(b.expiry_date) FROM batches b
                     WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                       AND b.units_on_hand > 0
                       AND b.expiry_date >= date('now', 'localtime')) AS nearest_expiry,
                    lp.supplier_id AS last_supplier_id,
                    s.name AS last_supplier_name,
                    lp.unit_cost_paise AS last_unit_cost_paise
             FROM medicines m
             LEFT JOIN last_purchase lp
                    ON lp.medicine_id = m.id AND lp.rn = 1
             LEFT JOIN suppliers s ON s.id = lp.supplier_id
             WHERE m.branch_id = ?1 AND m.is_active = 1
               AND m.reorder_level_units > 0
               AND COALESCE((SELECT SUM(b.units_on_hand) FROM batches b
                             WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                               AND b.expiry_date >= date('now', 'localtime')), 0)
                   < m.reorder_level_units
             ORDER BY (m.reorder_level_units
                        - COALESCE((SELECT SUM(b.units_on_hand) FROM batches b
                                    WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id
                                      AND b.expiry_date >= date('now', 'localtime')), 0)) DESC,
                      m.name COLLATE NOCASE, m.id",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                let units_on_hand: i64 = row.try_get("units_on_hand")?;
                let reorder_level_units: i64 = row.try_get("reorder_level_units")?;
                let sold_last_30d: i64 = row.try_get("sold_last_30d")?;
                let suggested_units = (reorder_level_units - units_on_hand).max(sold_last_30d);
                Ok(ShortbookItem {
                    medicine_id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    generic_name: row.try_get("generic_name")?,
                    manufacturer: row.try_get("manufacturer")?,
                    strength: row.try_get("strength")?,
                    dosage_form: row.try_get("dosage_form")?,
                    units_on_hand,
                    reorder_level_units,
                    sold_last_30d,
                    suggested_units,
                    last_supplier_id: row.try_get("last_supplier_id")?,
                    last_supplier_name: row.try_get("last_supplier_name")?,
                    last_unit_cost: row
                        .try_get::<Option<i64>, _>("last_unit_cost_paise")?
                        .map(Money::from_paise),
                    nearest_expiry: row.try_get("nearest_expiry")?,
                })
            })
            .collect()
    }

    /// Creates one purchase order per last-used supplier from the shortbook.
    ///
    /// Items without purchase history are reported as skipped; a failure
    /// for one supplier does not stop the others. Created orders are
    /// ordinary drafts for operator review. Requires `Purchase`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without purchase permission or a
    /// database error while reading the shortbook.
    pub async fn create_shortbook_orders(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<ShortbookOrderOutcome, StorageError> {
        self.require_permission(actor_user_id, Permission::Purchase)
            .await?;
        let items = self.shortbook(actor_user_id).await?;
        let mut by_supplier: BTreeMap<String, Vec<ShortbookItem>> = BTreeMap::new();
        let mut outcome = ShortbookOrderOutcome::default();
        for item in items {
            match item.last_supplier_id.clone() {
                Some(supplier_id) => by_supplier.entry(supplier_id).or_default().push(item),
                None => outcome.skipped_no_supplier.push(item.name),
            }
        }
        for (supplier_id, group) in by_supplier {
            let supplier_name = group
                .first()
                .and_then(|item| item.last_supplier_name.clone())
                .unwrap_or_else(|| "Supplier".to_owned());
            let draft = PurchaseOrderDraft {
                supplier_id: supplier_id.clone(),
                expected_on: None,
                notes: Some("Auto-created from shortbook".to_owned()),
                lines: group
                    .iter()
                    .map(|item| PurchaseOrderLineDraft {
                        medicine_id: item.medicine_id.clone(),
                        units: item.suggested_units,
                        unit_cost: item.last_unit_cost.unwrap_or(Money::ZERO),
                    })
                    .collect(),
            };
            match self.create_purchase_order(&draft, actor_user_id).await {
                Ok(order) => outcome.created.push(ShortbookCreatedOrder {
                    supplier_id,
                    supplier_name,
                    order_number: order.po_number,
                    line_count: i64::try_from(group.len()).unwrap_or(0),
                }),
                Err(error) => outcome.failures.push(format!("{supplier_name}: {error}")),
            }
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money, PackConfiguration,
        PaymentMode, PurchaseBillDraft, PurchaseBillLineDraft, Role, SaleLineDraft, StockReceipt,
        SupplierDraft, UserDraft,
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

    fn medicine(name: &str, reorder_level_units: i64) -> MedicineDraft {
        MedicineDraft {
            name: name.to_owned(),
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
            reorder_level_units,
            barcode: None,
        }
    }

    fn receipt(batch: &str, units: i64) -> StockReceipt {
        StockReceipt {
            batch_number: batch.to_owned(),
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

    async fn stock_and_sell(database: &Database, medicine_id: &str, supplier_id: &str) -> String {
        database
            .receive_stock(medicine_id, &receipt("B1", 20), None)
            .await
            .unwrap();
        let today = database.business_date().await.unwrap();
        database
            .post_purchase_bill(
                &PurchaseBillDraft {
                    supplier_id: supplier_id.to_owned(),
                    invoice_number: "PB-1".to_owned(),
                    invoice_date: today,
                    notes: None,
                    lines: vec![PurchaseBillLineDraft {
                        medicine_id: medicine_id.to_owned(),
                        units: 10,
                        free_units: 0,
                        unit_cost: Money::from_paise(150),
                        mrp: Money::from_paise(200),
                        batch_number: "B2".to_owned(),
                        expiry: BusinessDate::parse("2999-12-31").unwrap(),
                        gst_rate_percent: 12,
                        inter_state: false,
                    }],
                },
                None,
            )
            .await
            .unwrap();
        database
            .create_invoice(
                &InvoiceDraft {
                    tenders: Vec::new(),
                    customer_id: None,
                    customer_name: Some("Meena".to_owned()),
                    customer_phone: Some("9876543210".to_owned()),
                    patient_address: None,
                    doctor_name: None,
                    prescriber_registration_number: None,
                    prescription_number: None,
                    payment_mode: PaymentMode::Cash,
                    lines: vec![SaleLineDraft::new(medicine_id, 25)],
                },
                None,
            )
            .await
            .unwrap()
            .invoice
            .id
    }

    #[tokio::test]
    async fn shortbook_suggests_max_of_top_up_and_recent_sales() {
        let (_directory, database) = configured_database().await;
        let supplier_id = database
            .create_supplier(&SupplierDraft {
                name: "Chennai Pharma".to_owned(),
                phone: Some("9876543210".to_owned()),
                gstin: Some("33ABCDE1234F1Z5".to_owned()),
            })
            .await
            .unwrap();
        let low = database
            .create_medicine(&medicine("Low Item", 10))
            .await
            .unwrap();
        stock_and_sell(&database, &low, &supplier_id).await;
        let unconfigured = database
            .create_medicine(&medicine("No Level", 0))
            .await
            .unwrap();
        let stocked = database
            .create_medicine(&medicine("Well Stocked", 10))
            .await
            .unwrap();
        database
            .receive_stock(&stocked, &receipt("B1", 20), None)
            .await
            .unwrap();
        assert_ne!(unconfigured, low);

        let book = database.shortbook(None).await.unwrap();
        assert_eq!(book.len(), 1, "{book:?}");
        let item = &book[0];
        assert_eq!(item.medicine_id, low);
        assert_eq!(item.units_on_hand, 5);
        assert_eq!(item.reorder_level_units, 10);
        assert_eq!(item.sold_last_30d, 25);
        assert_eq!(item.suggested_units, 25);
        assert_eq!(item.last_supplier_id.as_deref(), Some(supplier_id.as_str()));
        assert_eq!(item.last_supplier_name.as_deref(), Some("Chennai Pharma"));
        assert_eq!(item.last_unit_cost, Some(Money::from_paise(150)));
    }

    #[tokio::test]
    async fn shortbook_orders_group_by_last_supplier_and_skip_historyless_items() {
        let (_directory, database) = configured_database().await;
        let supplier_id = database
            .create_supplier(&SupplierDraft {
                name: "Chennai Pharma".to_owned(),
                phone: Some("9876543210".to_owned()),
                gstin: Some("33ABCDE1234F1Z5".to_owned()),
            })
            .await
            .unwrap();
        let low = database
            .create_medicine(&medicine("Low Item", 10))
            .await
            .unwrap();
        stock_and_sell(&database, &low, &supplier_id).await;
        database
            .create_medicine(&medicine("No History", 5))
            .await
            .unwrap();

        let outcome = database.create_shortbook_orders(None).await.unwrap();
        assert_eq!(outcome.created.len(), 1);
        assert_eq!(outcome.created[0].supplier_id, supplier_id);
        assert_eq!(outcome.created[0].line_count, 1);
        assert!(!outcome.created[0].order_number.is_empty());
        assert_eq!(outcome.skipped_no_supplier, ["No History"]);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);

        let ordered: (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(l.units), 0), COALESCE(SUM(l.unit_cost_paise), 0)
             FROM purchase_order_lines l",
        )
        .fetch_one(database.pool())
        .await
        .unwrap();
        assert_eq!(ordered, (25, 150));
    }

    #[tokio::test]
    async fn shortbook_requires_purchase_permission() {
        let (_directory, database) = configured_database().await;
        let auditor = database
            .create_user(
                &UserDraft {
                    username: "auditor.short".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Auditor.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(matches!(
            database.shortbook(Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.create_shortbook_orders(Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
    }
}
