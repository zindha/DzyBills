//! Building `WhatsApp` share links and payment-reminder messages.
//!
//! The pharmacy sends through its own WhatsApp/SMS app: these helpers only
//! build a `wa.me` link with the message prefilled. Nothing is sent by the
//! app itself and no provider credentials are stored.

use crate::Money;

/// Builds a `wa.me` click-to-chat URL with `text` prefilled.
///
/// Indian mobiles are normalised: a 10-digit number (optionally `0`-
/// prefixed) gains the `91` country code and a 12-digit `91…` number is
/// kept. Missing or unusable numbers fall back to the generic `WhatsApp`
/// picker link, where the operator chooses the contact in `WhatsApp`.
#[must_use]
pub fn whatsapp_share_url(phone: Option<&str>, text: &str) -> String {
    let encoded = percent_encode(text);
    match phone.and_then(normalize_indian_mobile) {
        Some(number) => format!("https://wa.me/{number}?text={encoded}"),
        None => format!("https://wa.me/?text={encoded}"),
    }
}

/// The payment-reminder message sent to a customer with an outstanding
/// balance. Amounts render with the rupee sign and two decimals.
#[must_use]
pub fn payment_reminder_text(
    pharmacy_name: &str,
    customer_name: &str,
    outstanding: Money,
) -> String {
    format!(
        "Hello {customer_name}, this is {pharmacy_name}. Your outstanding balance is ₹{outstanding}. Please visit the store or contact us to pay. Thank you."
    )
}

fn normalize_indian_mobile(phone: &str) -> Option<String> {
    let mut digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 11 && digits.starts_with('0') {
        digits.remove(0);
    }
    if digits.len() == 10 {
        return Some(format!("91{digits}"));
    }
    if digits.len() == 12 && digits.starts_with("91") {
        return Some(digits);
    }
    None
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::{payment_reminder_text, whatsapp_share_url};
    use crate::Money;

    #[test]
    fn indian_mobiles_are_normalised_to_country_code() {
        for phone in ["9876543210", "+91 98765-43210", "09876543210"] {
            let url = whatsapp_share_url(Some(phone), "Hi");
            assert!(
                url.starts_with("https://wa.me/919876543210?text="),
                "{phone} -> {url}"
            );
        }
    }

    #[test]
    fn missing_or_unusable_numbers_use_the_generic_picker_link() {
        for phone in [None, Some(""), Some("12345"), Some("+1 555 0100")] {
            let url = whatsapp_share_url(phone, "Hi");
            assert!(url.starts_with("https://wa.me/?text="), "{url}");
        }
    }

    #[test]
    fn text_is_percent_encoded_as_utf8() {
        let url = whatsapp_share_url(Some("9876543210"), "Bill ₹100\nTotal a+b & c?");
        assert_eq!(
            url,
            "https://wa.me/919876543210?text=Bill%20%E2%82%B9100%0ATotal%20a%2Bb%20%26%20c%3F"
        );
    }

    #[test]
    fn reminder_wording_includes_name_pharmacy_and_amount() {
        let text = payment_reminder_text("Dzy Pharmacy", "Meena", Money::from_paise(25_050));
        assert_eq!(
            text,
            "Hello Meena, this is Dzy Pharmacy. Your outstanding balance is ₹250.50. Please visit the store or contact us to pay. Thank you."
        );
    }
}
