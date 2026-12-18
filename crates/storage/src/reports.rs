//! Permission-gated reporting across every branch of the active tenant.

use core::fmt::Write as _;

use dzybills_domain::{
    BillingError, BranchSalesSummary, BranchTradingSummary, CrossBranchReport, ExpenseCategory,
    ExpenseCategoryTotal, GstHsnSummary, GstRateSummary, Money, PaymentSplit, Permission,
    ReportFilter, StockSummary, TradingReport,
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
                        COALESCE((SELECT SUM(t.amount_paise) FROM invoice_tenders t WHERE t.invoice_id = i.id AND t.mode = 'cash'), 0) AS cash,
                        COALESCE((SELECT SUM(t.amount_paise) FROM invoice_tenders t WHERE t.invoice_id = i.id AND t.mode = 'upi'), 0) AS upi,
                        COALESCE((SELECT SUM(t.amount_paise) FROM invoice_tenders t WHERE t.invoice_id = i.id AND t.mode = 'card'), 0) AS card,
                        COALESCE((SELECT SUM(t.amount_paise) FROM invoice_tenders t WHERE t.invoice_id = i.id AND t.mode = 'credit'), 0) AS credit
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

    /// Builds the trading and profit summary for the selected branches.
    ///
    /// Sales and purchases use their snapshotted invoice dates, returns
    /// use the credit-note date, and expenses use their business date.
    /// Gross profit is on the ex-GST taxable basis. This is a management
    /// summary, not a statutory trial balance.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access,
    /// [`StorageError::BranchNotFound`] for a branch outside the tenant, or
    /// a validation/database error when the report cannot be generated.
    pub async fn trading_report(
        &self,
        filter: &ReportFilter,
        actor_user_id: Option<&str>,
    ) -> Result<TradingReport, StorageError> {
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

        let mut by_branch = Vec::with_capacity(branch_rows.len());
        for branch in &branch_rows {
            let branch_id: String = branch.try_get("id")?;
            let branch_name: String = branch.try_get("name")?;
            by_branch.push(
                self.branch_trading(&context.tenant_id, &branch_id, &branch_name, &from, &to)
                    .await?,
            );
        }
        let consolidated = consolidate_trading(&by_branch)?;
        Ok(TradingReport {
            filter: filter.clone(),
            by_branch,
            consolidated,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one branch trading summary is one grouped query set under one filter"
    )]
    async fn branch_trading(
        &self,
        tenant_id: &str,
        branch_id: &str,
        branch_name: &str,
        from: &str,
        to: &str,
    ) -> Result<BranchTradingSummary, StorageError> {
        let sales = sqlx::query(
            "SELECT COUNT(*) AS invoice_count,
                    COALESCE(SUM(i.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(i.cgst_paise + i.sgst_paise + i.igst_paise), 0) AS gst,
                    COALESCE(SUM(i.total_paise), 0) AS total
             FROM invoices i
             JOIN branches b ON b.id = i.branch_id AND b.tenant_id = ?
             WHERE i.tenant_id = ? AND i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?",
        )
        .bind(tenant_id)
        .bind(tenant_id)
        .bind(branch_id)
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await?;
        let credits = sqlx::query(
            "SELECT COUNT(*) AS return_count,
                    COALESCE(SUM(sr.taxable_paise), 0) AS taxable,
                    COALESCE(SUM(sr.cgst_paise + sr.sgst_paise + sr.igst_paise), 0) AS gst,
                    COALESCE(SUM(sr.total_paise), 0) AS total
             FROM sales_returns sr
             WHERE sr.branch_id = ?
               AND date(sr.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
        )
        .bind(branch_id)
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await?;
        let cogs: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(l.cost_per_unit_paise * l.units), 0)
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE i.branch_id = ? AND i.status = 'completed'
               AND i.invoice_date BETWEEN ? AND ?",
        )
        .bind(branch_id)
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await?;
        let cogs_reversed: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(rl.units * il.cost_per_unit_paise), 0)
             FROM sales_return_lines rl
             JOIN sales_returns sr ON sr.id = rl.sales_return_id
             JOIN invoice_lines il ON il.id = rl.invoice_line_id
             WHERE sr.branch_id = ?
               AND date(sr.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?",
        )
        .bind(branch_id)
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await?;
        let purchases = sqlx::query(
            "SELECT COUNT(*) AS purchase_count,
                    COALESCE(SUM(total_paise), 0) AS taxable,
                    COALESCE(SUM(tax_paise), 0) AS tax
             FROM purchase_bills
             WHERE tenant_id = ? AND branch_id = ? AND invoice_date BETWEEN ? AND ?",
        )
        .bind(tenant_id)
        .bind(branch_id)
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await?;
        let expense_rows = sqlx::query(
            "SELECT category, COALESCE(SUM(amount_paise), 0) AS amount
             FROM expenses
             WHERE branch_id = ? AND business_date BETWEEN ? AND ?
             GROUP BY category ORDER BY category",
        )
        .bind(branch_id)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?;
        let mut expenses = Vec::with_capacity(expense_rows.len());
        for row in &expense_rows {
            let code: String = row.try_get("category")?;
            expenses.push(ExpenseCategoryTotal {
                label: ExpenseCategory::from_code(&code)
                    .map_or_else(|| code.clone(), |category| category.label().to_owned()),
                category_code: code,
                amount: money_column(row, "amount")?,
            });
        }

        let mut summary = BranchTradingSummary {
            branch_id: branch_id.to_owned(),
            branch_name: branch_name.to_owned(),
            invoice_count: sales.try_get("invoice_count")?,
            return_count: credits.try_get("return_count")?,
            gross_taxable: money_column(&sales, "taxable")?,
            gross_gst: money_column(&sales, "gst")?,
            gross_total: money_column(&sales, "total")?,
            credit_taxable: money_column(&credits, "taxable")?,
            credit_gst: money_column(&credits, "gst")?,
            credit_total: money_column(&credits, "total")?,
            net_taxable: Money::ZERO,
            net_gst: Money::ZERO,
            net_total: Money::ZERO,
            cogs: Money::from_paise(cogs),
            cogs_reversed: Money::from_paise(cogs_reversed),
            net_cogs: Money::ZERO,
            gross_profit: Money::ZERO,
            gross_margin_bp: 0,
            purchases_taxable: money_column(&purchases, "taxable")?,
            purchases_tax: money_column(&purchases, "tax")?,
            purchase_count: purchases.try_get("purchase_count")?,
            expenses,
            total_expenses: Money::ZERO,
            net_profit: Money::ZERO,
        };
        derive_trading(&mut summary)?;
        Ok(summary)
    }
}

fn sub_money(left: Money, right: Money) -> Result<Money, StorageError> {
    left.paise()
        .checked_sub(right.paise())
        .map(Money::from_paise)
        .ok_or_else(|| BillingError::AmountOverflow.into())
}

fn derive_trading(summary: &mut BranchTradingSummary) -> Result<(), StorageError> {
    summary.net_taxable = sub_money(summary.gross_taxable, summary.credit_taxable)?;
    summary.net_gst = sub_money(summary.gross_gst, summary.credit_gst)?;
    summary.net_total = sub_money(summary.gross_total, summary.credit_total)?;
    summary.net_cogs = sub_money(summary.cogs, summary.cogs_reversed)?;
    summary.gross_profit = sub_money(summary.net_taxable, summary.net_cogs)?;
    summary.gross_margin_bp = if summary.net_taxable.paise() > 0 {
        i64::try_from(
            i128::from(summary.gross_profit.paise()) * 10_000
                / i128::from(summary.net_taxable.paise()),
        )
        .unwrap_or(i64::MAX)
    } else {
        0
    };
    let mut total_expenses = Money::ZERO;
    for expense in &summary.expenses {
        total_expenses = add_money(total_expenses, expense.amount)?;
    }
    summary.total_expenses = total_expenses;
    summary.net_profit = sub_money(summary.gross_profit, summary.total_expenses)?;
    Ok(())
}

fn consolidate_trading(
    rows: &[BranchTradingSummary],
) -> Result<BranchTradingSummary, StorageError> {
    let mut result = BranchTradingSummary {
        branch_id: "all".to_owned(),
        branch_name: "All branches".to_owned(),
        invoice_count: 0,
        return_count: 0,
        gross_taxable: Money::ZERO,
        gross_gst: Money::ZERO,
        gross_total: Money::ZERO,
        credit_taxable: Money::ZERO,
        credit_gst: Money::ZERO,
        credit_total: Money::ZERO,
        net_taxable: Money::ZERO,
        net_gst: Money::ZERO,
        net_total: Money::ZERO,
        cogs: Money::ZERO,
        cogs_reversed: Money::ZERO,
        net_cogs: Money::ZERO,
        gross_profit: Money::ZERO,
        gross_margin_bp: 0,
        purchases_taxable: Money::ZERO,
        purchases_tax: Money::ZERO,
        purchase_count: 0,
        expenses: Vec::new(),
        total_expenses: Money::ZERO,
        net_profit: Money::ZERO,
    };
    let mut by_category: std::collections::BTreeMap<String, ExpenseCategoryTotal> =
        std::collections::BTreeMap::new();
    for row in rows {
        result.invoice_count = result
            .invoice_count
            .checked_add(row.invoice_count)
            .ok_or(BillingError::AmountOverflow)?;
        result.return_count = result
            .return_count
            .checked_add(row.return_count)
            .ok_or(BillingError::AmountOverflow)?;
        result.purchase_count = result
            .purchase_count
            .checked_add(row.purchase_count)
            .ok_or(BillingError::AmountOverflow)?;
        result.gross_taxable = add_money(result.gross_taxable, row.gross_taxable)?;
        result.gross_gst = add_money(result.gross_gst, row.gross_gst)?;
        result.gross_total = add_money(result.gross_total, row.gross_total)?;
        result.credit_taxable = add_money(result.credit_taxable, row.credit_taxable)?;
        result.credit_gst = add_money(result.credit_gst, row.credit_gst)?;
        result.credit_total = add_money(result.credit_total, row.credit_total)?;
        result.cogs = add_money(result.cogs, row.cogs)?;
        result.cogs_reversed = add_money(result.cogs_reversed, row.cogs_reversed)?;
        result.purchases_taxable = add_money(result.purchases_taxable, row.purchases_taxable)?;
        result.purchases_tax = add_money(result.purchases_tax, row.purchases_tax)?;
        for expense in &row.expenses {
            let entry = by_category
                .entry(expense.category_code.clone())
                .or_insert_with(|| ExpenseCategoryTotal {
                    category_code: expense.category_code.clone(),
                    label: expense.label.clone(),
                    amount: Money::ZERO,
                });
            entry.amount = add_money(entry.amount, expense.amount)?;
        }
    }
    result.expenses = by_category.into_values().collect();
    derive_trading(&mut result)?;
    Ok(result)
}

/// Renders trading-report values in the same sectioned CSV shape as
/// [`reports_csv`].
#[must_use]
pub fn trading_report_csv(report: &TradingReport) -> String {
    let mut csv = String::new();
    let _ = writeln!(
        csv,
        "Section,Branch,Metric,Value,Rate,HSN,Units,Taxable,CGST,SGST,IGST,Total"
    );
    for row in report
        .by_branch
        .iter()
        .chain(std::iter::once(&report.consolidated))
    {
        let margin_percent = {
            let bp = row.gross_margin_bp;
            let sign = if bp < 0 { "-" } else { "" };
            let abs = bp.unsigned_abs();
            format!("{sign}{}.{:02}%", abs / 100, abs % 100)
        };
        for (metric, value) in [
            ("Bills", row.invoice_count.to_string()),
            ("Credit notes", row.return_count.to_string()),
            ("Net sales (ex-GST)", row.net_taxable.to_string()),
            ("GST collected (net)", row.net_gst.to_string()),
            ("Net sales incl. GST", row.net_total.to_string()),
            ("COGS (net)", row.net_cogs.to_string()),
            ("Gross profit", row.gross_profit.to_string()),
            ("Gross margin", margin_percent),
            ("Purchases (ex-GST)", row.purchases_taxable.to_string()),
            ("Input tax", row.purchases_tax.to_string()),
            ("Expenses", row.total_expenses.to_string()),
        ] {
            let _ = writeln!(
                csv,
                "Trading,{},{},{},,,,,,,,",
                csv_field(&row.branch_name),
                metric,
                value
            );
        }
        for expense in &row.expenses {
            let _ = writeln!(
                csv,
                "Trading,{},{},{},,,,,,,,",
                csv_field(&row.branch_name),
                csv_field(&format!("Expense · {}", expense.label)),
                expense.amount
            );
        }
        let _ = writeln!(
            csv,
            "Trading,{},Net profit,{},,,,,,,,",
            csv_field(&row.branch_name),
            row.net_profit
        );
    }
    csv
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
        BranchDraft, BusinessDate, DrugSchedule, ExpenseCategory, ExpenseDraft, ExpenseMode,
        InvoiceDraft, MedicineDraft, Money, PackConfiguration, PaymentMode, Permission,
        PurchaseBillDraft, PurchaseBillLineDraft, ReportFilter, Role, SaleLineDraft, StockReceipt,
        SupplierDraft, TerminalDraft, UserDraft,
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
                tenders: Vec::new(),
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
    async fn trading_report_nets_sales_returns_cogs_purchases_and_expenses() {
        let (_dir, db, _branch_id, medicine_id) = prepared_db().await;
        let today = db.business_date().await.unwrap();
        let filter = ReportFilter {
            from: today,
            to: today,
            branch_id: None,
        };

        add_bill(&db, &medicine_id, PaymentMode::Cash).await;
        add_bill(&db, &medicine_id, PaymentMode::Cash).await;

        let supplier_id = db
            .create_supplier(&SupplierDraft {
                name: "Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();
        db.post_purchase_bill(
            &PurchaseBillDraft {
                supplier_id: supplier_id.clone(),
                invoice_number: "PB-TRADING".to_owned(),
                invoice_date: today,
                notes: None,
                lines: vec![PurchaseBillLineDraft {
                    medicine_id: medicine_id.clone(),
                    units: 5,
                    free_units: 0,
                    unit_cost: Money::from_paise(150),
                    mrp: Money::from_paise(200),
                    batch_number: "PB1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    gst_rate_percent: 12,
                    inter_state: false,
                }],
            },
            None,
        )
        .await
        .unwrap();
        db.create_expense(
            &ExpenseDraft {
                date: today,
                category: ExpenseCategory::Rent,
                amount: Money::from_paise(5_000),
                mode: ExpenseMode::Cash,
                note: None,
            },
            None,
        )
        .await
        .unwrap();

        // Return the first bill in full: net sales keep one bill, COGS
        // keeps one unit of cost.
        let invoices = db.recent_invoices(5).await.unwrap();
        let first_number = invoices.last().unwrap().invoice_number.clone();
        let detail = db.invoice_by_number(&first_number).await.unwrap().unwrap();
        db.create_sales_return(&first_number, &detail.lines[0].id, 1, Some("back"), None)
            .await
            .unwrap();

        let report = db.trading_report(&filter, None).await.unwrap();
        assert_eq!(report.by_branch.len(), 1);
        let row = &report.consolidated;
        assert_eq!(row.invoice_count, 2);
        assert_eq!(row.return_count, 1);
        assert_eq!(row.gross_taxable, Money::from_paise(35_714));
        assert_eq!(row.credit_taxable, Money::from_paise(17_857));
        assert_eq!(row.net_taxable, Money::from_paise(17_857));
        assert_eq!(row.net_total, Money::from_paise(20_000));
        assert_eq!(row.cogs, Money::from_paise(200));
        assert_eq!(row.cogs_reversed, Money::from_paise(100));
        assert_eq!(row.net_cogs, Money::from_paise(100));
        assert_eq!(row.gross_profit, Money::from_paise(17_757));
        assert_eq!(row.gross_margin_bp, 9_943);
        assert_eq!(row.purchases_taxable, Money::from_paise(750));
        assert_eq!(row.purchases_tax, Money::from_paise(90));
        assert_eq!(row.purchase_count, 1);
        assert_eq!(row.total_expenses, Money::from_paise(5_000));
        assert_eq!(row.expenses.len(), 1);
        assert_eq!(row.expenses[0].category_code, "rent");
        assert_eq!(row.net_profit, Money::from_paise(12_757));
        assert_eq!(report.by_branch[0].net_profit, row.net_profit);

        let csv = crate::trading_report_csv(&report);
        assert!(csv.contains("Trading"), "{csv}");
        assert!(csv.contains("127.57"), "{csv}");
        assert!(csv.contains("Expense · Rent"), "{csv}");

        let auditor = db
            .create_user(
                &UserDraft {
                    username: "auditor.trading".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![Role::Auditor.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(matches!(
            db.trading_report(&filter, Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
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
