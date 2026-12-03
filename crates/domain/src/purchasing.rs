//! Suppliers and purchase orders.

use core::fmt::{self, Display, Formatter};
use std::collections::HashSet;

use thiserror::Error;

use crate::{BusinessDate, Money, fiscal_year_label, fiscal_year_start};

/// The maximum length accepted for a supplier or order text field.
const MAX_TEXT_LENGTH: usize = 200;

/// A purchasing rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PurchasingError {
    /// A required text field was empty.
    #[error("{field} is required")]
    RequiredField {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A text field exceeded the supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The longest accepted value.
        max: usize,
    },
    /// A purchase order was submitted without any medicine.
    #[error("add at least one medicine to the purchase order")]
    NoLines,
    /// The same medicine appears on more than one order line.
    #[error("each medicine can appear only once on a purchase order")]
    DuplicateLine,
    /// A line quantity is zero or negative.
    #[error("units must be a whole number greater than zero")]
    InvalidQuantity,
    /// A unit cost is negative.
    #[error("unit cost must not be negative")]
    InvalidPrice,
    /// The optional supplier phone is not a mobile number.
    #[error("supplier phone must be a 10-digit mobile number")]
    InvalidPhone,
    /// The optional supplier GSTIN is not 15 letters or digits.
    #[error("GSTIN must contain 15 letters or digits")]
    InvalidGstin,
    /// The purchase order sequence is below one.
    #[error("purchase order sequence must be at least 1")]
    InvalidSequence,
    /// A supplier payment amount is zero or negative.
    #[error("payment amount must be greater than zero")]
    InvalidPaymentAmount,
}

/// The life cycle state of a purchase order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PurchaseOrderStatus {
    /// Ordered but not yet received.
    #[default]
    Open,
    /// All stock has been received.
    Received,
    /// The order was cancelled.
    Cancelled,
}

impl PurchaseOrderStatus {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Received => "received",
            Self::Cancelled => "cancelled",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Received => "Received",
            Self::Cancelled => "Cancelled",
        }
    }

    /// Reads a status from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "open" => Some(Self::Open),
            "received" => Some(Self::Received),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

impl Display for PurchaseOrderStatus {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// The fields needed to create a supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierDraft {
    /// The supplier trading name.
    pub name: String,
    /// The optional contact phone.
    pub phone: Option<String>,
    /// The optional supplier GSTIN.
    pub gstin: Option<String>,
}

impl SupplierDraft {
    /// Validates the supplier fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), PurchasingError> {
        require_text("supplier name", &self.name)?;
        validate_optional_text("supplier name", Some(&self.name))?;
        validate_optional_text("supplier phone", self.phone.as_deref())?;
        validate_optional_text("supplier GSTIN", self.gstin.as_deref())?;
        if let Some(phone) = self.phone.as_deref() {
            validate_phone(phone)?;
        }
        if let Some(gstin) = self.gstin.as_deref() {
            validate_gstin(gstin)?;
        }
        Ok(())
    }
}

/// One medicine requested on a purchase order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrderLineDraft {
    /// The medicine to order.
    pub medicine_id: String,
    /// Units ordered in dispensing units.
    pub units: i64,
    /// The landed cost of one dispensing unit.
    pub unit_cost: Money,
}

/// The fields needed to create a purchase order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrderDraft {
    /// The supplier identity.
    pub supplier_id: String,
    /// The optional expected delivery date.
    pub expected_on: Option<BusinessDate>,
    /// Optional delivery instructions.
    pub notes: Option<String>,
    /// The medicines to order.
    pub lines: Vec<PurchaseOrderLineDraft>,
}

impl PurchaseOrderDraft {
    /// Validates the purchase order fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), PurchasingError> {
        if self.supplier_id.trim().is_empty() {
            return Err(PurchasingError::RequiredField { field: "supplier" });
        }
        if self.lines.is_empty() {
            return Err(PurchasingError::NoLines);
        }

        let mut seen = HashSet::with_capacity(self.lines.len());
        for line in &self.lines {
            if line.medicine_id.trim().is_empty() {
                return Err(PurchasingError::NoLines);
            }
            if line.units <= 0 {
                return Err(PurchasingError::InvalidQuantity);
            }
            if line.unit_cost.is_negative() {
                return Err(PurchasingError::InvalidPrice);
            }
            if !seen.insert(line.medicine_id.trim()) {
                return Err(PurchasingError::DuplicateLine);
            }
        }

        validate_optional_text("notes", self.notes.as_deref())?;
        Ok(())
    }
}

/// How a supplier payment was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SupplierPaymentMode {
    /// Paid in cash.
    #[default]
    Cash,
    /// Paid by bank transfer.
    Bank,
    /// Paid through a UPI application.
    Upi,
}

impl SupplierPaymentMode {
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

    /// Reads a payment mode from its stable code.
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

impl Display for SupplierPaymentMode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// The fields needed to record a payment to a supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierPaymentDraft {
    /// The supplier identity.
    pub supplier_id: String,
    /// The optional purchase order the payment settles.
    pub purchase_order_id: Option<String>,
    /// The amount paid.
    pub amount: Money,
    /// How the payment was made.
    pub mode: SupplierPaymentMode,
    /// The optional bank or UPI reference.
    pub reference: Option<String>,
    /// The day the payment was made.
    pub paid_on: BusinessDate,
    /// Optional notes about the payment.
    pub notes: Option<String>,
}

impl SupplierPaymentDraft {
    /// Validates the supplier payment fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), PurchasingError> {
        if self.supplier_id.trim().is_empty() {
            return Err(PurchasingError::RequiredField { field: "supplier" });
        }
        if self.amount.paise() <= 0 {
            return Err(PurchasingError::InvalidPaymentAmount);
        }
        validate_optional_text("payment reference", self.reference.as_deref())?;
        validate_optional_text("payment notes", self.notes.as_deref())?;
        Ok(())
    }
}

/// Builds a purchase order number such as `PO/26-27/0001`.
///
/// # Errors
///
/// Returns [`PurchasingError::InvalidSequence`] for a sequence below one.
pub fn format_purchase_order_number(
    date: BusinessDate,
    sequence: i64,
) -> Result<String, PurchasingError> {
    if sequence < 1 {
        return Err(PurchasingError::InvalidSequence);
    }
    let label = fiscal_year_label(fiscal_year_start(date));
    Ok(format!("PO/{label}/{sequence:04}"))
}

fn require_text(field: &'static str, value: &str) -> Result<(), PurchasingError> {
    if value.trim().is_empty() {
        return Err(PurchasingError::RequiredField { field });
    }
    Ok(())
}

fn validate_optional_text(field: &'static str, value: Option<&str>) -> Result<(), PurchasingError> {
    let Some(text) = value else {
        return Ok(());
    };
    if text.trim().chars().count() > MAX_TEXT_LENGTH {
        return Err(PurchasingError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

fn validate_phone(phone: &str) -> Result<(), PurchasingError> {
    let trimmed = phone.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let valid = trimmed.len() == 10
        && trimmed.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(trimmed.as_bytes().first(), Some(b'6'..=b'9'));
    if !valid {
        return Err(PurchasingError::InvalidPhone);
    }
    Ok(())
}

fn validate_gstin(gstin: &str) -> Result<(), PurchasingError> {
    let trimmed = gstin.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.len() != 15 || !trimmed.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(PurchasingError::InvalidGstin);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::Money;

    use super::{
        PurchaseOrderDraft, PurchaseOrderLineDraft, PurchaseOrderStatus, PurchasingError,
        SupplierDraft, SupplierPaymentDraft, SupplierPaymentMode, format_purchase_order_number,
    };

    fn date(text: &str) -> crate::BusinessDate {
        crate::BusinessDate::parse(text).unwrap()
    }

    fn order() -> PurchaseOrderDraft {
        PurchaseOrderDraft {
            supplier_id: "supplier-1".to_owned(),
            expected_on: Some(date("2026-12-05")),
            notes: Some("Deliver before noon".to_owned()),
            lines: vec![PurchaseOrderLineDraft {
                medicine_id: "medicine-1".to_owned(),
                units: 100,
                unit_cost: Money::from_paise(12_500),
            }],
        }
    }

    #[test]
    fn a_complete_supplier_is_accepted() {
        let draft = SupplierDraft {
            name: "Chennai Pharma Distributors".to_owned(),
            phone: Some("9876543210".to_owned()),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
        };

        assert_eq!(draft.validate(), Ok(()));
    }

    #[test]
    fn suppliers_reject_bad_phone_and_gstin() {
        let mut draft = SupplierDraft {
            name: "Distributor".to_owned(),
            phone: Some("12345".to_owned()),
            gstin: None,
        };
        assert_eq!(draft.validate(), Err(PurchasingError::InvalidPhone));

        draft.phone = None;
        draft.gstin = Some("33ABCDE".to_owned());
        assert_eq!(draft.validate(), Err(PurchasingError::InvalidGstin));

        draft.name = "  ".to_owned();
        draft.gstin = None;
        assert_eq!(
            draft.validate(),
            Err(PurchasingError::RequiredField {
                field: "supplier name"
            })
        );
    }

    #[test]
    fn a_complete_purchase_order_is_accepted() {
        assert_eq!(order().validate(), Ok(()));
    }

    #[test]
    fn purchase_orders_need_unique_positive_lines() {
        let mut draft = order();
        draft.lines.clear();
        assert_eq!(draft.validate(), Err(PurchasingError::NoLines));

        let mut draft = order();
        draft.lines.push(draft.lines[0].clone());
        assert_eq!(draft.validate(), Err(PurchasingError::DuplicateLine));

        let mut draft = order();
        draft.lines[0].units = 0;
        assert_eq!(draft.validate(), Err(PurchasingError::InvalidQuantity));

        let mut draft = order();
        draft.lines[0].unit_cost = Money::from_paise(-1);
        assert_eq!(draft.validate(), Err(PurchasingError::InvalidPrice));

        let mut draft = order();
        draft.supplier_id.clear();
        assert_eq!(
            draft.validate(),
            Err(PurchasingError::RequiredField { field: "supplier" })
        );
    }

    #[test]
    fn purchase_order_numbers_follow_the_fiscal_year() {
        assert_eq!(
            format_purchase_order_number(date("2026-03-31"), 7).unwrap(),
            "PO/25-26/0007"
        );
        assert_eq!(
            format_purchase_order_number(date("2026-04-01"), 1).unwrap(),
            "PO/26-27/0001"
        );
        assert_eq!(
            format_purchase_order_number(date("2026-04-01"), 0),
            Err(PurchasingError::InvalidSequence)
        );
    }

    #[test]
    fn purchase_order_statuses_round_trip_through_codes() {
        assert_eq!(PurchaseOrderStatus::Open.code(), "open");
        assert_eq!(
            PurchaseOrderStatus::from_code("received"),
            Some(PurchaseOrderStatus::Received)
        );
        assert_eq!(PurchaseOrderStatus::from_code("unknown"), None);
    }

    fn payment() -> SupplierPaymentDraft {
        SupplierPaymentDraft {
            supplier_id: "supplier-1".to_owned(),
            purchase_order_id: Some("order-1".to_owned()),
            amount: Money::from_paise(1_250_000),
            mode: SupplierPaymentMode::Bank,
            reference: Some("NEFT-8821".to_owned()),
            paid_on: date("2026-11-28"),
            notes: Some("Against PO/26-27/0001".to_owned()),
        }
    }

    #[test]
    fn a_complete_supplier_payment_is_accepted() {
        assert_eq!(payment().validate(), Ok(()));
    }

    #[test]
    fn supplier_payments_need_a_positive_amount() {
        let mut draft = payment();
        draft.amount = Money::ZERO;
        assert_eq!(draft.validate(), Err(PurchasingError::InvalidPaymentAmount));

        draft.amount = Money::from_paise(-1);
        assert_eq!(draft.validate(), Err(PurchasingError::InvalidPaymentAmount));

        draft.amount = Money::from_paise(1);
        draft.supplier_id.clear();
        assert_eq!(
            draft.validate(),
            Err(PurchasingError::RequiredField { field: "supplier" })
        );
    }

    #[test]
    fn supplier_payment_modes_round_trip_through_codes() {
        assert_eq!(SupplierPaymentMode::Bank.code(), "bank");
        assert_eq!(
            SupplierPaymentMode::from_code("upi"),
            Some(SupplierPaymentMode::Upi)
        );
        assert_eq!(SupplierPaymentMode::from_code("cheque"), None);
    }
}
