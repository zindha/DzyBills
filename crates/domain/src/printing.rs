//! Plain-text receipts and prescription register sheets.

use core::fmt::Write as _;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::Money;

/// The printable width of a receipt in characters.
const RECEIPT_WIDTH: usize = 42;

const MAX_PHARMACY_NAME_LENGTH: usize = 120;
const MAX_ADDRESS_LENGTH: usize = 240;
const MAX_GSTIN_LENGTH: usize = 15;
const MAX_FOOTER_LENGTH: usize = 500;

/// A validation failure for persisted receipt customization.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PrintSettingsError {
    /// A text field exceeded its supported display length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The invalid field name.
        field: &'static str,
        /// The maximum number of Unicode scalar values accepted.
        max: usize,
    },
    /// The receipt width is not one of the supported printer widths.
    #[error("paper width must be 32, 42, or 58 characters")]
    InvalidPaperWidth,
    /// The requested copy count is outside the supported range.
    #[error("copies must be between 1 and 3")]
    InvalidCopies,
}

/// Persisted options controlling customer receipt presentation and print behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the persisted print contract intentionally exposes independent visibility switches"
)]
pub struct PrintSettings {
    /// Optional replacement pharmacy name; an empty value keeps the receipt value.
    pub pharmacy_name: String,
    /// Optional replacement address; an empty value keeps the receipt value.
    pub address: String,
    /// Optional replacement GSTIN; an absent value keeps the receipt value.
    pub gstin: Option<String>,
    /// Footer or terms printed after the totals.
    pub footer_terms: String,
    /// Whether the GSTIN line is shown when a GSTIN exists.
    pub show_gstin: bool,
    /// Whether the doctor line is shown when a doctor exists.
    pub show_doctor: bool,
    /// Whether the customer/patient line is shown when a customer exists.
    pub show_patient: bool,
    /// Whether batch and expiry details are shown for each line.
    pub show_batch_expiry: bool,
    /// Whether taxable, CGST, and SGST lines are shown.
    pub show_gst_breakup: bool,
    /// Receipt paper width in characters.
    pub paper_width_chars: u16,
    /// Number of copies requested by a print client.
    pub copies: u8,
    /// Whether a print client should start printing automatically.
    pub auto_print: bool,
}

impl Default for PrintSettings {
    fn default() -> Self {
        Self {
            pharmacy_name: String::new(),
            address: String::new(),
            gstin: None,
            footer_terms: "Thank you. Get well soon.".to_owned(),
            show_gstin: true,
            show_doctor: true,
            show_patient: true,
            show_batch_expiry: true,
            show_gst_breakup: true,
            paper_width_chars: 42,
            copies: 1,
            auto_print: false,
        }
    }
}

impl PrintSettings {
    /// Validates text lengths and the finite set of supported print values.
    ///
    /// # Errors
    ///
    /// Returns [`PrintSettingsError`] when a text field is too long or a width or
    /// copy count is outside the supported printer range.
    pub fn validate(&self) -> Result<(), PrintSettingsError> {
        for (field, value, max) in [
            (
                "pharmacy name",
                self.pharmacy_name.as_str(),
                MAX_PHARMACY_NAME_LENGTH,
            ),
            ("address", self.address.as_str(), MAX_ADDRESS_LENGTH),
            (
                "footer/terms",
                self.footer_terms.as_str(),
                MAX_FOOTER_LENGTH,
            ),
        ] {
            if value.chars().count() > max {
                return Err(PrintSettingsError::FieldTooLong { field, max });
            }
        }
        if self
            .gstin
            .as_deref()
            .is_some_and(|gstin| gstin.chars().count() > MAX_GSTIN_LENGTH)
        {
            return Err(PrintSettingsError::FieldTooLong {
                field: "gstin",
                max: MAX_GSTIN_LENGTH,
            });
        }
        if !matches!(self.paper_width_chars, 32 | 42 | 58) {
            return Err(PrintSettingsError::InvalidPaperWidth);
        }
        if !(1..=3).contains(&self.copies) {
            return Err(PrintSettingsError::InvalidCopies);
        }
        Ok(())
    }
}

/// One dispensed batch line shown on a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptLine {
    /// The medicine name.
    pub name: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The batch expiry in `YYYY-MM-DD` form.
    pub expiry: String,
    /// Units dispensed.
    pub units: i64,
    /// The unit price charged.
    pub unit_price: Money,
    /// The line total.
    pub total: Money,
}

/// The details printed on a customer receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// The pharmacy trading name.
    pub pharmacy_name: String,
    /// The pharmacy address.
    pub address: String,
    /// The optional GSTIN.
    pub gstin: Option<String>,
    /// The branch invoice number.
    pub invoice_number: String,
    /// The invoice date in `YYYY-MM-DD` form.
    pub date: String,
    /// The optional customer name.
    pub customer: Option<String>,
    /// The optional prescriber name.
    pub doctor: Option<String>,
    /// The payment mode label.
    pub payment_mode: String,
    /// The taxable value.
    pub taxable: Money,
    /// The central GST share.
    pub cgst: Money,
    /// The state GST share.
    pub sgst: Money,
    /// The whole-rupee adjustment.
    pub round_off: Money,
    /// The payable amount.
    pub total: Money,
    /// The dispensed batch lines.
    pub lines: Vec<ReceiptLine>,
}

/// One scheduled medicine line shown in the register sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterEntry {
    /// The bill date in `YYYY-MM-DD` form.
    pub date: String,
    /// The branch invoice number.
    pub invoice_number: String,
    /// The patient name.
    pub patient_name: String,
    /// The optional patient address.
    pub patient_address: String,
    /// The prescriber's name.
    pub prescriber_name: String,
    /// The optional prescriber registration number.
    pub prescriber_registration_number: String,
    /// The optional prescription number.
    pub prescription_number: String,
    /// The medicine name.
    pub medicine_name: String,
    /// The statutory schedule.
    pub schedule: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// Units dispensed.
    pub units: i64,
}

/// The prescription register sheet for a date range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrescriptionSheet {
    /// The pharmacy trading name.
    pub pharmacy_name: String,
    /// The first date covered, in `YYYY-MM-DD` form.
    pub from: String,
    /// The last date covered, in `YYYY-MM-DD` form.
    pub to: String,
    /// The scheduled medicine entries.
    pub entries: Vec<RegisterEntry>,
}

/// Renders a printable customer receipt.
#[must_use]
pub fn render_receipt(receipt: &Receipt) -> String {
    render_receipt_with_options(receipt, &PrintSettings::default())
}

/// Renders a customer receipt with validated presentation options.
///
/// The function is total for callers: malformed settings are replaced with the
/// default options, while copy count and auto-print remain outside the text.
#[must_use]
pub fn render_receipt_with_options(receipt: &Receipt, settings: &PrintSettings) -> String {
    let settings = if settings.validate().is_ok() {
        settings
    } else {
        &PrintSettings::default()
    };
    let width = usize::from(settings.paper_width_chars);
    let mut out = String::new();
    let pharmacy_name = non_empty(Some(settings.pharmacy_name.as_str()))
        .unwrap_or_else(|| receipt.pharmacy_name.trim());
    push_wrapped(&mut out, pharmacy_name, width);
    let address =
        non_empty(Some(settings.address.as_str())).unwrap_or_else(|| receipt.address.trim());
    if !address.is_empty() {
        push_wrapped(&mut out, address, width);
    }
    if settings.show_gstin {
        let gstin = settings.gstin.as_deref().or(receipt.gstin.as_deref());
        if let Some(gstin) = non_empty(gstin) {
            push_wrapped(&mut out, &format!("GSTIN {gstin}"), width);
        }
    }
    separator(&mut out, width);
    push_wrapped(
        &mut out,
        &format!("Invoice  {}", receipt.invoice_number),
        width,
    );
    push_wrapped(&mut out, &format!("Date     {}", receipt.date), width);
    if settings.show_patient
        && let Some(customer) = non_empty(receipt.customer.as_deref())
    {
        push_wrapped(&mut out, &format!("Customer {customer}"), width);
    }
    if settings.show_doctor
        && let Some(doctor) = non_empty(receipt.doctor.as_deref())
    {
        push_wrapped(&mut out, &format!("Doctor   {doctor}"), width);
    }
    push_wrapped(
        &mut out,
        &format!("Payment  {}", receipt.payment_mode),
        width,
    );
    separator(&mut out, width);

    for line in &receipt.lines {
        push_wrapped(&mut out, &line.name, width);
        push_wrapped(
            &mut out,
            &format!("  {} x {} = {}", line.units, line.unit_price, line.total),
            width,
        );
        if settings.show_batch_expiry {
            push_wrapped(
                &mut out,
                &format!("  Batch {}  Exp {}", line.batch_number, line.expiry),
                width,
            );
        }
    }
    separator(&mut out, width);

    if settings.show_gst_breakup {
        push_wrapped(
            &mut out,
            &amount_line("Taxable  ", receipt.taxable, width),
            width,
        );
        push_wrapped(
            &mut out,
            &amount_line("CGST     ", receipt.cgst, width),
            width,
        );
        push_wrapped(
            &mut out,
            &amount_line("SGST     ", receipt.sgst, width),
            width,
        );
    }
    push_wrapped(
        &mut out,
        &amount_line("Round off", receipt.round_off, width),
        width,
    );
    push_wrapped(
        &mut out,
        &amount_line("TOTAL    ", receipt.total, width),
        width,
    );
    separator(&mut out, width);
    if !settings.footer_terms.trim().is_empty() {
        push_wrapped(&mut out, settings.footer_terms.trim(), width);
    }

    out
}

/// Renders a printable prescription register sheet.
#[must_use]
pub fn render_prescription_sheet(sheet: &PrescriptionSheet) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}", sheet.pharmacy_name.trim());
    let _ = writeln!(out, "Prescription register {} to {}", sheet.from, sheet.to);
    let _ = writeln!(out, "Entries: {}", sheet.entries.len());
    separator(&mut out, RECEIPT_WIDTH);

    for entry in &sheet.entries {
        let _ = writeln!(
            out,
            "Date {}   Invoice {}",
            entry.date, entry.invoice_number
        );
        let _ = writeln!(out, "Patient   {}", entry.patient_name);
        if !entry.patient_address.trim().is_empty() {
            let _ = writeln!(out, "Address   {}", entry.patient_address.trim());
        }
        let _ = writeln!(out, "Prescriber {}", entry.prescriber_name);
        if !entry.prescriber_registration_number.trim().is_empty() {
            let _ = writeln!(
                out,
                "Reg. no.  {}",
                entry.prescriber_registration_number.trim()
            );
        }
        if !entry.prescription_number.trim().is_empty() {
            let _ = writeln!(out, "Rx no.    {}", entry.prescription_number.trim());
        }
        let _ = writeln!(
            out,
            "Medicine  {} [{}]  batch {}  x {}",
            entry.medicine_name, entry.schedule, entry.batch_number, entry.units
        );
        separator(&mut out, RECEIPT_WIDTH);
    }

    out
}

fn separator(out: &mut String, width: usize) {
    let _ = writeln!(out, "{}", "-".repeat(width));
}

fn amount_line(label: &str, amount: Money, width: usize) -> String {
    let value = format!("₹{amount}");
    let padding = width.saturating_sub(label.chars().count() + value.chars().count());
    format!("{label}{}{value}", " ".repeat(padding))
}

fn push_wrapped(out: &mut String, text: &str, width: usize) {
    let width = width.max(1);
    for logical_line in text.lines() {
        let chars: Vec<char> = logical_line.chars().collect();
        if chars.is_empty() {
            let _ = writeln!(out);
            continue;
        }
        let mut start = 0;
        while start < chars.len() {
            let limit = (start + width).min(chars.len());
            let mut end = limit;
            if limit < chars.len() {
                if let Some(split) = (start..limit)
                    .rev()
                    .find(|index| chars[*index].is_whitespace())
                {
                    if split > start {
                        end = split;
                    }
                }
            }
            let segment: String = chars[start..end].iter().collect();
            let _ = writeln!(out, "{}", segment.trim_end());
            start = end;
            while start < chars.len() && chars[start].is_whitespace() {
                start += 1;
            }
        }
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use crate::Money;

    use super::{
        PrescriptionSheet, PrintSettings, Receipt, ReceiptLine, RegisterEntry,
        render_prescription_sheet, render_receipt, render_receipt_with_options,
    };

    fn receipt() -> Receipt {
        Receipt {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            address: "12 Anna Salai, Chennai".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            invoice_number: "B1P1/26-27/0001".to_owned(),
            date: "2026-11-28".to_owned(),
            customer: Some("Meena".to_owned()),
            doctor: Some("Dr. Priya".to_owned()),
            payment_mode: "UPI".to_owned(),
            taxable: Money::from_paise(53_571),
            cgst: Money::from_paise(3_214),
            sgst: Money::from_paise(3_215),
            round_off: Money::ZERO,
            total: Money::from_paise(60_000),
            lines: vec![ReceiptLine {
                name: "Paracetamol 500".to_owned(),
                batch_number: "B-001".to_owned(),
                expiry: "2999-12-31".to_owned(),
                units: 3,
                unit_price: Money::from_paise(20_000),
                total: Money::from_paise(60_000),
            }],
        }
    }

    #[test]
    fn a_receipt_carries_the_bill_medicine_and_totals() {
        let text = render_receipt(&receipt());

        assert!(text.contains("Dzy Pharmacy"));
        assert!(text.contains("GSTIN 33ABCDE1234F1Z5"));
        assert!(text.contains("B1P1/26-27/0001"));
        assert!(text.contains("Meena"));
        assert!(text.contains("Paracetamol 500"));
        assert!(text.contains("Batch B-001"));
        assert!(text.contains("TOTAL"));
        assert!(text.contains("₹600.00"));
    }

    #[test]
    fn a_receipt_stays_within_the_receipt_width() {
        let text = render_receipt(&receipt());

        for line in text.lines() {
            assert!(
                line.chars().count() <= 42,
                "line exceeds receipt width: {line:?}"
            );
        }
    }

    #[test]
    fn print_settings_default_preserves_existing_receipt_fields() {
        let text = render_receipt_with_options(&receipt(), &PrintSettings::default());

        assert!(text.contains("Dzy Pharmacy"));
        assert!(text.contains("GSTIN 33ABCDE1234F1Z5"));
        assert!(text.contains("Doctor   Dr. Priya"));
        assert!(text.contains("Batch B-001"));
        assert!(text.contains("Thank you. Get well soon."));
    }

    #[test]
    fn print_settings_hide_optional_fields_and_gst_breakup() {
        let settings = PrintSettings {
            show_gstin: false,
            show_doctor: false,
            show_patient: false,
            show_batch_expiry: false,
            show_gst_breakup: false,
            footer_terms: "Terms apply".to_owned(),
            ..PrintSettings::default()
        };
        let text = render_receipt_with_options(&receipt(), &settings);

        assert!(!text.contains("GSTIN"));
        assert!(!text.contains("Doctor"));
        assert!(!text.contains("Customer"));
        assert!(!text.contains("Batch"));
        assert!(!text.contains("Taxable"));
        assert!(!text.contains("CGST"));
        assert!(!text.contains("SGST"));
        assert!(text.contains("Terms apply"));
    }

    #[test]
    fn print_settings_wrap_long_lines_to_selected_width() {
        let settings = PrintSettings {
            pharmacy_name: "A very long pharmacy name that must wrap safely".to_owned(),
            paper_width_chars: 32,
            ..PrintSettings::default()
        };
        let text = render_receipt_with_options(&receipt(), &settings);

        assert!(text.contains("A very long pharmacy name"));
        assert!(text.lines().all(|line| line.chars().count() <= 32));
    }

    #[test]
    fn print_settings_reject_invalid_width_copies_and_lengths() {
        let mut settings = PrintSettings {
            paper_width_chars: 40,
            ..PrintSettings::default()
        };
        assert_eq!(
            settings.validate(),
            Err(super::PrintSettingsError::InvalidPaperWidth)
        );
        settings.paper_width_chars = 42;
        settings.copies = 4;
        assert_eq!(
            settings.validate(),
            Err(super::PrintSettingsError::InvalidCopies)
        );
        settings.copies = 1;
        settings.footer_terms = "x".repeat(501);
        assert!(matches!(
            settings.validate(),
            Err(super::PrintSettingsError::FieldTooLong {
                field: "footer/terms",
                ..
            })
        ));
    }

    #[test]
    fn a_register_sheet_lists_patient_prescriber_and_schedule() {
        let sheet = PrescriptionSheet {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            from: "2026-11-01".to_owned(),
            to: "2026-11-30".to_owned(),
            entries: vec![RegisterEntry {
                date: "2026-11-28".to_owned(),
                invoice_number: "B1P1/26-27/0001".to_owned(),
                patient_name: "Meena".to_owned(),
                patient_address: "12 Anna Salai, Chennai".to_owned(),
                prescriber_name: "Dr. Priya".to_owned(),
                prescriber_registration_number: "TN-MC-1234".to_owned(),
                prescription_number: "RX-100".to_owned(),
                medicine_name: "Amoxicillin 500".to_owned(),
                schedule: "H1".to_owned(),
                batch_number: "B-002".to_owned(),
                units: 2,
            }],
        };

        let text = render_prescription_sheet(&sheet);

        assert!(text.contains("Entries: 1"));
        assert!(text.contains("Patient   Meena"));
        assert!(text.contains("Reg. no.  TN-MC-1234"));
        assert!(text.contains("Medicine  Amoxicillin 500 [H1]"));
    }
}
