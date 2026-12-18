//! Cross-branch reporting view models and filter validation.

use thiserror::Error;

use crate::{BusinessDate, Money};

/// A failure while validating a report request.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ReportError {
    /// The end date precedes the start date.
    #[error("the report end date must not precede the start date")]
    ReversedDateRange,
    /// A branch filter was supplied without an identity.
    #[error("the branch filter cannot be empty")]
    EmptyBranchId,
}

/// The date and optional branch scope for a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportFilter {
    /// The first inclusive business date.
    pub from: BusinessDate,
    /// The last inclusive business date.
    pub to: BusinessDate,
    /// One branch identity, or `None` for every branch in the tenant.
    pub branch_id: Option<String>,
}

impl ReportFilter {
    /// Validates the date range and optional branch scope.
    ///
    /// # Errors
    ///
    /// Returns a report validation error when the range is reversed or the
    /// branch filter is empty.
    pub fn validate(&self) -> Result<(), ReportError> {
        if self.from > self.to {
            return Err(ReportError::ReversedDateRange);
        }
        if self
            .branch_id
            .as_deref()
            .is_some_and(|branch_id| branch_id.trim().is_empty())
        {
            return Err(ReportError::EmptyBranchId);
        }
        Ok(())
    }
}

/// The four tender totals for a sales summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaymentSplit {
    /// Cash tender.
    pub cash: Money,
    /// UPI tender.
    pub upi: Money,
    /// Card tender.
    pub card: Money,
    /// Credit tender.
    pub credit: Money,
}

/// One medicine in the dashboard's best-selling list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardMedicine {
    /// The medicine name captured on invoice lines.
    pub name: String,
    /// Units sold in the selected date range.
    pub units: i64,
    /// The net tax-inclusive line amount after discounts.
    pub amount: Money,
}

/// Branch-scoped sales, purchasing, returns, and inventory dashboard values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardSummary {
    /// Tax-inclusive sales net of discounts and before round-off.
    pub sales_net: Money,
    /// Taxable sales after discounts.
    pub taxable: Money,
    /// Central GST collected on sales.
    pub cgst: Money,
    /// State GST collected on sales.
    pub sgst: Money,
    /// Sum of invoice round-off adjustments.
    pub round_off: Money,
    /// Tax-inclusive sales before discounts.
    pub gross: Money,
    /// Discounts applied to completed bills.
    pub discount_total: Money,
    /// Number of completed bills.
    pub bill_count: i64,
    /// Units sold on completed invoice lines.
    pub items_sold: i64,
    /// Average tax-inclusive sales net per completed bill.
    pub average_bill: Money,
    /// Completed-bill totals grouped by payment mode.
    pub payment_split: PaymentSplit,
    /// Total customer refunds in the selected date range.
    pub returns_total: Money,
    /// Number of customer return credit notes.
    pub returns_count: i64,
    /// Posted purchase bill total in the selected date range.
    pub purchases_total: Money,
    /// Number of posted purchase bills.
    pub purchases_count: i64,
    /// Current units on hand across all batches in the branch.
    pub stock_units_on_hand: i64,
    /// Current stock value at recorded landed cost.
    pub stock_value_at_cost: Money,
    /// Current stock value at recorded MRP.
    pub stock_value_at_mrp: Money,
    /// Active medicines whose aggregate on-hand quantity is zero.
    pub out_of_stock_medicine_count: i64,
    /// On-hand units in batches expiring today through 30 days from today.
    pub near_expiry_units: i64,
    /// On-hand units in batches already expired.
    pub expired_units: i64,
    /// Up to five medicines ordered by net sales amount, then units and name.
    pub top_medicines: Vec<DashboardMedicine>,
}

/// Sales and bill totals for one branch or the consolidated tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchSalesSummary {
    /// The branch identity, or `all` for the consolidated row.
    pub branch_id: String,
    /// The branch display name.
    pub branch_name: String,
    /// Number of completed bills.
    pub invoice_count: i64,
    /// Taxable sales value.
    pub taxable: Money,
    /// CGST collected.
    pub cgst: Money,
    /// SGST collected.
    pub sgst: Money,
    /// IGST collected.
    pub igst: Money,
    /// Tax-inclusive sales value.
    pub total: Money,
    /// Payment-mode totals.
    pub payments: PaymentSplit,
}

/// GST totals for one branch and one GST slab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstRateSummary {
    /// Branch identity.
    pub branch_id: String,
    /// Branch display name.
    pub branch_name: String,
    /// GST slab in percent.
    pub rate_percent: i64,
    /// Taxable value at the slab.
    pub taxable: Money,
    /// CGST at the slab.
    pub cgst: Money,
    /// SGST at the slab.
    pub sgst: Money,
    /// IGST at the slab.
    pub igst: Money,
    /// Tax-inclusive value at the slab.
    pub total: Money,
}

/// GST totals for one branch and one HSN/slab combination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstHsnSummary {
    /// Branch identity.
    pub branch_id: String,
    /// Branch display name.
    pub branch_name: String,
    /// HSN classification.
    pub hsn_code: String,
    /// GST slab in percent.
    pub rate_percent: i64,
    /// Units billed.
    pub units: i64,
    /// Taxable value.
    pub taxable: Money,
    /// CGST at the HSN/slab.
    pub cgst: Money,
    /// SGST at the HSN/slab.
    pub sgst: Money,
    /// IGST at the HSN/slab.
    pub igst: Money,
    /// Tax-inclusive value at the HSN/slab.
    pub total: Money,
}

/// Current stock valuation and expiry counts for one branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockSummary {
    /// Branch identity.
    pub branch_id: String,
    /// Branch display name.
    pub branch_name: String,
    /// On-hand value at landed cost.
    pub value_at_cost: Money,
    /// On-hand value at MRP.
    pub value_at_mrp: Money,
    /// Units expiring within the next 90 days.
    pub units_near_expiry: i64,
    /// Units whose expiry date is before today.
    pub units_expired: i64,
}

/// All cross-branch reports returned for a single filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossBranchReport {
    /// The requested filter.
    pub filter: ReportFilter,
    /// One sales row per selected branch.
    pub sales_by_branch: Vec<BranchSalesSummary>,
    /// The sum of the selected branch sales rows.
    pub consolidated_sales: BranchSalesSummary,
    /// GST slabs rolled up per selected branch.
    pub gst_rates: Vec<GstRateSummary>,
    /// HSN rows rolled up per selected branch.
    pub gst_hsn: Vec<GstHsnSummary>,
    /// Stock valuation and expiry counts per selected branch.
    pub stock_by_branch: Vec<StockSummary>,
}

/// Expense total for one daybook category in a trading report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseCategoryTotal {
    /// The stable category code, such as `rent`.
    pub category_code: String,
    /// The staff-facing category label.
    pub label: String,
    /// Total expenses in the category for the period.
    pub amount: Money,
}

/// Trading figures for one branch (or the consolidated tenant total).
///
/// Gross profit is on the ex-GST taxable basis: net taxable sales minus
/// net cost of goods sold. This is a management summary, not a statutory
/// trial balance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchTradingSummary {
    /// The branch identity, or `all` for the consolidated row.
    pub branch_id: String,
    /// The branch display name.
    pub branch_name: String,
    /// Completed bills in the period.
    pub invoice_count: i64,
    /// Credit notes issued in the period.
    pub return_count: i64,
    /// Taxable sales before credit notes.
    pub gross_taxable: Money,
    /// GST collected before credit notes.
    pub gross_gst: Money,
    /// Tax-inclusive sales before credit notes.
    pub gross_total: Money,
    /// Taxable value reversed by credit notes.
    pub credit_taxable: Money,
    /// GST reversed by credit notes.
    pub credit_gst: Money,
    /// Tax-inclusive value reversed by credit notes.
    pub credit_total: Money,
    /// Taxable sales net of credit notes.
    pub net_taxable: Money,
    /// GST collected net of credit notes.
    pub net_gst: Money,
    /// Tax-inclusive sales net of credit notes.
    pub net_total: Money,
    /// Landed cost of goods sold (free units included).
    pub cogs: Money,
    /// Landed cost restored by customer returns.
    pub cogs_reversed: Money,
    /// COGS net of returns.
    pub net_cogs: Money,
    /// Net taxable sales minus net COGS.
    pub gross_profit: Money,
    /// Gross margin in basis points of net taxable sales (0 when none).
    pub gross_margin_bp: i64,
    /// Pre-GST purchase value in the period.
    pub purchases_taxable: Money,
    /// Input tax on those purchases.
    pub purchases_tax: Money,
    /// Purchase bills posted in the period.
    pub purchase_count: i64,
    /// Daybook expenses by category.
    pub expenses: Vec<ExpenseCategoryTotal>,
    /// Total daybook expenses in the period.
    pub total_expenses: Money,
    /// Gross profit minus total expenses.
    pub net_profit: Money,
}

/// A trading report for one filter: per-branch rows plus the consolidated row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradingReport {
    /// The requested filter.
    pub filter: ReportFilter,
    /// One trading row per selected branch.
    pub by_branch: Vec<BranchTradingSummary>,
    /// The sum of the selected branch rows.
    pub consolidated: BranchTradingSummary,
}

#[cfg(test)]
mod tests {
    use super::{ReportError, ReportFilter};
    use crate::BusinessDate;

    #[test]
    fn report_filters_reject_reversed_dates_and_empty_branch_ids() {
        let today = BusinessDate::parse("2026-11-29").unwrap();
        let yesterday = BusinessDate::parse("2026-11-28").unwrap();
        assert_eq!(
            ReportFilter {
                from: today,
                to: yesterday,
                branch_id: None,
            }
            .validate(),
            Err(ReportError::ReversedDateRange)
        );
        assert_eq!(
            ReportFilter {
                from: yesterday,
                to: today,
                branch_id: Some("  ".to_owned()),
            }
            .validate(),
            Err(ReportError::EmptyBranchId)
        );
    }
}
