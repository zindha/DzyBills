//! Small, platform-independent presentation calculations for the desktop shell.

use crate::{InventoryError, Money};

/// The two supported local shell languages. Business record text is unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UiLanguage {
    /// English, also the fallback for unknown stored preferences.
    #[default]
    English,
    /// Tamil shell labels with regulatory terms retained in English.
    Tamil,
}

impl UiLanguage {
    /// Returns the stable code stored in the existing local settings table.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Tamil => "ta",
        }
    }

    /// Reads a stored preference, falling back safely for unknown values.
    #[must_use]
    pub fn from_code(code: &str) -> Self {
        if code == "ta" {
            Self::Tamil
        } else {
            Self::English
        }
    }
}

/// Formats measured resident bytes in decimal MB without floating-point loss.
/// `None` means measurement is unavailable, never a fabricated zero.
#[must_use]
pub fn native_memory_label(resident_bytes: Option<u64>) -> String {
    const MB: u64 = 1_000_000;
    match resident_bytes {
        None => "Native · RSS unavailable".to_owned(),
        Some(bytes) if bytes > 0 && bytes < MB => "Native · <1 MB".to_owned(),
        Some(bytes) => {
            let rounded = bytes / MB + u64::from(bytes % MB >= MB / 2);
            format!("Native · {rounded} MB")
        }
    }
}

/// Cash calculator feedback; it does not change the invoice payment contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashBalance {
    /// Non-negative money to return to the customer.
    Change(Money),
    /// Additional money required to cover the amount due.
    Shortfall(Money),
}

/// Calculates cash change or shortfall in integer paise.
///
/// # Errors
/// Returns [`InventoryError::InvalidAmount`] for invalid cash text or a negative total.
pub fn cash_balance(total: Money, tendered: &str) -> Result<CashBalance, InventoryError> {
    if total.is_negative() {
        return Err(InventoryError::InvalidAmount);
    }
    let received = Money::parse_rupees(tendered)?;
    Ok(if received >= total {
        CashBalance::Change(Money::from_paise(received.paise() - total.paise()))
    } else {
        CashBalance::Shortfall(Money::from_paise(total.paise() - received.paise()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_measured_in_decimal_mb() {
        assert_eq!(native_memory_label(Some(64_000_000)), "Native · 64 MB");
    }

    #[test]
    fn memory_rounds_at_the_half_mb_boundary() {
        assert_eq!(native_memory_label(Some(64_499_999)), "Native · 64 MB");
        assert_eq!(native_memory_label(Some(64_500_000)), "Native · 65 MB");
    }

    #[test]
    fn unavailable_memory_is_not_reported_as_zero() {
        assert_eq!(native_memory_label(None), "Native · RSS unavailable");
        assert_eq!(native_memory_label(Some(0)), "Native · 0 MB");
    }

    #[test]
    fn sub_mb_samples_remain_honest() {
        assert_eq!(native_memory_label(Some(1)), "Native · <1 MB");
        assert_eq!(native_memory_label(Some(999_999)), "Native · <1 MB");
    }

    #[test]
    fn very_large_memory_samples_do_not_overflow() {
        assert_eq!(
            native_memory_label(Some(u64::MAX)),
            "Native · 18446744073710 MB"
        );
    }

    #[test]
    fn language_codes_round_trip() {
        for language in [UiLanguage::English, UiLanguage::Tamil] {
            assert_eq!(UiLanguage::from_code(language.code()), language);
        }
    }

    #[test]
    fn unknown_language_is_english() {
        assert_eq!(UiLanguage::from_code("unknown"), UiLanguage::English);
        assert_eq!(UiLanguage::from_code(""), UiLanguage::default());
    }

    #[test]
    fn cash_change_keeps_paise_exact() {
        assert_eq!(
            cash_balance(Money::from_paise(12_350), "200"),
            Ok(CashBalance::Change(Money::from_paise(7_650)))
        );
    }

    #[test]
    fn cash_shortfall_and_exact_payment_are_distinct() {
        assert_eq!(
            cash_balance(Money::from_paise(20_000), "150.50"),
            Ok(CashBalance::Shortfall(Money::from_paise(4_950)))
        );
        assert_eq!(
            cash_balance(Money::from_paise(20_000), "200"),
            Ok(CashBalance::Change(Money::ZERO))
        );
    }

    #[test]
    fn cash_calculator_rejects_invalid_values() {
        for text in ["", "-1", "1.001", "abc", "999999999999999999999"] {
            assert!(cash_balance(Money::ZERO, text).is_err());
        }
        assert!(cash_balance(Money::from_paise(-1), "0").is_err());
    }
}
