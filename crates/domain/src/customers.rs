//! Customer master, credit (udhaar) ledger, outstanding balances, and statements.

use core::fmt::{self, Display, Formatter};
use std::collections::HashSet;

use thiserror::Error;

use crate::Money;

/// The maximum length accepted for a customer text field.
const MAX_TEXT_LENGTH: usize = 200;

/// A customer rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CustomerError {
    /// A customer name is empty or too long.
    #[error("customer name must be 1-{max} characters")]
    InvalidName {
        /// The longest accepted name.
        max: usize,
    },
    /// A phone number is not a 10-digit Indian mobile number.
    #[error("customer phone must be a 10-digit mobile number or empty")]
    InvalidPhone,
    /// A text field exceeded the supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The longest accepted value.
        max: usize,
    },
    /// A GSTIN is not the 15-character format used by registered customers.
    #[error("GSTIN must be 15 characters of digits and letters")]
    InvalidGstin,
    /// The trade discount is outside 0–50%.
    #[error("trade discount must be between 0 and 50 percent")]
    InvalidTradeDiscount,
    /// The credit limit is negative.
    #[error("credit limit must be zero or more")]
    InvalidCreditLimit,
    /// A payment is zero or negative.
    #[error("payment must be a whole rupee amount greater than zero")]
    InvalidPayment,
    /// A credit purchase is not the invoice the ledger entry claims.
    #[error("credit purchase entry needs the invoice it was posted from")]
    InvoiceRequired,
}

/// The direction of one customer ledger entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomerLedgerKind {
    /// A sale posted to the account; increases the outstanding balance.
    CreditPurchase,
    /// A payment received; decreases the outstanding balance.
    Payment,
    /// A credit-note reversal for returned credit goods.
    CreditReturn,
    /// A migrated opening balance carried in from a previous billing system.
    Opening,
}

impl CustomerLedgerKind {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::CreditPurchase => "credit_purchase",
            Self::Payment => "payment",
            Self::CreditReturn => "credit_return",
            Self::Opening => "opening",
        }
    }

    /// The sign this entry contributes to the outstanding balance.
    #[must_use]
    pub const fn signed(self, amount_paise: i64) -> i64 {
        match self {
            Self::CreditPurchase | Self::Opening => amount_paise,
            Self::Payment | Self::CreditReturn => -amount_paise,
        }
    }

    /// Reads a ledger kind from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "credit_purchase" => Some(Self::CreditPurchase),
            "payment" => Some(Self::Payment),
            "credit_return" => Some(Self::CreditReturn),
            "opening" => Some(Self::Opening),
            _ => None,
        }
    }
}

impl Display for CustomerLedgerKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::CreditPurchase => "Credit sale",
            Self::Payment => "Payment",
            Self::CreditReturn => "Credit return",
            Self::Opening => "Opening balance",
        };
        formatter.write_str(label)
    }
}

/// Outstanding split by how long the unpaid entry has been open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CustomerAgeing {
    /// Not yet 31 days old.
    pub current: Money,
    /// 31 to 60 days old.
    pub thirty_one_to_sixty: Money,
    /// 61 days old or more.
    pub sixty_plus: Money,
}

impl CustomerAgeing {
    /// The full outstanding balance across all buckets.
    #[must_use]
    pub const fn total(self) -> Money {
        Money::from_paise(
            self.current.paise() + self.thirty_one_to_sixty.paise() + self.sixty_plus.paise(),
        )
    }
}

/// The commercial channel for a customer account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CustomerKind {
    /// Walk-in or patient retail.
    #[default]
    Retail,
    /// Wholesale / distributor account.
    Wholesale,
}

impl CustomerKind {
    /// Returns the stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Retail => "retail",
            Self::Wholesale => "wholesale",
        }
    }

    /// Reads a kind from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "retail" => Some(Self::Retail),
            "wholesale" => Some(Self::Wholesale),
            _ => None,
        }
    }

    /// Returns the display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Retail => "Retail",
            Self::Wholesale => "Wholesale",
        }
    }
}

/// The fields needed to create or update a customer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomerDraft {
    /// The customer's display name.
    pub name: String,
    /// The optional 10-digit mobile number. An empty string clears the phone.
    pub phone: String,
    /// The optional address.
    pub address: Option<String>,
    /// The optional GSTIN for customers who buy for a business.
    pub gstin: Option<String>,
    /// Retail or wholesale account.
    pub kind: CustomerKind,
    /// Trade discount in basis points for wholesale accounts.
    pub trade_discount_bp: u16,
    /// Optional credit limit in paise.
    pub credit_limit: Option<crate::Money>,
    /// Optional minimum wholesale bill value in paise.
    pub minimum_order: Option<crate::Money>,
    /// Whether the account is active.
    pub is_active: bool,
}

impl CustomerDraft {
    /// Validates the draft before it reaches storage.
    ///
    /// # Errors
    ///
    /// Returns the first invalid field found.
    pub fn validate(&self) -> Result<(), CustomerError> {
        let name = self.name.trim();
        let name_chars = name.chars().count();
        if name.is_empty() || name_chars > MAX_TEXT_LENGTH {
            return Err(CustomerError::InvalidName {
                max: MAX_TEXT_LENGTH,
            });
        }

        validate_phone(&self.phone)?;
        validate_optional_text("address", self.address.as_deref())?;

        if let Some(gstin) = self.gstin.as_deref() {
            validate_gstin(gstin)?;
        }
        if self.trade_discount_bp > 5_000 {
            return Err(CustomerError::InvalidTradeDiscount);
        }
        if self.credit_limit.is_some_and(|limit| limit.paise() < 0) {
            return Err(CustomerError::InvalidCreditLimit);
        }
        if self.minimum_order.is_some_and(|value| value.paise() < 0) {
            return Err(CustomerError::InvalidCreditLimit);
        }

        Ok(())
    }
}

/// A saved customer record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerRecord {
    /// The customer identity.
    pub id: String,
    /// The customer's display name.
    pub name: String,
    /// The phone number, empty when not supplied.
    pub phone: String,
    /// The optional address.
    pub address: Option<String>,
    /// The optional GSTIN.
    pub gstin: Option<String>,
    /// Retail or wholesale account.
    pub kind: CustomerKind,
    /// Trade discount in basis points.
    pub trade_discount_bp: u16,
    /// Optional credit limit in paise.
    pub credit_limit: Option<crate::Money>,
    /// Optional minimum wholesale bill value in paise.
    pub minimum_order: Option<crate::Money>,
    /// Whether the account is active.
    pub is_active: bool,
    /// The created timestamp in Unix seconds.
    pub created_at: i64,
}

/// One line of a customer account history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerLedgerEntry {
    /// The ledger entry identity.
    pub id: String,
    /// Whether the entry is a credit sale or a payment.
    pub kind: CustomerLedgerKind,
    /// The absolute amount in paise.
    pub amount: crate::Money,
    /// The optional invoice number this credit sale came from.
    pub invoice_number: Option<String>,
    /// The optional payment note.
    pub note: Option<String>,
    /// The entry timestamp in Unix seconds.
    pub created_at: i64,
    /// The signed effect on the outstanding balance in paise.
    pub signed_effect: i64,
}

/// The outstanding balance and a bounded slice of account history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerStatement {
    /// The customer this statement belongs to.
    pub customer: CustomerRecord,
    /// The outstanding balance in paise; positive means the customer owes.
    pub outstanding: crate::Money,
    /// The account entries, newest first.
    pub entries: Vec<CustomerLedgerEntry>,
    /// The total entries on the account, including any not returned.
    pub total_entries: i64,
    /// Zero-based page number.
    pub page: u32,
    /// Maximum entries returned per page.
    pub page_size: u32,
    /// Whether more entries exist after this page.
    pub has_more: bool,
}

fn validate_phone(phone: &str) -> Result<(), CustomerError> {
    let trimmed = phone.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let valid = trimmed.len() == 10
        && trimmed.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(trimmed.as_bytes().first(), Some(b'6'..=b'9'));
    if !valid {
        return Err(CustomerError::InvalidPhone);
    }
    Ok(())
}

fn validate_gstin(gstin: &str) -> Result<(), CustomerError> {
    let trimmed = gstin.trim();
    let valid = trimmed.len() == 15 && trimmed.bytes().all(|byte| byte.is_ascii_alphanumeric());
    if !valid {
        return Err(CustomerError::InvalidGstin);
    }
    Ok(())
}

fn validate_optional_text(field: &'static str, value: Option<&str>) -> Result<(), CustomerError> {
    let Some(text) = value else {
        return Ok(());
    };
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(CustomerError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

/// Deduplicates a set of phone numbers, returning the number of unique phones.
///
/// Useful to callers that batch-create customers from an import and want a
/// single pass over uniqueness instead of a database round-trip per row.
#[must_use]
pub fn unique_phones<'a, I>(phones: I) -> usize
where
    I: IntoIterator<Item = &'a str>,
{
    let mut seen = HashSet::new();
    for phone in phones {
        let trimmed = phone.trim();
        if !trimmed.is_empty() {
            seen.insert(trimmed.to_owned());
        }
    }
    seen.len()
}

#[cfg(test)]
mod tests {
    use crate::Money;

    use super::{CustomerDraft, CustomerError, CustomerKind, CustomerLedgerKind, unique_phones};

    fn draft() -> CustomerDraft {
        CustomerDraft {
            name: "Arun Kumar".to_owned(),
            phone: "9876543210".to_owned(),
            address: Some("12 Anna Salai, Chennai".to_owned()),
            gstin: None,
            kind: CustomerKind::Retail,
            trade_discount_bp: 0,
            credit_limit: None,
            minimum_order: None,
            is_active: true,
        }
    }

    #[test]
    fn a_valid_customer_is_accepted() {
        assert_eq!(draft().validate(), Ok(()));
    }

    #[test]
    fn blank_and_too_long_names_are_rejected() {
        let mut blank = draft();
        blank.name = "   ".to_owned();
        assert_eq!(
            blank.validate(),
            Err(CustomerError::InvalidName { max: 200 })
        );

        let mut long = draft();
        long.name = "x".repeat(201);
        assert_eq!(
            long.validate(),
            Err(CustomerError::InvalidName { max: 200 })
        );
    }

    #[test]
    fn phones_must_be_ten_digit_mobiles_or_empty() {
        let mut landline = draft();
        landline.phone = "0112345678".to_owned();
        assert_eq!(landline.validate(), Err(CustomerError::InvalidPhone));

        let mut short = draft();
        short.phone = "98765".to_owned();
        assert_eq!(short.validate(), Err(CustomerError::InvalidPhone));

        let mut empty = draft();
        empty.phone = String::new();
        assert_eq!(empty.validate(), Ok(()));
    }

    #[test]
    fn gstin_must_be_fifteen_alphanumeric_characters() {
        let mut bad = draft();
        bad.gstin = Some("33ABCDE1234F1Z".to_owned());
        assert_eq!(bad.validate(), Err(CustomerError::InvalidGstin));

        let mut good = draft();
        good.gstin = Some("33ABCDE1234F1Z5".to_owned());
        assert_eq!(good.validate(), Ok(()));
    }

    #[test]
    fn long_address_is_rejected() {
        let mut long = draft();
        long.address = Some("x".repeat(201));
        assert_eq!(
            long.validate(),
            Err(CustomerError::FieldTooLong {
                field: "address",
                max: 200
            })
        );
    }

    #[test]
    fn ledger_kinds_round_trip_through_codes() {
        assert_eq!(
            CustomerLedgerKind::from_code("credit_purchase"),
            Some(CustomerLedgerKind::CreditPurchase)
        );
        assert_eq!(
            CustomerLedgerKind::from_code("payment"),
            Some(CustomerLedgerKind::Payment)
        );
        assert_eq!(
            CustomerLedgerKind::from_code("credit_return"),
            Some(CustomerLedgerKind::CreditReturn)
        );
        assert_eq!(CustomerLedgerKind::from_code("refund"), None);
    }

    #[test]
    fn ledger_signs_match_the_direction() {
        assert_eq!(CustomerLedgerKind::CreditPurchase.signed(12_345), 12_345);
        assert_eq!(CustomerLedgerKind::Payment.signed(12_345), -12_345);
        assert_eq!(CustomerLedgerKind::CreditReturn.signed(12_345), -12_345);
    }

    #[test]
    fn ledger_labels_are_user_facing() {
        assert_eq!(
            CustomerLedgerKind::CreditPurchase.to_string(),
            "Credit sale"
        );
        assert_eq!(CustomerLedgerKind::Payment.to_string(), "Payment");
        assert_eq!(
            CustomerLedgerKind::CreditReturn.to_string(),
            "Credit return"
        );
    }

    #[test]
    fn unique_phones_counts_non_empty_distinct_values() {
        assert_eq!(
            unique_phones(["9876543210", " 9876543210 ", "", "9123456780"]),
            2
        );
        assert_eq!(unique_phones(["", "   "]), 0);
        assert_eq!(unique_phones(std::iter::empty::<&str>()), 0);
    }

    #[test]
    fn money_is_available_through_the_module() {
        // Sanity: the module re-exports the shared money type used by records.
        assert_eq!(Money::ZERO.paise(), 0);
    }
}
