//! Time-bound medicine offers: percentage discounts and buy-get free units.

use thiserror::Error;

use crate::BusinessDate;

/// The longest offer name accepted for a scheme.
const MAX_NAME_LENGTH: usize = 120;
/// The largest free quantity a single line may receive.
const MAX_FREE_UNITS: i64 = 1_000;

/// A medicine offer rule failure.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OfferError {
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
    /// The offer's end date precedes its start date.
    #[error("offer end date must be on or after the start date")]
    InvalidDateRange,
    /// A percentage discount is outside the inclusive 1%-100% range.
    #[error("offer discount must be between 1 and 100 percent")]
    InvalidDiscount,
    /// A buy-get quantity is zero, negative, or too large.
    #[error("buy and free quantities must be between 1 and 1000")]
    InvalidQuantity,
    /// A percentage offer carried buy-get quantities or vice versa.
    #[error("offer kind does not match its values")]
    KindMismatch,
}

/// The benefit a scheme grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferKind {
    /// A percentage reduction on the paid units.
    Percent {
        /// Discount in basis points, where 10,000 means 100%.
        discount_bp: u16,
    },
    /// Free units for every complete group of paid units.
    BuyGet {
        /// Paid units required for one group.
        buy_units: i64,
        /// Free units granted per complete group.
        free_units: i64,
    },
}

impl OfferKind {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Percent { .. } => "percent",
            Self::BuyGet { .. } => "buy_get",
        }
    }

    /// Returns a human-readable scheme label.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Percent { discount_bp } => {
                format!("{:.2}% off", f64::from(discount_bp) / 100.0)
            }
            Self::BuyGet {
                buy_units,
                free_units,
            } => format!("Buy {buy_units} get {free_units} free"),
        }
    }

    /// Rebuilds the kind from the stored columns.
    ///
    /// # Errors
    ///
    /// Returns [`OfferError::KindMismatch`] when the columns do not match the
    /// selected kind.
    pub fn from_columns(
        code: &str,
        discount_bp: u16,
        buy_units: i64,
        free_units: i64,
    ) -> Result<Self, OfferError> {
        match code {
            "percent" if buy_units == 0 && free_units == 0 => Ok(Self::Percent { discount_bp }),
            "buy_get" if discount_bp == 0 => Ok(Self::BuyGet {
                buy_units,
                free_units,
            }),
            _ => Err(OfferError::KindMismatch),
        }
    }

    /// Returns the free units granted for a paid quantity, rounded down to
    /// complete groups.
    #[must_use]
    pub fn free_units_for(self, paid_units: i64) -> i64 {
        match self {
            Self::BuyGet {
                buy_units,
                free_units,
            } if paid_units > 0 && buy_units > 0 && free_units > 0 => {
                (paid_units / buy_units).saturating_mul(free_units)
            }
            Self::Percent { .. } | Self::BuyGet { .. } => 0,
        }
    }
}

impl std::fmt::Display for OfferKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.label())
    }
}

/// The fields needed to create or update an offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferDraft {
    /// The scheme name shown to staff.
    pub name: String,
    /// The medicine the scheme applies to, or `None` for every medicine.
    pub medicine_id: Option<String>,
    /// The kind and values of the benefit.
    pub kind: OfferKind,
    /// The first day the scheme is valid.
    pub starts_on: BusinessDate,
    /// The last day the scheme is valid.
    pub ends_on: BusinessDate,
    /// Whether the scheme is enabled.
    pub is_active: bool,
}

impl OfferDraft {
    /// Validates the scheme before it reaches storage.
    ///
    /// # Errors
    ///
    /// Returns the first invalid field.
    pub fn validate(&self) -> Result<(), OfferError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(OfferError::RequiredField {
                field: "offer name",
            });
        }
        if name.chars().count() > MAX_NAME_LENGTH {
            return Err(OfferError::FieldTooLong {
                field: "offer name",
                max: MAX_NAME_LENGTH,
            });
        }
        if let Some(medicine_id) = self.medicine_id.as_deref() {
            if medicine_id.trim().is_empty() {
                return Err(OfferError::RequiredField { field: "medicine" });
            }
        }
        if self.ends_on < self.starts_on {
            return Err(OfferError::InvalidDateRange);
        }
        match self.kind {
            OfferKind::Percent { discount_bp } => {
                if !(1..=10_000).contains(&discount_bp) {
                    return Err(OfferError::InvalidDiscount);
                }
            }
            OfferKind::BuyGet {
                buy_units,
                free_units,
            } => {
                if !(1..=MAX_FREE_UNITS).contains(&buy_units)
                    || !(1..=MAX_FREE_UNITS).contains(&free_units)
                {
                    return Err(OfferError::InvalidQuantity);
                }
            }
        }
        Ok(())
    }
}

/// A saved offer with its medicine name when it is medicine-specific.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferRecord {
    /// The offer identity.
    pub id: String,
    /// The scheme name.
    pub name: String,
    /// The optional medicine identity.
    pub medicine_id: Option<String>,
    /// The optional medicine name supplied by the join.
    pub medicine_name: Option<String>,
    /// The benefit kind.
    pub kind: OfferKind,
    /// The first valid day.
    pub starts_on: BusinessDate,
    /// The last valid day.
    pub ends_on: BusinessDate,
    /// Whether the scheme is enabled.
    pub is_active: bool,
    /// The creation timestamp in Unix seconds.
    pub created_at: i64,
}

/// The offer selected for one bill line and its effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferApplication {
    /// The selected offer identity.
    pub offer_id: String,
    /// The scheme name snapshotted on the bill line.
    pub offer_name: String,
    /// The effective line discount in basis points.
    pub discount_bp: u16,
    /// Free units granted on this line.
    pub free_units: i64,
}

impl OfferApplication {
    /// Builds the line effect for a percent offer, never reducing a manual discount.
    #[must_use]
    pub fn percent(
        offer_id: impl Into<String>,
        offer_name: impl Into<String>,
        manual_discount_bp: u16,
        offer_discount_bp: u16,
    ) -> Self {
        Self {
            offer_id: offer_id.into(),
            offer_name: offer_name.into(),
            discount_bp: manual_discount_bp.max(offer_discount_bp),
            free_units: 0,
        }
    }

    /// Builds the line effect for a buy-get offer.
    #[must_use]
    pub fn buy_get(
        offer_id: impl Into<String>,
        offer_name: impl Into<String>,
        manual_discount_bp: u16,
        free_units: i64,
    ) -> Self {
        Self {
            offer_id: offer_id.into(),
            offer_name: offer_name.into(),
            discount_bp: manual_discount_bp,
            free_units,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OfferDraft, OfferError, OfferKind, OfferRecord};
    use crate::BusinessDate;

    fn date(text: &str) -> BusinessDate {
        BusinessDate::parse(text).unwrap()
    }

    fn draft(kind: OfferKind) -> OfferDraft {
        OfferDraft {
            name: "Monsoon scheme".to_owned(),
            medicine_id: None,
            kind,
            starts_on: date("2026-12-01"),
            ends_on: date("2026-12-31"),
            is_active: true,
        }
    }

    #[test]
    fn buy_get_grants_only_complete_groups() {
        let offer = OfferKind::BuyGet {
            buy_units: 10,
            free_units: 1,
        };
        assert_eq!(offer.free_units_for(9), 0);
        assert_eq!(offer.free_units_for(10), 1);
        assert_eq!(offer.free_units_for(25), 2);
        assert_eq!(
            OfferKind::Percent { discount_bp: 500 }.free_units_for(50),
            0
        );
    }

    #[test]
    fn offer_validation_checks_dates_kinds_and_limits() {
        assert!(
            draft(OfferKind::Percent { discount_bp: 1_000 })
                .validate()
                .is_ok()
        );
        assert_eq!(
            draft(OfferKind::Percent { discount_bp: 0 }).validate(),
            Err(OfferError::InvalidDiscount)
        );
        assert_eq!(
            draft(OfferKind::BuyGet {
                buy_units: 0,
                free_units: 1
            })
            .validate(),
            Err(OfferError::InvalidQuantity)
        );
        let mut reversed = draft(OfferKind::Percent { discount_bp: 500 });
        reversed.ends_on = date("2026-11-30");
        assert_eq!(reversed.validate(), Err(OfferError::InvalidDateRange));
        let mut unnamed = draft(OfferKind::Percent { discount_bp: 500 });
        unnamed.name = "  ".to_owned();
        assert_eq!(
            unnamed.validate(),
            Err(OfferError::RequiredField {
                field: "offer name"
            })
        );
    }

    #[test]
    fn offer_columns_round_trip_and_reject_mixed_kinds() {
        let percent = OfferKind::from_columns("percent", 1_250, 0, 0).unwrap();
        assert_eq!(percent, OfferKind::Percent { discount_bp: 1_250 });
        let buy_get = OfferKind::from_columns("buy_get", 0, 5, 1).unwrap();
        assert_eq!(
            buy_get,
            OfferKind::BuyGet {
                buy_units: 5,
                free_units: 1
            }
        );
        assert_eq!(
            OfferKind::from_columns("percent", 500, 2, 0),
            Err(OfferError::KindMismatch)
        );
    }

    #[test]
    fn application_never_lowers_a_manual_discount() {
        let percent = super::OfferApplication::percent("o1", "Ten off", 1_500, 1_000);
        assert_eq!(percent.discount_bp, 1_500);
        assert_eq!(percent.free_units, 0);
        let buy_get = super::OfferApplication::buy_get("o2", "Buy 10 get 1", 800, 1);
        assert_eq!(buy_get.discount_bp, 800);
        assert_eq!(buy_get.free_units, 1);
    }

    #[test]
    fn a_record_keeps_the_optional_medicine_and_validity() {
        let record = OfferRecord {
            id: "o1".to_owned(),
            name: "Offer".to_owned(),
            medicine_id: Some("m1".to_owned()),
            medicine_name: Some("Paracetamol".to_owned()),
            kind: OfferKind::Percent { discount_bp: 500 },
            starts_on: date("2026-12-01"),
            ends_on: date("2026-12-31"),
            is_active: true,
            created_at: 1,
        };
        assert_eq!(record.medicine_name.as_deref(), Some("Paracetamol"));
    }
}
