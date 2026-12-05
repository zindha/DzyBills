//! Customer loyalty points earned on paid bills and redeemed at the counter.

use thiserror::Error;

use crate::Money;

/// One point is worth one rupee at redemption.
pub const PAISE_PER_LOYALTY_POINT: i64 = 100;
/// One point is earned for every complete hundred rupees paid.
const PAISE_PER_EARNED_POINT: i64 = 10_000;

/// A loyalty rule failure.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LoyaltyError {
    /// A requested point count is negative.
    #[error("loyalty points must not be negative")]
    InvalidPoints,
    /// Redemption needs a customer account.
    #[error("select a customer before redeeming loyalty points")]
    CustomerRequired,
    /// The customer does not have the requested points.
    #[error("customer has {available} loyalty points, not {requested}")]
    InsufficientPoints {
        /// The current balance.
        available: i64,
        /// The requested redemption.
        requested: i64,
    },
    /// The redemption value exceeds the bill payable.
    #[error("loyalty redemption {discount} exceeds the bill payable {payable}")]
    ExceedsBill {
        /// The redemption value.
        discount: Money,
        /// The bill payable before redemption.
        payable: Money,
    },
}

/// Returns the points earned on a paid amount, rounded down to complete ₹100.
#[must_use]
pub const fn points_earned(payable: Money) -> i64 {
    payable.paise() / PAISE_PER_EARNED_POINT
}

/// Converts points to their rupee value.
///
/// # Errors
///
/// Returns [`LoyaltyError::InvalidPoints`] for a negative count.
pub fn redemption_value(points: i64) -> Result<Money, LoyaltyError> {
    if points < 0 {
        return Err(LoyaltyError::InvalidPoints);
    }
    points
        .checked_mul(PAISE_PER_LOYALTY_POINT)
        .map(Money::from_paise)
        .ok_or(LoyaltyError::InvalidPoints)
}

/// Validates a redemption against the customer's balance and the bill payable.
///
/// # Errors
///
/// Returns [`LoyaltyError::InvalidPoints`] for a negative count,
/// [`LoyaltyError::InsufficientPoints`] when the balance is too low, or
/// [`LoyaltyError::ExceedsBill`] when the value is above the payable amount.
pub fn validate_redemption(
    points: i64,
    balance: i64,
    payable: Money,
) -> Result<Money, LoyaltyError> {
    if points < 0 {
        return Err(LoyaltyError::InvalidPoints);
    }
    if points > balance {
        return Err(LoyaltyError::InsufficientPoints {
            available: balance,
            requested: points,
        });
    }
    let discount = redemption_value(points)?;
    if discount > payable {
        return Err(LoyaltyError::ExceedsBill { discount, payable });
    }
    Ok(discount)
}

#[cfg(test)]
mod tests {
    use super::{LoyaltyError, points_earned, redemption_value, validate_redemption};
    use crate::Money;

    #[test]
    fn points_earn_only_on_complete_hundreds() {
        assert_eq!(points_earned(Money::from_paise(99_99)), 0);
        assert_eq!(points_earned(Money::from_paise(10_000)), 1);
        assert_eq!(points_earned(Money::from_paise(25_000)), 2);
    }

    #[test]
    fn redemption_is_one_rupee_per_point() {
        assert_eq!(redemption_value(0).unwrap(), Money::ZERO);
        assert_eq!(redemption_value(3).unwrap(), Money::from_paise(300));
        assert_eq!(redemption_value(-1), Err(LoyaltyError::InvalidPoints));
    }

    #[test]
    fn redemption_checks_balance_and_payable() {
        let payable = Money::from_paise(500);
        assert_eq!(
            validate_redemption(2, 5, payable).unwrap(),
            Money::from_paise(200)
        );
        assert_eq!(
            validate_redemption(6, 5, payable),
            Err(LoyaltyError::InsufficientPoints {
                available: 5,
                requested: 6
            })
        );
        assert_eq!(
            validate_redemption(6, 10, payable),
            Err(LoyaltyError::ExceedsBill {
                discount: Money::from_paise(600),
                payable
            })
        );
    }
}
