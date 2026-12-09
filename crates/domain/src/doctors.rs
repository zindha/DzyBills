//! Doctor master, referral commission, and payout rules.

use core::fmt::{self, Display, Formatter};

use thiserror::Error;

use crate::{BusinessDate, Money};

/// A doctor master or payout rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DoctorError {
    /// A required field is empty.
    #[error("{field} is required")]
    RequiredField {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A text field exceeded its supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The longest accepted value.
        max: usize,
    },
    /// A phone number is not a 10-digit Indian mobile number.
    #[error("doctor phone must be a 10-digit mobile number or empty")]
    InvalidPhone,
    /// The commission rate is outside the supported range.
    #[error("commission must be between 0 and 50 percent")]
    InvalidCommission,
    /// A payout amount is zero or negative.
    #[error("payout amount must be greater than zero")]
    InvalidPayout,
}

/// The fields needed to create or update a doctor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DoctorDraft {
    /// The doctor's display name.
    pub name: String,
    /// The optional council registration number.
    pub registration_number: String,
    /// The optional specialty.
    pub specialty: String,
    /// The optional 10-digit mobile number.
    pub phone: String,
    /// Referral commission in basis points, where 10,000 is 100%.
    pub commission_bp: u16,
    /// Whether the doctor can be selected on new bills.
    pub is_active: bool,
}

impl DoctorDraft {
    /// Validates the doctor master fields.
    ///
    /// # Errors
    ///
    /// Returns the first invalid field.
    pub fn validate(&self) -> Result<(), DoctorError> {
        if self.name.trim().is_empty() {
            return Err(DoctorError::RequiredField {
                field: "doctor name",
            });
        }
        for (field, value, max) in [
            ("doctor name", self.name.as_str(), 120),
            ("registration number", self.registration_number.as_str(), 60),
            ("specialty", self.specialty.as_str(), 120),
            ("doctor phone", self.phone.as_str(), 20),
        ] {
            if value.trim().chars().count() > max {
                return Err(DoctorError::FieldTooLong { field, max });
            }
        }
        let phone = self.phone.trim();
        let phone_is_absent = phone.is_empty();
        let phone_is_valid = phone.len() == 10
            && phone.bytes().all(|byte| byte.is_ascii_digit())
            && matches!(phone.as_bytes().first(), Some(b'6'..=b'9'));
        if !phone_is_absent && !phone_is_valid {
            return Err(DoctorError::InvalidPhone);
        }
        if self.commission_bp > 5_000 {
            return Err(DoctorError::InvalidCommission);
        }
        Ok(())
    }

    /// Returns a label such as `Dr. Priya · TN-MC-1234`.
    #[must_use]
    pub fn label(&self) -> String {
        match self.registration_number.trim() {
            "" => format!("Dr. {}", self.name.trim()),
            registration => format!("Dr. {} · {registration}", self.name.trim()),
        }
    }
}

/// A saved doctor master.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorRecord {
    /// The doctor identity.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The optional council registration number.
    pub registration_number: String,
    /// The optional specialty.
    pub specialty: String,
    /// The optional mobile number.
    pub phone: String,
    /// Referral commission in basis points.
    pub commission_bp: u16,
    /// Whether the doctor is active.
    pub is_active: bool,
    /// Creation timestamp in Unix seconds.
    pub created_at: i64,
}

/// A doctor's all-time referral commission position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorSummary {
    /// The doctor identity.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The optional council registration number.
    pub registration_number: String,
    /// Referral commission in basis points.
    pub commission_bp: u16,
    /// Whether the doctor is active.
    pub is_active: bool,
    /// Commission earned on invoices minus reversals on returns.
    pub earned: Money,
    /// Payouts recorded.
    pub paid: Money,
    /// Earned minus paid.
    pub outstanding: Money,
}

/// How a doctor commission payout was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoctorPayoutMode {
    /// Cash.
    #[default]
    Cash,
    /// Bank transfer.
    Bank,
    /// UPI.
    Upi,
}

impl DoctorPayoutMode {
    /// Returns the stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Bank => "bank",
            Self::Upi => "upi",
        }
    }

    /// Returns the display label.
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

impl Display for DoctorPayoutMode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// The fields needed to pay referral commission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorPayoutDraft {
    /// The doctor receiving the payout.
    pub doctor_id: String,
    /// The amount paid.
    pub amount: Money,
    /// The payment mode.
    pub mode: DoctorPayoutMode,
    /// An optional bank/UPI reference.
    pub reference: Option<String>,
    /// An optional note.
    pub note: Option<String>,
    /// The business date of the payout.
    pub paid_on: BusinessDate,
}

impl DoctorPayoutDraft {
    /// Validates the payout amount and text.
    ///
    /// # Errors
    ///
    /// Returns [`DoctorError::InvalidPayout`] for a non-positive amount or
    /// [`DoctorError::FieldTooLong`] for oversized reference/note text.
    pub fn validate(&self) -> Result<(), DoctorError> {
        if self.doctor_id.trim().is_empty() {
            return Err(DoctorError::RequiredField { field: "doctor" });
        }
        if self.amount.paise() <= 0 {
            return Err(DoctorError::InvalidPayout);
        }
        for (field, value) in [
            ("payout reference", self.reference.as_deref()),
            ("payout note", self.note.as_deref()),
        ] {
            if value.is_some_and(|text| text.trim().chars().count() > 200) {
                return Err(DoctorError::FieldTooLong { field, max: 200 });
            }
        }
        Ok(())
    }
}

/// Rounds a referral commission on an after-discount taxable amount.
#[must_use]
pub fn commission_amount(basis: Money, rate_bp: u16) -> Money {
    if basis.paise() <= 0 || rate_bp == 0 {
        return Money::ZERO;
    }
    let numerator = i128::from(basis.paise()) * i128::from(rate_bp) + 5_000;
    let paise = i64::try_from(numerator / 10_000).unwrap_or(i64::MAX);
    Money::from_paise(paise)
}

#[cfg(test)]
mod tests {
    use super::{DoctorDraft, DoctorError, DoctorPayoutDraft, DoctorPayoutMode, commission_amount};
    use crate::{BusinessDate, Money};

    fn draft() -> DoctorDraft {
        DoctorDraft {
            name: "Priya".to_owned(),
            registration_number: "TN-MC-1234".to_owned(),
            specialty: "General medicine".to_owned(),
            phone: "9876543210".to_owned(),
            commission_bp: 500,
            is_active: true,
        }
    }

    #[test]
    fn commission_rounds_to_nearest_paise_and_ignores_zero() {
        assert_eq!(
            commission_amount(Money::from_paise(10_000), 500),
            Money::from_paise(500)
        );
        assert_eq!(
            commission_amount(Money::from_paise(101), 500),
            Money::from_paise(5)
        );
        assert_eq!(commission_amount(Money::from_paise(101), 0), Money::ZERO);
    }

    #[test]
    fn doctor_validation_checks_name_phone_and_rate() {
        assert!(draft().validate().is_ok());
        let mut missing = draft();
        missing.name = " ".to_owned();
        assert_eq!(
            missing.validate(),
            Err(DoctorError::RequiredField {
                field: "doctor name"
            })
        );
        let mut phone = draft();
        phone.phone = "12345".to_owned();
        assert_eq!(phone.validate(), Err(DoctorError::InvalidPhone));
        let mut rate = draft();
        rate.commission_bp = 5_001;
        assert_eq!(rate.validate(), Err(DoctorError::InvalidCommission));
    }

    #[test]
    fn payout_requires_positive_amount_and_known_mode() {
        let payout = DoctorPayoutDraft {
            doctor_id: "doctor".to_owned(),
            amount: Money::from_paise(100),
            mode: DoctorPayoutMode::Upi,
            reference: Some("UPI-1".to_owned()),
            note: None,
            paid_on: BusinessDate::parse("2026-12-05").unwrap(),
        };
        assert!(payout.validate().is_ok());
        assert_eq!(
            DoctorPayoutMode::from_code("upi"),
            Some(DoctorPayoutMode::Upi)
        );
        let mut zero = payout;
        zero.amount = Money::ZERO;
        assert_eq!(zero.validate(), Err(DoctorError::InvalidPayout));
    }

    #[test]
    fn doctor_label_handles_missing_registration() {
        let mut value = draft();
        value.registration_number = String::new();
        assert_eq!(value.label(), "Dr. Priya");
    }
}
