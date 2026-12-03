//! Daily sales ledger summaries and pharmacist sign-off fingerprints.

use core::fmt::{self, Display, Formatter};

use crate::{BusinessDate, Money};

/// How a pharmacist signed off the daily ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SignatureMethod {
    /// Signed on screen.
    #[default]
    Electronic,
    /// Signed on the printed ledger sheet.
    Printed,
}

impl SignatureMethod {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Electronic => "electronic",
            Self::Printed => "printed",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Electronic => "Electronic",
            Self::Printed => "Printed",
        }
    }

    /// Reads a signature method from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "electronic" => Some(Self::Electronic),
            "printed" => Some(Self::Printed),
            _ => None,
        }
    }
}

impl Display for SignatureMethod {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// The sales totals and payment split for one business day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyLedgerSummary {
    /// The business date covered by the ledger.
    pub date: BusinessDate,
    /// The number of completed bills.
    pub invoice_count: i64,
    /// The taxable value across the day.
    pub taxable: Money,
    /// The central GST across the day.
    pub cgst: Money,
    /// The state GST across the day.
    pub sgst: Money,
    /// The whole-rupee adjustment across the day.
    pub round_off: Money,
    /// The payable amount across the day.
    pub total: Money,
    /// Amount collected in cash.
    pub cash: Money,
    /// Amount collected through UPI.
    pub upi: Money,
    /// Amount collected by card.
    pub card: Money,
    /// Amount carried on credit.
    pub credit: Money,
}

impl DailyLedgerSummary {
    /// Returns a stable fingerprint of the day's totals.
    ///
    /// The fingerprint is an FNV-1a hash of the canonical summary fields. It
    /// detects accidental edits and lets a printed ledger be matched to the
    /// stored day; it is not a cryptographic signature.
    #[must_use]
    pub fn record_hash(&self) -> String {
        fnv1a_hex(&self.canonical())
    }

    fn canonical(&self) -> String {
        format!(
            "dzybills-ledger-v1|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.date.to_iso(),
            self.invoice_count,
            self.taxable.paise(),
            self.cgst.paise(),
            self.sgst.paise(),
            self.round_off.paise(),
            self.total.paise(),
            self.cash.paise(),
            self.upi.paise(),
            self.card.paise(),
            self.credit.paise()
        )
    }
}

fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use crate::{BusinessDate, Money};

    use super::{DailyLedgerSummary, SignatureMethod};

    fn summary() -> DailyLedgerSummary {
        DailyLedgerSummary {
            date: BusinessDate::parse("2026-11-28").unwrap(),
            invoice_count: 3,
            taxable: Money::from_paise(53_571),
            cgst: Money::from_paise(3_214),
            sgst: Money::from_paise(3_215),
            round_off: Money::ZERO,
            total: Money::from_paise(60_000),
            cash: Money::from_paise(20_000),
            upi: Money::from_paise(40_000),
            card: Money::ZERO,
            credit: Money::ZERO,
        }
    }

    #[test]
    fn the_same_day_produces_the_same_fingerprint() {
        assert_eq!(summary().record_hash(), summary().record_hash());
        assert_eq!(summary().record_hash().len(), 16);
    }

    #[test]
    fn a_changed_total_changes_the_fingerprint() {
        let mut changed = summary();
        changed.total = Money::from_paise(60_100);

        assert_ne!(changed.record_hash(), summary().record_hash());
    }

    #[test]
    fn a_changed_date_changes_the_fingerprint() {
        let mut changed = summary();
        changed.date = BusinessDate::parse("2026-11-29").unwrap();

        assert_ne!(changed.record_hash(), summary().record_hash());
    }

    #[test]
    fn signature_methods_round_trip_through_codes() {
        assert_eq!(SignatureMethod::Electronic.code(), "electronic");
        assert_eq!(
            SignatureMethod::from_code("printed"),
            Some(SignatureMethod::Printed)
        );
        assert_eq!(SignatureMethod::from_code("unknown"), None);
    }
}
