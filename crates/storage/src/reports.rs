//! Permission-gated reporting across every branch of the active tenant.

use core::fmt::Write as _;

use dzybills_domain::{
    BillingError, BranchSalesSummary, CrossBranchReport, GstHsnSummary, GstRateSummary, Money,
    PaymentSplit, Permission, ReportFilter, StockSummary,
};
use sqlx::Row;

use super::{Database, StorageError};

impl Database {
    /// Aggregates sales, GST, and current stock for the active tenant.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access,
    /// [`StorageError::BranchNotFound`] for a branch outside the tenant, or a
    /// validation/database error when the report cannot be generated.
    #[expect(
        clippy::too_many_lines,
        reason = "the report composes all tenant-filtered branch sections under one validated filter"
    )]
    pub async fn cross_branch_report(
        &self,
        filter: &ReportFilter,
        actor_user_id: Option<&str>,
    ) -> Result<CrossBranchReport, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        filter.validate()?;
        let context = self.branch_context().await?;
        let branch_filter = filter.branch_id.as_deref().map(str::trim);
        if let Some(branch_id) = branch_filter {
            let belongs_to_tenant: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM branches WHERE id = ? AND tenant_id = ?")
                    .bind(branch_id)
                    .bind(&context.tenant_id)
                    .fetch_optional(&self.pool)
                    .await?;
            if belongs_to_tenant.is_none() {
                return Err(StorageError::BranchNotFound);
            }
        }

        let from = filter.from.to_iso();
        let to = filter.to.to_iso();
        let branch_rows = sqlx::query(
            "SELECT id, name FROM branches
             WHERE tenant_id = ? AND (? IS NULL OR id = ?)
             ORDER BY name, id",
        )
        .bind(&context.tenant_id)
        .bind(branch_filter)
        .bind(branch_filter)
        .fetch_all(&self.pool)
        .await?;
        let mut sales_by_branch = Vec::with_capacity(branch_rows.len());
        let mut stock_by_branch = Vec::with_capacity(branch_rows.len());
        let mut gst_rates = Vec::new();
        let mut gst_hsn = Vec::new();
        for branch in branch_rows {
            let branch_id: String = branch.try_get("id")?;
            let branch_name: String = branch.try_get("name")?;
            let row = sqlx::query(
                "SELECT COUNT(*) AS invoice_count,
                        COALESCE(SUM(i.taxable_paise), 0) AS taxable,
                        COALESCE(SUM(i.cgst_paise), 0) AS cgst,
                        COALESCE(SUM(i.sgst_paise), 0) AS sgst,
                        COALESCE(SUM(i.igst_paise), 0) AS igst,
                        COALESCE(SUM(i.total_paise), 0) AS total,
                        COALESCE(SUM(CASE WHEN i.payment_mode = 'cash' THEN i.total_paise ELSE 0 END), 0) AS cash,
                        COALESCE(SUM(CASE WHEN i.payment_mode = 'upi' THEN i.total_paise ELSE 0 END), 0) AS upi,
                        COALESCE(SUM(CASE WHEN i.payment_mode = 'card' THEN i.total_paise ELSE 0 END), 0) AS card,
                        COALESCE(SUM(CASE WHEN i.payment_mode = 'credit' THEN i.total_paise ELSE 0 END), 0) AS credit
                 FROM invoices i
                 JOIN branches b ON b.id = i.branch_id AND b.tenant_id = ?
                 WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
                   AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
            )
            .bind(&context.tenant_id)
            .bind(&context.tenant_id)
            .bind(&branch_id)
            .bind(&from)
            .bind(&to)
            .fetch_one(&self.pool)
            .await?;
            sales_by_branch.push(BranchSalesSummary {
                branch_id: branch_id.clone(),
                branch_name: branch_name.clone(),
                invoice_count: row.try_get("invoice_count")?,
                taxable: money_column(&row, "taxable")?,
                cgst: money_column(&row, "cgst")?,
                sgst: money_column(&row, "sgst")?,
                igst: money_column(&row, "igst")?,
                total: money_column(&row, "total")?,
                payments: PaymentSplit {
                    cash: money_column(&row, "cash")?,
                    upi: money_column(&row, "upi")?,
                    card: money_column(&row, "card")?,
                    credit: money_column(&row, "credit")?,
                },
            });

            let gst_rows = sqlx::query(
                "SELECT l.gst_rate,
                        SUM(l.taxable_paise) AS taxable,
                        SUM(l.cgst_paise) AS cgst,
                        SUM(l.sgst_paise) AS sgst,
                        SUM(l.igst_paise) AS igst,
                        SUM(l.line_total_paise) AS total
                 FROM invoice_lines l
                 JOIN invoices i ON i.id = l.invoice_id
                 JOIN branches b ON b.id = i.branch_id AND b.tenant_id = ?
                 WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
                   AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
                 GROUP BY l.gst_rate ORDER BY l.gst_rate",
            )
            .bind(&context.tenant_id)
            .bind(&context.tenant_id)
            .bind(&branch_id)
            .bind(&from)
            .bind(&to)
            .fetch_all(&self.pool)
            .await?;
            for row in gst_rows {
                let rate_percent: i64 = row.try_get("gst_rate")?;
                gst_rates.push(GstRateSummary {
                    branch_id: branch_id.clone(),
                    branch_name: branch_name.clone(),
                    rate_percent,
                    taxable: money_column(&row, "taxable")?,
                    cgst: money_column(&row, "cgst")?,
                    sgst: money_column(&row, "sgst")?,
                    igst: money_column(&row, "igst")?,
                    total: money_column(&row, "total")?,
                });
            }

            let hsn_rows = sqlx::query(
                "SELECT l.hsn_code, l.gst_rate, SUM(l.units) AS units,
                        SUM(l.taxable_paise) AS taxable, SUM(l.cgst_paise) AS cgst,
                        SUM(l.sgst_paise) AS sgst, SUM(l.igst_paise) AS igst,
                        SUM(l.line_total_paise) AS total
                 FROM invoice_lines l
                 JOIN invoices i ON i.id = l.invoice_id
                 JOIN branches b ON b.id = i.branch_id AND b.tenant_id = ?
                 WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
                   AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
                 GROUP BY l.hsn_code, l.gst_rate ORDER BY l.hsn_code, l.gst_rate",
            )
            .bind(&context.tenant_id)
            .bind(&context.tenant_id)
            .bind(&branch_id)
            .bind(&from)
            .bind(&to)
            .fetch_all(&self.pool)
            .await?;
            for row in hsn_rows {
                gst_hsn.push(GstHsnSummary {
                    branch_id: branch_id.clone(),
                    branch_name: branch_name.clone(),
                    hsn_code: row.try_get("hsn_code")?,
                    rate_percent: row.try_get("gst_rate")?,
                    units: row.try_get("units")?,
                    taxable: money_column(&row, "taxable")?,
                    cgst: money_column(&row, "cgst")?,
                    sgst: money_column(&row, "sgst")?,
                    igst: money_column(&row, "igst")?,
                    total: money_column(&row, "total")?,
                });
            }

            let stock = sqlx::query(
                "SELECT COALESCE(SUM(b.units_on_hand * b.cost_per_unit_paise), 0) AS value_at_cost,
                        COALESCE(SUM(b.units_on_hand * b.mrp_per_unit_paise), 0) AS value_at_mrp,
                        COALESCE(SUM(CASE WHEN b.expiry_date >= date('now', 'localtime')
                               AND b.expiry_date <= date('now', 'localtime', '+90 days')
                               THEN b.units_on_hand ELSE 0 END), 0) AS units_near_expiry,
                        COALESCE(SUM(CASE WHEN b.expiry_date < date('now', 'localtime')
                               THEN b.units_on_hand ELSE 0 END), 0) AS units_expired
                 FROM batches b
                 JOIN branches br ON br.id = b.branch_id AND br.tenant_id = ?
                 WHERE b.branch_id = ?",
            )
            .bind(&context.tenant_id)
            .bind(&branch_id)
            .fetch_one(&self.pool)
            .await?;
            stock_by_branch.push(StockSummary {
                branch_id,
                branch_name,
                value_at_cost: money_column(&stock, "value_at_cost")?,
                value_at_mrp: money_column(&stock, "value_at_mrp")?,
                units_near_expiry: stock.try_get("units_near_expiry")?,
                units_expired: stock.try_get("units_expired")?,
            });
        }

        let consolidated_sales = consolidated(&sales_by_branch)?;
        Ok(CrossBranchReport {
            filter: filter.clone(),
            sales_by_branch,
            consolidated_sales,
            gst_rates,
            gst_hsn,
            stock_by_branch,
        })
    }
}

fn money_column(row: &sqlx::sqlite::SqliteRow, name: &str) -> Result<Money, StorageError> {
    Ok(Money::from_paise(row.try_get(name)?))
}

fn consolidated(rows: &[BranchSalesSummary]) -> Result<BranchSalesSummary, StorageError> {
    let mut result = BranchSalesSummary {
        branch_id: "all".to_owned(),
        branch_name: "All branches".to_owned(),
        invoice_count: 0,
        taxable: Money::ZERO,
        cgst: Money::ZERO,
        sgst: Money::ZERO,
        igst: Money::ZERO,
        total: Money::ZERO,
        payments: PaymentSplit::default(),
    };
    for row in rows {
        result.invoice_count = result
            .invoice_count
            .checked_add(row.invoice_count)
            .ok_or(BillingError::AmountOverflow)?;
        result.taxable = add_money(result.taxable, row.taxable)?;
        result.cgst = add_money(result.cgst, row.cgst)?;
        result.sgst = add_money(result.sgst, row.sgst)?;
        result.igst = add_money(result.igst, row.igst)?;
        result.total = add_money(result.total, row.total)?;
        result.payments.cash = add_money(result.payments.cash, row.payments.cash)?;
        result.payments.upi = add_money(result.payments.upi, row.payments.upi)?;
        result.payments.card = add_money(result.payments.card, row.payments.card)?;
        result.payments.credit = add_money(result.payments.credit, row.payments.credit)?;
    }
    Ok(result)
}

fn add_money(left: Money, right: Money) -> Result<Money, StorageError> {
    left.paise()
        .checked_add(right.paise())
        .map(Money::from_paise)
        .ok_or_else(|| BillingError::AmountOverflow.into())
}

/// Renders consolidated reporting values as a sectioned CSV.
#[must_use]
pub fn reports_csv(report: &CrossBranchReport) -> String {
    let mut csv = String::new();
    let _ = writeln!(
        csv,
        "Section,Branch,Metric,Value,Rate,HSN,Units,Taxable,CGST,SGST,IGST,Total"
    );
    for row in report
        .sales_by_branch
        .iter()
        .chain(std::iter::once(&report.consolidated_sales))
    {
        let _ = writeln!(
            csv,
            "Sales,{},Bills,{},,,,,,,,",
            csv_field(&row.branch_name),
            row.invoice_count
        );
        for (mode, amount) in [
            ("Total", row.total),
            ("Cash", row.payments.cash),
            ("UPI", row.payments.upi),
            ("Card", row.payments.card),
            ("Credit", row.payments.credit),
        ] {
            let _ = writeln!(
                csv,
                "Sales,{},{},{},,,,,,,,",
                csv_field(&row.branch_name),
                mode,
                amount
            );
        }
    }
    for row in &report.gst_rates {
        let _ = writeln!(
            csv,
            "GST,{},Slab,,{}%,,,{},{},{},{},{}",
            csv_field(&row.branch_name),
            row.rate_percent,
            row.taxable,
            row.cgst,
            row.sgst,
            row.igst,
            row.total
        );
    }
    for row in &report.gst_hsn {
        let _ = writeln!(
            csv,
            "HSN,{},HSN,,{}%,{},{},{},{},{},{},{}",
            csv_field(&row.branch_name),
            row.rate_percent,
            csv_field(&row.hsn_code),
            row.units,
            row.taxable,
            row.cgst,
            row.sgst,
            row.igst,
            row.total
        );
    }
    write_stock_csv(&mut csv, &report.stock_by_branch);
    csv
}

fn write_stock_csv(csv: &mut String, stock_by_branch: &[StockSummary]) {
    for row in stock_by_branch {
        for (metric, value) in [
            ("Cost value", row.value_at_cost.to_string()),
            ("MRP value", row.value_at_mrp.to_string()),
            ("Near expiry units", row.units_near_expiry.to_string()),
            ("Expired units", row.units_expired.to_string()),
        ] {
            let _ = writeln!(
                csv,
                "Stock,{},{},{},,,,,,,",
                csv_field(&row.branch_name),
                metric,
                value
            );
        }
    }
    for (metric, value) in [
        (
            "Cost value",
            checked_money_sum(stock_by_branch.iter().map(|row| row.value_at_cost.paise()))
                .map_or_else(|| "OVERFLOW".to_owned(), |value| value.to_string()),
        ),
        (
            "MRP value",
            checked_money_sum(stock_by_branch.iter().map(|row| row.value_at_mrp.paise()))
                .map_or_else(|| "OVERFLOW".to_owned(), |value| value.to_string()),
        ),
        (
            "Near expiry units",
            checked_integer_sum(stock_by_branch.iter().map(|row| row.units_near_expiry))
                .map_or_else(|| "OVERFLOW".to_owned(), |value| value.to_string()),
        ),
        (
            "Expired units",
            checked_integer_sum(stock_by_branch.iter().map(|row| row.units_expired))
                .map_or_else(|| "OVERFLOW".to_owned(), |value| value.to_string()),
        ),
    ] {
        let _ = writeln!(csv, "Stock,All branches,{metric},{value},,,,,,,");
    }
}

fn checked_money_sum(mut values: impl Iterator<Item = i64>) -> Option<Money> {
    values
        .try_fold(0_i64, i64::checked_add)
        .map(Money::from_paise)
}

fn checked_integer_sum(mut values: impl Iterator<Item = i64>) -> Option<i64> {
    values.try_fold(0_i64, i64::checked_add)
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BranchDraft, BusinessDate, DrugSchedule, InvoiceDraft, MedicineDraft, Money,
        PackConfiguration, PaymentMode, Permission, ReportFilter, Role, SaleLineDraft,
        StockReceipt, TerminalDraft, UserDraft,
    };

    use super::Database;
    use crate::{OnboardingDraft, StorageError};

    fn onboarding_draft() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Report Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Pharmacist".to_owned(),
            pharmacist_registration_number: "TN-1".to_owned(),
            invoice_prefix: "A".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn medicine() -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol".to_owned(),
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
            reorder_level_units: 1,
            barcode: None,
        }
    }

    async fn prepared_db() -> (tempfile::TempDir, Database, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::connect(dir.path().join("report.sqlite"))
            .await
            .unwrap();
        let onboarding = db.onboard(&onboarding_draft()).await.unwrap();
        let medicine_id = db.create_medicine(&medicine()).await.unwrap();
        let date = BusinessDate::parse("2999-12-31").unwrap();
        db.receive_stock(
            &medicine_id,
            &StockReceipt {
                batch_number: "A1".to_owned(),
                expiry: date,
                units: 10,
                cost_per_unit: Money::from_paise(100),
                mrp_per_unit: Money::from_paise(20_000),
            },
            None,
        )
        .await
        .unwrap();
        (dir, db, onboarding.installation.branch_id, medicine_id)
    }

    async fn add_bill(db: &Database, medicine_id: &str, payment: PaymentMode) {
        db.create_invoice(
            &InvoiceDraft {
                customer_id: None,
                customer_name: None,
                customer_phone: None,
                patient_address: None,
                doctor_name: None,
                prescriber_registration_number: None,
                prescription_number: None,
                payment_mode: payment,
                lines: vec![SaleLineDraft {
                    medicine_id: medicine_id.to_owned(),
                    units: 1,
                    discount_bp: 0,
                }],
            },
            None,
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "this integration case checks tenant, branch, payment, GST, and stock report outputs together"
    )]
    async fn reports_consolidate_only_the_active_tenant_and_calculate_all_sections() {
        let (_dir, db, first_branch_id, first_medicine_id) = prepared_db().await;
        sqlx::query(
            "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
             VALUES ('other-tenant', 'Other pharmacy', 'Other owner', 0, 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO branches
                (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
             VALUES ('other-branch', 'other-tenant', 'Foreign branch', 'MAIN', 'Elsewhere', 'Tamil Nadu', 'X', 0, 0)",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        let now: i64 = sqlx::query_scalar("SELECT unixepoch('now')")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO invoices
                (id, tenant_id, branch_id, invoice_number, fiscal_year, payment_mode,
                 taxable_paise, cgst_paise, sgst_paise, round_off_paise, total_paise,
                 status, created_at)
             VALUES ('foreign-invoice', 'other-tenant', 'other-branch', 'X-1', '2026-27',
                     'cash', 999999, 0, 0, 0, 999999, 'completed', ?)",
        )
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
        let second_branch = db
            .create_branch(
                &BranchDraft {
                    name: "Madurai".to_owned(),
                    address: "Madurai".to_owned(),
                    state: "Tamil Nadu".to_owned(),
                    gstin: None,
                    drug_license_number: None,
                    invoice_prefix: "B".to_owned(),
                },
                &TerminalDraft {
                    name: "POS 02".to_owned(),
                    code: "POS-02".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        add_bill(&db, &first_medicine_id, PaymentMode::Cash).await;
        db.switch_branch(&second_branch.id, None, None)
            .await
            .unwrap();
        let second_medicine_id = db.create_medicine(&medicine()).await.unwrap();
        db.receive_stock(
            &second_medicine_id,
            &StockReceipt {
                batch_number: "B1".to_owned(),
                expiry: BusinessDate::parse(
                    &sqlx::query_scalar::<_, String>("SELECT date('now', 'localtime', '+1 day')")
                        .fetch_one(&db.pool)
                        .await
                        .unwrap(),
                )
                .unwrap(),
                units: 5,
                cost_per_unit: Money::from_paise(300),
                mrp_per_unit: Money::from_paise(20_000),
            },
            None,
        )
        .await
        .unwrap();
        add_bill(&db, &second_medicine_id, PaymentMode::Upi).await;
        let today = db.business_date().await.unwrap();
        let filter = ReportFilter {
            from: today,
            to: today,
            branch_id: None,
        };
        let report = db.cross_branch_report(&filter, None).await.unwrap();
        assert_eq!(report.sales_by_branch.len(), 2);
        assert!(
            report
                .sales_by_branch
                .iter()
                .all(|branch| branch.branch_name != "Foreign branch")
        );
        assert_eq!(report.consolidated_sales.invoice_count, 2);
        assert_eq!(report.consolidated_sales.total, Money::from_paise(40_000));
        assert_eq!(
            report.consolidated_sales.payments.cash,
            Money::from_paise(20_000)
        );
        assert_eq!(
            report.consolidated_sales.payments.upi,
            Money::from_paise(20_000)
        );
        assert_eq!(report.gst_rates.len(), 2);
        assert_eq!(report.gst_rates[0].taxable, Money::from_paise(17_857));
        assert_eq!(report.gst_hsn.len(), 2);
        assert_eq!(report.gst_hsn[0].hsn_code, "30049099");
        let main_stock = report
            .stock_by_branch
            .iter()
            .find(|stock| stock.branch_id == first_branch_id)
            .unwrap();
        assert_eq!(main_stock.value_at_cost, Money::from_paise(900));
        assert_eq!(main_stock.value_at_mrp, Money::from_paise(180_000));
        assert_eq!(main_stock.units_near_expiry, 0);
        assert_eq!(main_stock.units_expired, 0);
        let madurai_stock = report
            .stock_by_branch
            .iter()
            .find(|stock| stock.branch_id == second_branch.id)
            .unwrap();
        assert_eq!(madurai_stock.value_at_cost, Money::from_paise(1_200));
        assert_eq!(madurai_stock.value_at_mrp, Money::from_paise(80_000));
        assert_eq!(madurai_stock.units_near_expiry, 4);
        assert_eq!(madurai_stock.units_expired, 0);

        let csv = crate::reports_csv(&report);
        assert!(csv.contains("Sales,All branches,Bills,2"));
        assert!(csv.contains("GST,Main pharmacy,Slab,,12%"));
        assert!(csv.contains("HSN,Main pharmacy,HSN,,12%,30049099"));
        assert!(csv.contains("Stock,All branches,Cost value,21.00"));
        assert!(csv.contains("Stock,All branches,MRP value,2600.00"));
        assert!(csv.contains("Stock,All branches,Near expiry units,4"));

        let filtered = db
            .cross_branch_report(
                &ReportFilter {
                    branch_id: Some(first_branch_id.clone()),
                    ..filter
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(filtered.sales_by_branch.len(), 1);
        assert_eq!(filtered.sales_by_branch[0].branch_id, first_branch_id);
        assert_eq!(filtered.consolidated_sales.invoice_count, 1);

        let result = db
            .cross_branch_report(
                &ReportFilter {
                    from: today,
                    to: today,
                    branch_id: Some("other-branch".to_owned()),
                },
                None,
            )
            .await;
        assert!(matches!(result, Err(StorageError::BranchNotFound)));
    }

    #[tokio::test]
    async fn reports_include_expired_units_in_stock_valuation() {
        let (_dir, db, branch_id, medicine_id) = prepared_db().await;
        sqlx::query(
            "INSERT INTO batches
                (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
                 units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise,
                 created_at, updated_at)
             VALUES ('expired-batch', ?, ?, 'EXPIRED', '2000-01-01', '2000-01-01',
                     3, 3, 100, 200, 0, 0)",
        )
        .bind(&branch_id)
        .bind(&medicine_id)
        .execute(&db.pool)
        .await
        .unwrap();

        let today = db.business_date().await.unwrap();
        let report = db
            .cross_branch_report(
                &ReportFilter {
                    from: today,
                    to: today,
                    branch_id: None,
                },
                None,
            )
            .await
            .unwrap();
        let stock = report
            .stock_by_branch
            .iter()
            .find(|stock| stock.branch_id == branch_id)
            .unwrap();

        assert_eq!(stock.value_at_cost, Money::from_paise(1_300));
        assert_eq!(stock.value_at_mrp, Money::from_paise(200_600));
        assert_eq!(stock.units_near_expiry, 0);
        assert_eq!(stock.units_expired, 3);
    }

    #[tokio::test]
    async fn report_permission_is_enforced() {
        let (_dir, db, _branch_id, _medicine_id) = prepared_db().await;
        let user = db
            .create_user(
                &UserDraft {
                    username: "auditorless".to_owned(),
                    display_name: "Cashier".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Cashier.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(user.permits(Permission::ViewReports));
        let forbidden_user = db
            .create_user(
                &UserDraft {
                    username: "auditonly".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Auditor.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(!forbidden_user.permits(Permission::ViewReports));
        let date = db.business_date().await.unwrap();
        assert!(matches!(
            db.cross_branch_report(
                &ReportFilter {
                    from: date,
                    to: date,
                    branch_id: None,
                },
                Some(&forbidden_user.id),
            )
            .await,
            Err(StorageError::Forbidden)
        ));
    }
}
