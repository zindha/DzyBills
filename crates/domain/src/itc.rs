//! Input-tax-credit reversal register rules for GSTR-3B table 4(B).

use thiserror::Error;

use crate::Money;

/// A GSTR-3B table 4(B) ITC reversal reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItcReversalReason {
    /// Rule 37: non-payment to the supplier within 180 days.
    #[default]
    Rule37,
    /// Rule 42: common credit apportioned to exempt supplies.
    Rule42,
    /// Rule 43: common credit on capital goods.
    Rule43,
    /// Ineligible credit under section 17(5).
    Ineligible,
    /// Any other reversal.
    Other,
}

impl ItcReversalReason {
    /// Every reason in UI order.
    pub const ALL: [Self; 5] = [
        Self::Rule37,
        Self::Rule42,
        Self::Rule43,
        Self::Ineligible,
        Self::Other,
    ];

    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Rule37 => "rule37",
            Self::Rule42 => "rule42",
            Self::Rule43 => "rule43",
            Self::Ineligible => "ineligible",
            Self::Other => "other",
        }
    }

    /// Parses a stored code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "rule37" => Some(Self::Rule37),
            "rule42" => Some(Self::Rule42),
            "rule43" => Some(Self::Rule43),
            "ineligible" => Some(Self::Ineligible),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    /// Returns the display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rule37 => "Rule 37",
            Self::Rule42 => "Rule 42",
            Self::Rule43 => "Rule 43",
            Self::Ineligible => "Ineligible credit",
            Self::Other => "Other",
        }
    }
}

/// An ITC reversal draft failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ItcReversalError {
    /// The return period is not `MMYYYY`.
    #[error("ITC reversal period must be MMYYYY")]
    InvalidPeriod,
    /// The document label is blank.
    #[error("enter the document the ITC reversal relates to")]
    MissingDocument,
    /// The entry has no tax amounts.
    #[error("an ITC reversal needs at least one positive tax amount")]
    NoAmounts,
    /// A tax amount is negative.
    #[error("ITC reversal amounts cannot be negative")]
    NegativeAmount,
    /// A text field is too long.
    #[error("{field} is too long; maximum {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The maximum characters allowed.
        max: usize,
    },
}

/// A manual ITC reversal entry for one return period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItcReversalDraft {
    /// The return period in `MMYYYY` form.
    pub period: String,
    /// The supplier GSTIN from the matching 2B document, when linking.
    pub supplier_gstin: Option<String>,
    /// The supplier invoice number from the matching 2B document, when linking.
    pub invoice_number: Option<String>,
    /// The document label shown in the register.
    pub document_label: String,
    /// The reversal reason (GSTR-3B 4(B)).
    pub reason: ItcReversalReason,
    /// An optional note.
    pub note: Option<String>,
    /// Central GST reversed.
    pub cgst: Money,
    /// State GST reversed.
    pub sgst: Money,
    /// Integrated GST reversed.
    pub igst: Money,
}

impl ItcReversalDraft {
    /// Validates the period, document label, note and amounts.
    ///
    /// # Errors
    ///
    /// Returns [`ItcReversalError`] for the first invalid field.
    pub fn validate(&self) -> Result<(), ItcReversalError> {
        if !valid_period(&self.period) {
            return Err(ItcReversalError::InvalidPeriod);
        }
        let document = self.document_label.trim();
        if document.is_empty() {
            return Err(ItcReversalError::MissingDocument);
        }
        if document.chars().count() > 200 {
            return Err(ItcReversalError::FieldTooLong {
                field: "document",
                max: 200,
            });
        }
        if self
            .note
            .as_deref()
            .is_some_and(|note| note.trim().chars().count() > 200)
        {
            return Err(ItcReversalError::FieldTooLong {
                field: "note",
                max: 200,
            });
        }
        if [self.cgst, self.sgst, self.igst]
            .iter()
            .any(|amount| amount.is_negative())
        {
            return Err(ItcReversalError::NegativeAmount);
        }
        if self.cgst.paise() + self.sgst.paise() + self.igst.paise() <= 0 {
            return Err(ItcReversalError::NoAmounts);
        }
        Ok(())
    }
}

/// Whether `period` is a valid `MMYYYY` return period.
#[must_use]
pub fn valid_period(period: &str) -> bool {
    period.len() == 6
        && period.bytes().all(|byte| byte.is_ascii_digit())
        && period[0..2]
            .parse::<u32>()
            .is_ok_and(|month| (1..=12).contains(&month))
}

#[cfg(test)]
mod tests {
    use super::{ItcReversalDraft, ItcReversalError, ItcReversalReason, valid_period};
    use crate::Money;

    fn draft() -> ItcReversalDraft {
        ItcReversalDraft {
            period: "122026".to_owned(),
            supplier_gstin: Some("33ABCDE1234F1Z5".to_owned()),
            invoice_number: Some("INV-1".to_owned()),
            document_label: "INV-1".to_owned(),
            reason: ItcReversalReason::Rule42,
            note: Some("exempt turnover".to_owned()),
            cgst: Money::from_paise(600),
            sgst: Money::from_paise(600),
            igst: Money::ZERO,
        }
    }

    #[test]
    fn reason_codes_round_trip() {
        for reason in ItcReversalReason::ALL {
            assert_eq!(ItcReversalReason::from_code(reason.code()), Some(reason));
        }
        assert_eq!(ItcReversalReason::from_code("bogus"), None);
        assert_eq!(ItcReversalReason::Rule37.label(), "Rule 37");
    }

    #[test]
    fn draft_validates_period_document_and_amounts() {
        assert!(draft().validate().is_ok());
        assert!(valid_period("122026") && valid_period("012026"));
        assert!(!valid_period("132026") && !valid_period("2026-12"));
        let mut wrong_period = draft();
        wrong_period.period = "132026".to_owned();
        assert_eq!(
            wrong_period.validate(),
            Err(ItcReversalError::InvalidPeriod)
        );
        let mut blank = draft();
        blank.document_label = "  ".to_owned();
        assert_eq!(blank.validate(), Err(ItcReversalError::MissingDocument));
        let mut zero = draft();
        zero.cgst = Money::ZERO;
        zero.sgst = Money::ZERO;
        assert_eq!(zero.validate(), Err(ItcReversalError::NoAmounts));
        let mut negative = draft();
        negative.igst = Money::from_paise(-1);
        assert_eq!(negative.validate(), Err(ItcReversalError::NegativeAmount));
        let mut long_note = draft();
        long_note.note = Some("x".repeat(201));
        assert!(matches!(
            long_note.validate(),
            Err(ItcReversalError::FieldTooLong { field: "note", .. })
        ));
    }
}
