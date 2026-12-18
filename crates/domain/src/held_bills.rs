//! Durable held (draft) bills saved at the counter and resumed later.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{BillingError, InvoiceDraft, Money, PaymentMode, SaleLineDraft, TenderDraft};

/// A held-bill validation failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HeldBillError {
    /// A held bill contains no medicine lines.
    #[error("add at least one medicine to the held bill")]
    NoLines,
    /// A held bill exceeds the supported line count.
    #[error("a held bill must contain at most 1000 lines")]
    TooManyLines,
    /// The stored payment mode code is not supported.
    #[error("held bill payment mode is not supported")]
    InvalidPaymentMode,
    /// Loyalty points to redeem are negative.
    #[error("loyalty points must be zero or more")]
    InvalidLoyaltyPoints,
    /// A line, customer or prescription field failed bill validation.
    #[error(transparent)]
    Billing(#[from] BillingError),
}

/// One medicine line on a held bill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldBillLineDraft {
    /// The medicine to dispense.
    pub medicine_id: String,
    /// Units requested in dispensing units.
    pub units: i64,
    /// The line discount in basis points, where 10,000 means 100%.
    pub discount_bp: u16,
}

/// One split-tender portion stored on a held bill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldBillTender {
    /// How this portion was paid, as a stable payment-mode code.
    pub mode_code: String,
    /// Amount paid with this mode, in integer paise.
    pub amount_paise: i64,
}

/// A counter bill saved for later resumption.
///
/// Quantities and prices are re-quoted when the bill resumes; nothing in
/// this snapshot reserves stock or fixes a price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldBillDraft {
    /// The optional customer master identity.
    pub customer_id: Option<String>,
    /// The optional customer name as entered.
    pub customer_name: Option<String>,
    /// The optional customer mobile number as entered.
    pub customer_phone: Option<String>,
    /// The optional patient address as entered.
    pub patient_address: Option<String>,
    /// The optional referral doctor master identity.
    pub doctor_id: Option<String>,
    /// The optional prescriber name as entered.
    pub doctor_name: Option<String>,
    /// The optional prescriber registration number as entered.
    pub prescriber_registration_number: Option<String>,
    /// The optional prescription number as entered.
    pub prescription_number: Option<String>,
    /// The optional place-of-supply state code as entered.
    pub place_of_supply_state: Option<String>,
    /// How the customer pays, as a stable payment-mode code.
    pub payment_mode_code: String,
    /// Loyalty points the cashier entered for redemption.
    pub loyalty_points: i64,
    /// Split tenders entered at the counter. Empty keeps single-mode.
    #[serde(default)]
    pub tenders: Vec<HeldBillTender>,
    /// The medicines on the bill.
    pub lines: Vec<HeldBillLineDraft>,
}

impl HeldBillDraft {
    /// The payment mode, when the stored code is supported.
    #[must_use]
    pub fn payment_mode(&self) -> Option<PaymentMode> {
        PaymentMode::from_code(&self.payment_mode_code)
    }

    /// Validates the held bill with the same field rules as a live bill.
    ///
    /// # Errors
    ///
    /// Returns [`HeldBillError::NoLines`] or
    /// [`HeldBillError::TooManyLines`] for line-count problems,
    /// [`HeldBillError::InvalidPaymentMode`] for an unknown payment code,
    /// [`HeldBillError::InvalidLoyaltyPoints`] for negative points, or a
    /// wrapped bill validation error for line/customer/prescription fields.
    pub fn validate(&self) -> Result<(), HeldBillError> {
        if self.lines.is_empty() {
            return Err(HeldBillError::NoLines);
        }
        if self.lines.len() > 1000 {
            return Err(HeldBillError::TooManyLines);
        }
        let Some(payment_mode) = self.payment_mode() else {
            return Err(HeldBillError::InvalidPaymentMode);
        };
        if self.loyalty_points < 0 {
            return Err(HeldBillError::InvalidLoyaltyPoints);
        }
        let mut tenders = Vec::with_capacity(self.tenders.len());
        for tender in &self.tenders {
            let Some(mode) = PaymentMode::from_code(&tender.mode_code)
                .filter(|parsed| parsed.code() == tender.mode_code)
            else {
                return Err(HeldBillError::InvalidPaymentMode);
            };
            tenders.push(TenderDraft {
                mode,
                amount: Money::from_paise(tender.amount_paise),
            });
        }
        let invoice = InvoiceDraft {
            customer_id: self.customer_id.clone(),
            customer_name: self.customer_name.clone(),
            customer_phone: self.customer_phone.clone(),
            patient_address: self.patient_address.clone(),
            doctor_name: self.doctor_name.clone(),
            prescriber_registration_number: self.prescriber_registration_number.clone(),
            prescription_number: self.prescription_number.clone(),
            payment_mode,
            tenders,
            lines: self
                .lines
                .iter()
                .map(|line| SaleLineDraft {
                    medicine_id: line.medicine_id.clone(),
                    units: line.units,
                    discount_bp: line.discount_bp,
                })
                .collect(),
        };
        invoice.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{HeldBillDraft, HeldBillError, HeldBillLineDraft};

    fn draft() -> HeldBillDraft {
        HeldBillDraft {
            customer_id: Some("customer-1".to_owned()),
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            patient_address: None,
            doctor_id: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            place_of_supply_state: Some("33".to_owned()),
            payment_mode_code: "cash".to_owned(),
            loyalty_points: 0,
            tenders: Vec::new(),
            lines: vec![HeldBillLineDraft {
                medicine_id: "med-1".to_owned(),
                units: 2,
                discount_bp: 500,
            }],
        }
    }

    #[test]
    fn valid_draft_passes() {
        assert_eq!(draft().validate(), Ok(()));
    }

    #[test]
    fn line_count_and_field_rules_are_enforced() {
        let mut empty = draft();
        empty.lines.clear();
        assert_eq!(empty.validate(), Err(HeldBillError::NoLines));

        let mut many = draft();
        many.lines = (0..1001)
            .map(|index| HeldBillLineDraft {
                medicine_id: format!("med-{index}"),
                units: 1,
                discount_bp: 0,
            })
            .collect();
        assert_eq!(many.validate(), Err(HeldBillError::TooManyLines));

        let mut duplicate = draft();
        duplicate.lines.push(duplicate.lines[0].clone());
        assert!(matches!(
            duplicate.validate(),
            Err(HeldBillError::Billing(_))
        ));

        let mut zero_units = draft();
        zero_units.lines[0].units = 0;
        assert!(matches!(
            zero_units.validate(),
            Err(HeldBillError::Billing(_))
        ));

        let mut bad_discount = draft();
        bad_discount.lines[0].discount_bp = 10_001;
        assert!(matches!(
            bad_discount.validate(),
            Err(HeldBillError::Billing(_))
        ));
    }

    #[test]
    fn split_tenders_are_validated_like_bill_tenders() {
        use super::HeldBillTender;
        use crate::{BillingError, PaymentMode};

        let mut split = draft();
        split.tenders = vec![
            HeldBillTender {
                mode_code: "cash".to_owned(),
                amount_paise: 600,
            },
            HeldBillTender {
                mode_code: "upi".to_owned(),
                amount_paise: 400,
            },
        ];
        assert_eq!(split.validate(), Ok(()));

        let mut wrong_main = draft();
        wrong_main.tenders = vec![HeldBillTender {
            mode_code: "upi".to_owned(),
            amount_paise: 100,
        }];
        assert_eq!(
            wrong_main.validate(),
            Err(HeldBillError::Billing(BillingError::TenderModeMismatch))
        );

        let mut zero = draft();
        zero.tenders = vec![HeldBillTender {
            mode_code: "cash".to_owned(),
            amount_paise: 0,
        }];
        assert_eq!(
            zero.validate(),
            Err(HeldBillError::Billing(BillingError::InvalidTenderAmount))
        );
        assert_eq!(PaymentMode::Cash.code(), "cash");
    }

    #[test]
    fn payment_code_loyalty_and_phone_are_checked() {
        let mut bad_payment = draft();
        bad_payment.payment_mode_code = "cheque".to_owned();
        assert_eq!(
            bad_payment.validate(),
            Err(HeldBillError::InvalidPaymentMode)
        );

        let mut bad_loyalty = draft();
        bad_loyalty.loyalty_points = -1;
        assert_eq!(
            bad_loyalty.validate(),
            Err(HeldBillError::InvalidLoyaltyPoints)
        );

        let mut bad_phone = draft();
        bad_phone.customer_phone = Some("12345".to_owned());
        assert!(matches!(
            bad_phone.validate(),
            Err(HeldBillError::Billing(_))
        ));
    }
}
