//! Branch-scoped dashboard aggregates.

use dzybills_domain::{
    BusinessDate, DashboardMedicine, DashboardSummary, Money, PaymentSplit, Permission,
    ReportFilter,
};
use sqlx::Row;

use super::{Database, StorageError};

impl Database {
    /// Loads real sales, return, purchase, and current-stock values for the active branch.
    ///
    /// Sales and returns use the local business date derived from their record timestamp.
    /// Purchase bills use their stored supplier invoice date. Inventory values are current
    /// branch state and are not restricted by the requested sales date range.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor without
    /// [`Permission::ViewReports`], a report validation error for a reversed date range,
    /// or a database error when an aggregate cannot be read.
    #[expect(
        clippy::too_many_lines,
        reason = "the dashboard intentionally returns independent real aggregates in one read API"
    )]
    pub async fn dashboard_summary(
        &self,
        from: BusinessDate,
        to: BusinessDate,
        actor_user_id: Option<&str>,
    ) -> Result<DashboardSummary, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        ReportFilter {
            from,
            to,
            branch_id: None,
        }
        .validate()?;

        let context = self.branch_context().await?;
        let from = from.to_iso();
        let to = to.to_iso();

        let sales = sqlx::query(
            "SELECT COUNT(*) AS bill_count,
                    COALESCE(SUM(i.total_paise - i.round_off_paise), 0) AS sales_net,
                    COALESCE(SUM(i.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(i.cgst_paise), 0) AS cgst,
                    COALESCE(SUM(i.sgst_paise), 0) AS sgst,
                    COALESCE(SUM(i.round_off_paise), 0) AS round_off,
                    COALESCE(SUM(i.total_paise - i.round_off_paise + i.discount_paise + i.loyalty_discount_paise), 0) AS gross,
                    COALESCE(SUM(i.discount_paise + i.loyalty_discount_paise), 0) AS discount_total,
                    COALESCE(SUM(CASE WHEN i.payment_mode = 'cash' THEN i.total_paise ELSE 0 END), 0) AS cash,
                    COALESCE(SUM(CASE WHEN i.payment_mode = 'upi' THEN i.total_paise ELSE 0 END), 0) AS upi,
                    COALESCE(SUM(CASE WHEN i.payment_mode = 'card' THEN i.total_paise ELSE 0 END), 0) AS card,
                    COALESCE(SUM(CASE WHEN i.payment_mode = 'credit' THEN i.total_paise ELSE 0 END), 0) AS credit
             FROM invoices i
             JOIN branches b ON b.id = i.branch_id AND b.tenant_id = i.tenant_id
             WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_one(&self.pool)
        .await?;

        let bill_count: i64 = sales.try_get("bill_count")?;
        let sales_net = money_column(&sales, "sales_net")?;
        let average_bill = if bill_count == 0 {
            Money::ZERO
        } else {
            Money::from_paise(sales_net.paise() / bill_count)
        };

        let items_sold: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(l.units), 0)
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             JOIN branches b ON b.id = i.branch_id AND b.tenant_id = i.tenant_id
             WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_one(&self.pool)
        .await?;

        let returns = sqlx::query(
            "SELECT COUNT(*) AS returns_count,
                    COALESCE(SUM(sr.total_paise), 0) AS returns_total
             FROM sales_returns sr
             JOIN branches b ON b.id = sr.branch_id AND b.tenant_id = sr.tenant_id
             WHERE sr.tenant_id = ? AND sr.branch_id = ?
               AND date(sr.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_one(&self.pool)
        .await?;

        let purchases = sqlx::query(
            "SELECT COUNT(*) AS purchases_count,
                    COALESCE(SUM(pb.grand_total_paise), 0) AS purchases_total
             FROM purchase_bills pb
             JOIN branches b ON b.id = pb.branch_id AND b.tenant_id = pb.tenant_id
             WHERE pb.tenant_id = ? AND pb.branch_id = ?
               AND pb.invoice_date BETWEEN ? AND ?",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_one(&self.pool)
        .await?;

        let stock = sqlx::query(
            "SELECT COALESCE(SUM(b.units_on_hand), 0) AS units_on_hand,
                    COALESCE(SUM(b.units_on_hand * b.cost_per_unit_paise), 0) AS value_at_cost,
                    COALESCE(SUM(b.units_on_hand * b.mrp_per_unit_paise), 0) AS value_at_mrp,
                    COALESCE(SUM(CASE WHEN b.expiry_date >= date('now', 'localtime')
                                           AND b.expiry_date <= date('now', 'localtime', '+30 days')
                                      THEN b.units_on_hand ELSE 0 END), 0) AS near_expiry_units,
                    COALESCE(SUM(CASE WHEN b.expiry_date < date('now', 'localtime')
                                      THEN b.units_on_hand ELSE 0 END), 0) AS expired_units
             FROM batches b
             JOIN branches br ON br.id = b.branch_id AND br.tenant_id = ?
             WHERE b.branch_id = ?",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .fetch_one(&self.pool)
        .await?;

        let out_of_stock_medicine_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)
             FROM (
                 SELECT m.id
                 FROM medicines m
                 LEFT JOIN batches b ON b.medicine_id = m.id AND b.branch_id = m.branch_id
                 WHERE m.tenant_id = ? AND m.branch_id = ? AND m.is_active = 1
                 GROUP BY m.id
                 HAVING COALESCE(SUM(b.units_on_hand), 0) = 0
             )",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .fetch_one(&self.pool)
        .await?;

        let top_rows = sqlx::query(
            "SELECT l.medicine_name, SUM(l.units) AS units,
                    SUM(l.line_total_paise) AS amount
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             JOIN branches b ON b.id = i.branch_id AND b.tenant_id = i.tenant_id
             WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
             GROUP BY l.medicine_id, l.medicine_name
             ORDER BY amount DESC, units DESC, l.medicine_name COLLATE NOCASE, l.medicine_name
             LIMIT 5",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_all(&self.pool)
        .await?;
        let top_medicines = top_rows
            .iter()
            .map(|row| {
                Ok(DashboardMedicine {
                    name: row.try_get("medicine_name")?,
                    units: row.try_get("units")?,
                    amount: money_column(row, "amount")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?;

        Ok(DashboardSummary {
            sales_net,
            taxable: money_column(&sales, "taxable")?,
            cgst: money_column(&sales, "cgst")?,
            sgst: money_column(&sales, "sgst")?,
            round_off: money_column(&sales, "round_off")?,
            gross: money_column(&sales, "gross")?,
            discount_total: money_column(&sales, "discount_total")?,
            bill_count,
            items_sold,
            average_bill,
            payment_split: PaymentSplit {
                cash: money_column(&sales, "cash")?,
                upi: money_column(&sales, "upi")?,
                card: money_column(&sales, "card")?,
                credit: money_column(&sales, "credit")?,
            },
            returns_total: money_column(&returns, "returns_total")?,
            returns_count: returns.try_get("returns_count")?,
            purchases_total: money_column(&purchases, "purchases_total")?,
            purchases_count: purchases.try_get("purchases_count")?,
            stock_units_on_hand: stock.try_get("units_on_hand")?,
            stock_value_at_cost: money_column(&stock, "value_at_cost")?,
            stock_value_at_mrp: money_column(&stock, "value_at_mrp")?,
            out_of_stock_medicine_count,
            near_expiry_units: stock.try_get("near_expiry_units")?,
            expired_units: stock.try_get("expired_units")?,
            top_medicines,
        })
    }
}

fn money_column(row: &sqlx::sqlite::SqliteRow, name: &str) -> Result<Money, sqlx::Error> {
    Ok(Money::from_paise(row.try_get(name)?))
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BranchDraft, BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money,
        PackConfiguration, PaymentMode, Permission, PurchaseBillDraft, PurchaseBillLineDraft, Role,
        SaleLineDraft, StockReceipt, SupplierDraft, UserDraft,
    };

    use super::Database;
    use crate::{CompletedInvoice, OnboardingDraft, StorageError};

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Dashboard Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Pharmacist".to_owned(),
            pharmacist_registration_number: "TN-1".to_owned(),
            invoice_prefix: "D".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn medicine(name: &str) -> MedicineDraft {
        MedicineDraft {
            name: name.to_owned(),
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
            reorder_level_units: 0,
            barcode: None,
        }
    }

    async fn database() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::connect(directory.path().join("dashboard.sqlite"))
            .await
            .unwrap();
        db.onboard(&onboarding()).await.unwrap();
        (directory, db)
    }

    async fn receive(
        db: &Database,
        medicine_id: &str,
        batch: &str,
        units: i64,
        expiry: BusinessDate,
    ) {
        db.receive_stock(
            medicine_id,
            &StockReceipt {
                batch_number: batch.to_owned(),
                expiry,
                units,
                cost_per_unit: Money::from_paise(100),
                mrp_per_unit: Money::from_paise(20_000),
            },
            None,
        )
        .await
        .unwrap();
    }

    async fn sell(
        db: &Database,
        medicine_id: &str,
        units: i64,
        payment_mode: PaymentMode,
        discount_bp: u16,
    ) -> CompletedInvoice {
        db.create_invoice(
            &InvoiceDraft {
                tenders: Vec::new(),
                customer_id: None,
                customer_name: None,
                customer_phone: None,
                patient_address: None,
                doctor_name: None,
                prescriber_registration_number: None,
                prescription_number: None,
                payment_mode,
                lines: vec![SaleLineDraft {
                    medicine_id: medicine_id.to_owned(),
                    units,
                    discount_bp,
                }],
            },
            None,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn empty_branch_dashboard_has_real_zero_values() {
        let (_directory, db) = database().await;
        let today = db.business_date().await.unwrap();
        let summary = db.dashboard_summary(today, today, None).await.unwrap();

        assert_eq!(summary.sales_net, Money::ZERO);
        assert_eq!(summary.bill_count, 0);
        assert_eq!(summary.average_bill, Money::ZERO);
        assert_eq!(
            summary.payment_split,
            dzybills_domain::PaymentSplit::default()
        );
        assert_eq!(summary.returns_count, 0);
        assert_eq!(summary.purchases_count, 0);
        assert_eq!(summary.stock_units_on_hand, 0);
        assert_eq!(summary.out_of_stock_medicine_count, 0);
        assert!(summary.top_medicines.is_empty());
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "this fixture exercises discounts, all payment modes, returns, purchases, stock, and top-five ordering"
    )]
    async fn dashboard_aggregates_discounts_returns_purchases_stock_and_top_medicines() {
        let (_directory, db) = database().await;
        let today = db.business_date().await.unwrap();
        let tomorrow = BusinessDate::parse(
            &sqlx::query_scalar::<_, String>("SELECT date('now', 'localtime', '+1 day')")
                .fetch_one(db.pool())
                .await
                .unwrap(),
        )
        .unwrap();
        let alpha = db.create_medicine(&medicine("Alpha")).await.unwrap();
        let beta = db.create_medicine(&medicine("Beta")).await.unwrap();
        let gamma = db.create_medicine(&medicine("Gamma")).await.unwrap();
        let delta = db.create_medicine(&medicine("Delta")).await.unwrap();
        let epsilon = db.create_medicine(&medicine("Epsilon")).await.unwrap();
        let zeta = db.create_medicine(&medicine("Zeta")).await.unwrap();
        let empty = db.create_medicine(&medicine("No Stock")).await.unwrap();
        receive(
            &db,
            &alpha,
            "A-1",
            10,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        receive(
            &db,
            &beta,
            "B-1",
            10,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        receive(
            &db,
            &gamma,
            "G-1",
            10,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        receive(
            &db,
            &delta,
            "D-1",
            1,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        receive(
            &db,
            &epsilon,
            "E-1",
            1,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        receive(
            &db,
            &zeta,
            "Z-1",
            1,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        receive(&db, &alpha, "A-NEAR", 5, tomorrow).await;
        sqlx::query(
            "INSERT INTO batches
                 (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
                  units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise,
                  created_at, updated_at)
             VALUES ('expired-dashboard', ?, ?, 'G-EXPIRED', '2000-01-01', '2000-01-01',
                     3, 3, 100, 200, 0, 0)",
        )
        .bind(db.installation().await.unwrap().unwrap().branch_id)
        .bind(&gamma)
        .execute(db.pool())
        .await
        .unwrap();

        let alpha_discounted = sell(&db, &alpha, 2, PaymentMode::Cash, 1_000).await;
        let beta_sale = sell(&db, &beta, 3, PaymentMode::Upi, 0).await;
        let _gamma_sale = sell(&db, &gamma, 1, PaymentMode::Card, 0).await;
        let _alpha_credit = sell(&db, &alpha, 1, PaymentMode::Credit, 0).await;
        db.create_invoice(
            &InvoiceDraft {
                tenders: Vec::new(),
                customer_id: None,
                customer_name: None,
                customer_phone: None,
                patient_address: None,
                doctor_name: None,
                prescriber_registration_number: None,
                prescription_number: None,
                payment_mode: PaymentMode::Credit,
                lines: [delta, epsilon, zeta]
                    .into_iter()
                    .map(|medicine_id| SaleLineDraft {
                        medicine_id,
                        units: 1,
                        discount_bp: 0,
                    })
                    .collect(),
            },
            None,
        )
        .await
        .unwrap();
        let beta_line = db
            .invoice_by_number(&beta_sale.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .into_iter()
            .next()
            .unwrap();
        db.create_sales_return(
            &beta_sale.invoice.invoice_number,
            &beta_line.id,
            1,
            Some("dashboard test"),
            None,
        )
        .await
        .unwrap();

        let supplier = db
            .create_supplier(&SupplierDraft {
                name: "Dashboard Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();
        db.post_purchase_bill(
            &PurchaseBillDraft {
                supplier_id: supplier,
                invoice_number: "PUR-1".to_owned(),
                invoice_date: today,
                notes: None,
                lines: vec![PurchaseBillLineDraft {
                    medicine_id: gamma.clone(),
                    units: 4,
                    free_units: 0,
                    unit_cost: Money::from_paise(1_000),
                    mrp: Money::from_paise(20_000),
                    batch_number: "G-PURCHASE".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    gst_rate_percent: 12,
                    inter_state: false,
                }],
            },
            None,
        )
        .await
        .unwrap();

        let summary = db.dashboard_summary(today, today, None).await.unwrap();
        assert_eq!(summary.bill_count, 5);
        assert_eq!(summary.items_sold, 10);
        assert_eq!(summary.gross, Money::from_paise(200_000));
        assert_eq!(summary.discount_total, Money::from_paise(4_000));
        assert_eq!(summary.sales_net, Money::from_paise(196_000));
        assert_eq!(summary.average_bill, Money::from_paise(39_200));
        assert_eq!(summary.payment_split.cash, Money::from_paise(36_000));
        assert_eq!(summary.payment_split.upi, Money::from_paise(60_000));
        assert_eq!(summary.payment_split.card, Money::from_paise(20_000));
        assert_eq!(summary.payment_split.credit, Money::from_paise(80_000));
        assert_eq!(summary.returns_count, 1);
        assert_eq!(summary.returns_total, Money::from_paise(20_000));
        assert_eq!(summary.purchases_count, 1);
        assert_eq!(summary.purchases_total, Money::from_paise(4_480));
        assert_eq!(summary.near_expiry_units, 2);
        assert_eq!(summary.expired_units, 3);
        assert_eq!(summary.out_of_stock_medicine_count, 4);
        assert_eq!(summary.stock_units_on_hand, 36);
        assert_eq!(summary.top_medicines[0].name, "Beta");
        assert_eq!(summary.top_medicines[0].units, 3);
        assert_eq!(summary.top_medicines[1].name, "Alpha");
        assert_eq!(summary.top_medicines[1].amount, Money::from_paise(56_000));
        assert_eq!(
            summary
                .top_medicines
                .iter()
                .map(|medicine| medicine.name.as_str())
                .collect::<Vec<_>>(),
            ["Beta", "Alpha", "Delta", "Epsilon", "Gamma"]
        );
        assert_eq!(summary.top_medicines.len(), 5);
        assert!(
            !summary
                .top_medicines
                .iter()
                .any(|medicine| medicine.name == "Zeta")
        );
        assert_eq!(alpha_discounted.invoice.discount, Money::from_paise(4_000));
        let _ = empty;
    }

    #[tokio::test]
    async fn dashboard_is_branch_and_tenant_scoped_and_requires_view_reports() {
        let (_directory, db) = database().await;
        let today = db.business_date().await.unwrap();
        let branch = db
            .create_branch(
                &BranchDraft {
                    name: "Second branch".to_owned(),
                    address: "Madurai".to_owned(),
                    state: "Tamil Nadu".to_owned(),
                    gstin: None,
                    drug_license_number: None,
                    invoice_prefix: "S".to_owned(),
                },
                &dzybills_domain::TerminalDraft {
                    name: "POS 02".to_owned(),
                    code: "POS-02".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        db.switch_branch(&branch.id, None, None).await.unwrap();
        let medicine_id = db.create_medicine(&medicine("Second-only")).await.unwrap();
        receive(
            &db,
            &medicine_id,
            "S-1",
            2,
            BusinessDate::parse("2999-12-31").unwrap(),
        )
        .await;
        let _ = sell(&db, &medicine_id, 1, PaymentMode::Cash, 0).await;
        sqlx::query(
            "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
             VALUES ('foreign-dashboard-tenant', 'Foreign', 'Owner', 0, 0)",
        )
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO branches
                 (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
             VALUES ('foreign-dashboard-branch', 'foreign-dashboard-tenant', 'Foreign', 'F',
                     'Elsewhere', 'Tamil Nadu', 'F', 0, 0)",
        )
        .execute(db.pool())
        .await
        .unwrap();
        let now: i64 = sqlx::query_scalar("SELECT unixepoch('now')")
            .fetch_one(db.pool())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO invoices
                 (id, tenant_id, branch_id, invoice_number, fiscal_year, payment_mode,
                  taxable_paise, cgst_paise, sgst_paise, round_off_paise, total_paise,
                  status, created_at, discount_bp, discount_paise)
             VALUES ('foreign-dashboard-invoice', 'foreign-dashboard-tenant',
                     'foreign-dashboard-branch', 'F-1', '2026-27', 'cash',
                     999999, 0, 0, 0, 999999, 'completed', ?, 0, 0)",
        )
        .bind(now)
        .execute(db.pool())
        .await
        .unwrap();
        let branch_summary = db.dashboard_summary(today, today, None).await.unwrap();
        assert_eq!(branch_summary.bill_count, 1);
        assert_eq!(branch_summary.top_medicines[0].name, "Second-only");

        let auditor = db
            .create_user(
                &UserDraft {
                    username: "dashboard.auditor".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Auditor.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(!auditor.permits(Permission::ViewReports));
        assert!(matches!(
            db.dashboard_summary(today, today, Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
    }
}
