//! Customer demand recorded when a medicine cannot be supplied today.

use thiserror::Error;

use crate::BillingError;
use crate::billing::{validate_optional_text, validate_phone};

/// A promise-order validation failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PromiseOrderError {
    /// No medicine name was entered.
    #[error("medicine name is required")]
    MissingMedicineName,
    /// Quantity is outside 1 to 9999.
    #[error("quantity must be between 1 and 9999")]
    InvalidQuantity,
    /// The customer phone is not a 10-digit mobile number.
    #[error("customer phone must be a 10-digit mobile number")]
    InvalidCustomerPhone,
    /// A text field exceeded the supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The longest accepted value.
        max: usize,
    },
}

impl From<BillingError> for PromiseOrderError {
    fn from(error: BillingError) -> Self {
        // The shared validators only ever produce these two variants.
        match error {
            BillingError::FieldTooLong { field, max } => Self::FieldTooLong { field, max },
            _ => Self::InvalidCustomerPhone,
        }
    }
}

/// Customer demand for a medicine that could not be supplied today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromiseOrderDraft {
    /// The requested medicine master, when resolved.
    pub medicine_id: Option<String>,
    /// The medicine name as requested by the customer.
    pub medicine_name: String,
    /// Units the customer asked for.
    pub quantity: i64,
    /// The optional customer master identity.
    pub customer_id: Option<String>,
    /// The optional customer name.
    pub customer_name: Option<String>,
    /// The optional customer mobile number.
    pub customer_phone: Option<String>,
    /// Optional staff notes.
    pub notes: Option<String>,
}

impl PromiseOrderDraft {
    /// Validates the promise before it is stored.
    ///
    /// # Errors
    ///
    /// Returns [`PromiseOrderError::MissingMedicineName`] for a blank name,
    /// [`PromiseOrderError::InvalidQuantity`] outside 1..=9999,
    /// [`PromiseOrderError::InvalidCustomerPhone`] for a malformed phone, or
    /// [`PromiseOrderError::FieldTooLong`] for oversized text fields.
    pub fn validate(&self) -> Result<(), PromiseOrderError> {
        if self.medicine_name.trim().is_empty() {
            return Err(PromiseOrderError::MissingMedicineName);
        }
        if !(1..=9999).contains(&self.quantity) {
            return Err(PromiseOrderError::InvalidQuantity);
        }
        validate_optional_text("medicine name", Some(&self.medicine_name))?;
        validate_optional_text("customer name", self.customer_name.as_deref())?;
        validate_optional_text("notes", self.notes.as_deref())?;
        if let Some(phone) = self.customer_phone.as_deref() {
            validate_phone(phone)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{PromiseOrderDraft, PromiseOrderError};

    fn draft() -> PromiseOrderDraft {
        PromiseOrderDraft {
            medicine_id: None,
            medicine_name: "Dolo 650".to_owned(),
            quantity: 2,
            customer_id: None,
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            notes: None,
        }
    }

    #[test]
    fn a_valid_promise_passes() {
        assert_eq!(draft().validate(), Ok(()));
    }

    #[test]
    fn name_quantity_and_phone_rules_are_enforced() {
        let mut blank = draft();
        blank.medicine_name = "   ".to_owned();
        assert_eq!(
            blank.validate(),
            Err(PromiseOrderError::MissingMedicineName)
        );

        for quantity in [0, -1, 10_000] {
            let mut bad = draft();
            bad.quantity = quantity;
            assert_eq!(
                bad.validate(),
                Err(PromiseOrderError::InvalidQuantity),
                "{quantity}"
            );
        }

        let mut bad_phone = draft();
        bad_phone.customer_phone = Some("12345".to_owned());
        assert_eq!(
            bad_phone.validate(),
            Err(PromiseOrderError::InvalidCustomerPhone)
        );
    }
}
