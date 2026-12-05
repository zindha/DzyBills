//! Day-book entries, expenses, and cash reconciliation.

use core::fmt::{self, Display, Formatter};

use thiserror::Error;

use crate::{BusinessDate, Money};

/// The maximum accepted expense note length.
const MAX_NOTE: usize = 200;

/// A controlled expense category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpenseCategory {
    /// Shop rent.
    Rent,
    /// Staff salary or wages.
    Salary,
    /// Electricity, water, internet.
    Utilities,
    /// Local transport or delivery.
    Transport,
    /// Packaging and counter supplies.
    Supplies,
    /// Repairs and maintenance.
    Maintenance,
    /// Anything else.
    Other,
}

impl ExpenseCategory {
    /// Every category in UI order.
    pub const ALL: [Self; 7] = [
        Self::Rent,
        Self::Salary,
        Self::Utilities,
        Self::Transport,
        Self::Supplies,
        Self::Maintenance,
        Self::Other,
    ];

    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Rent => "rent",
            Self::Salary => "salary",
            Self::Utilities => "utilities",
            Self::Transport => "transport",
            Self::Supplies => "supplies",
            Self::Maintenance => "maintenance",
            Self::Other => "other",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rent => "Rent",
            Self::Salary => "Salary",
            Self::Utilities => "Utilities",
            Self::Transport => "Transport",
            Self::Supplies => "Supplies",
            Self::Maintenance => "Maintenance",
            Self::Other => "Other",
        }
    }

    /// Reads a category from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "rent" => Some(Self::Rent),
            "salary" => Some(Self::Salary),
            "utilities" => Some(Self::Utilities),
            "transport" => Some(Self::Transport),
            "supplies" => Some(Self::Supplies),
            "maintenance" => Some(Self::Maintenance),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

impl Display for ExpenseCategory {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// How an expense was paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExpenseMode {
    /// Paid from the counter cash drawer.
    #[default]
    Cash,
    /// Paid from the bank account.
    Bank,
    /// Paid through a UPI application.
    Upi,
}

impl ExpenseMode {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Bank => "bank",
            Self::Upi => "upi",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cash => "Cash",
            Self::Bank => "Bank",
            Self::Upi => "UPI",
        }
    }

    /// Reads a mode from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "cash" => Some(Self::Cash),
            "bank" => Some(Self::Bank),
            "upi" => Some(Self::Upi),
            _ => None,
        }
    }
}

impl Display for ExpenseMode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// A day-book expense rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DayBookError {
    /// The amount is zero or negative.
    #[error("expense amount must be greater than zero")]
    InvalidAmount,
    /// The note is too long.
    #[error("note must be at most {max} characters")]
    NoteTooLong {
        /// The maximum accepted length.
        max: usize,
    },
    /// The reconciliation amount is negative.
    #[error("cash amount must not be negative")]
    InvalidCashAmount,
    /// The day is already signed off.
    #[error("this day is already signed off; reopen is not supported")]
    DaySignedOff,
}

/// The fields needed to record an expense.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseDraft {
    /// The business date the expense belongs to.
    pub date: BusinessDate,
    /// The category.
    pub category: ExpenseCategory,
    /// The amount paid.
    pub amount: Money,
    /// The payment mode.
    pub mode: ExpenseMode,
    /// An optional note or bill reference.
    pub note: Option<String>,
}

impl ExpenseDraft {
    /// Validates the amount and note.
    ///
    /// # Errors
    ///
    /// Returns [`DayBookError::InvalidAmount`] for zero/negative amounts or
    /// [`DayBookError::NoteTooLong`] for an oversized note.
    pub fn validate(&self) -> Result<(), DayBookError> {
        if self.amount.paise() <= 0 {
            return Err(DayBookError::InvalidAmount);
        }
        if self
            .note
            .as_deref()
            .is_some_and(|note| note.trim().chars().count() > MAX_NOTE)
        {
            return Err(DayBookError::NoteTooLong { max: MAX_NOTE });
        }
        Ok(())
    }
}

/// A saved expense row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseRecord {
    /// The expense identity.
    pub id: String,
    /// The business date.
    pub date: BusinessDate,
    /// The category.
    pub category: ExpenseCategory,
    /// The amount paid.
    pub amount: Money,
    /// The payment mode.
    pub mode: ExpenseMode,
    /// The optional note.
    pub note: Option<String>,
    /// The creation timestamp in Unix seconds.
    pub created_at: i64,
}

/// The kind of one day-book entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayBookKind {
    /// A completed customer sale.
    Sale,
    /// A customer return/credit note.
    CustomerReturn,
    /// A business expense.
    Expense,
    /// A payment to a supplier.
    SupplierPayment,
    /// A posted purchase bill.
    PurchaseBill,
    /// A payment received from a customer account.
    CustomerPayment,
}

impl DayBookKind {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Sale => "sale",
            Self::CustomerReturn => "customer_return",
            Self::Expense => "expense",
            Self::SupplierPayment => "supplier_payment",
            Self::PurchaseBill => "purchase_bill",
            Self::CustomerPayment => "customer_payment",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sale => "Sale",
            Self::CustomerReturn => "Customer return",
            Self::Expense => "Expense",
            Self::SupplierPayment => "Supplier payment",
            Self::PurchaseBill => "Purchase bill",
            Self::CustomerPayment => "Customer payment",
        }
    }

    /// Reads a kind from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "sale" => Some(Self::Sale),
            "customer_return" => Some(Self::CustomerReturn),
            "expense" => Some(Self::Expense),
            "supplier_payment" => Some(Self::SupplierPayment),
            "purchase_bill" => Some(Self::PurchaseBill),
            "customer_payment" => Some(Self::CustomerPayment),
            _ => None,
        }
    }
}

impl Display for DayBookKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// One financial event on a business day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayBookEntry {
    /// The source row identity.
    pub id: String,
    /// The event timestamp in Unix seconds.
    pub occurred_at: i64,
    /// The event kind.
    pub kind: DayBookKind,
    /// A human reference such as an invoice or credit-note number.
    pub reference: String,
    /// An optional customer, supplier, or payee.
    pub party: Option<String>,
    /// An optional tender or mode label.
    pub mode: Option<String>,
    /// The signed amount: receipts positive, payments negative.
    pub amount: Money,
    /// An optional note or reason.
    pub note: Option<String>,
}

/// The saved and derived cash position for one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashReconciliation {
    /// The business date.
    pub date: BusinessDate,
    /// Cash carried in from the previous close.
    pub opening_cash: Money,
    /// Completed cash sales.
    pub cash_sales: Money,
    /// Customer refunds paid in cash.
    pub cash_refunds: Money,
    /// Cash expenses.
    pub cash_expenses: Money,
    /// Supplier payments made in cash.
    pub cash_supplier_payments: Money,
    /// Expected drawer amount.
    pub expected_cash: Money,
    /// The counted drawer amount, when recorded.
    pub counted_cash: Option<Money>,
    /// Counted minus expected, when recorded.
    pub variance: Option<Money>,
    /// The reconciliation note.
    pub note: Option<String>,
    /// The save timestamp in Unix seconds.
    pub reconciled_at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::{
        CashReconciliation, DayBookError, DayBookKind, ExpenseCategory, ExpenseDraft, ExpenseMode,
    };
    use crate::{BusinessDate, Money};

    #[test]
    fn expense_validation_rejects_zero_and_long_notes() {
        let base = ExpenseDraft {
            date: BusinessDate::parse("2026-12-05").unwrap(),
            category: ExpenseCategory::Rent,
            amount: Money::from_paise(100),
            mode: ExpenseMode::Cash,
            note: None,
        };
        assert!(base.validate().is_ok());
        let mut zero = base.clone();
        zero.amount = Money::ZERO;
        assert_eq!(zero.validate(), Err(DayBookError::InvalidAmount));
        let mut long = base;
        long.note = Some("x".repeat(201));
        assert_eq!(long.validate(), Err(DayBookError::NoteTooLong { max: 200 }));
    }

    #[test]
    fn category_mode_and_kind_codes_round_trip() {
        for category in ExpenseCategory::ALL {
            assert_eq!(ExpenseCategory::from_code(category.code()), Some(category));
        }
        for mode in [ExpenseMode::Cash, ExpenseMode::Bank, ExpenseMode::Upi] {
            assert_eq!(ExpenseMode::from_code(mode.code()), Some(mode));
        }
        for kind in [
            DayBookKind::Sale,
            DayBookKind::CustomerReturn,
            DayBookKind::Expense,
            DayBookKind::SupplierPayment,
            DayBookKind::PurchaseBill,
            DayBookKind::CustomerPayment,
        ] {
            assert_eq!(DayBookKind::from_code(kind.code()), Some(kind));
        }
    }

    #[test]
    fn a_reconciliation_keeps_optional_variance() {
        let reconciliation = CashReconciliation {
            date: BusinessDate::parse("2026-12-05").unwrap(),
            opening_cash: Money::from_paise(10_000),
            cash_sales: Money::from_paise(50_000),
            cash_refunds: Money::from_paise(5_000),
            cash_expenses: Money::from_paise(2_000),
            cash_supplier_payments: Money::ZERO,
            expected_cash: Money::from_paise(53_000),
            counted_cash: Some(Money::from_paise(52_500)),
            variance: Some(Money::from_paise(-500)),
            note: Some("short by five".to_owned()),
            reconciled_at: Some(1),
        };
        assert_eq!(reconciliation.variance.unwrap(), Money::from_paise(-500));
    }
}
