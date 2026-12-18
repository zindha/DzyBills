//! Bills, tax-inclusive line pricing, and invoice numbering.

use core::fmt::{self, Display, Formatter};
use std::collections::HashSet;

use thiserror::Error;

use crate::{BusinessDate, Money};

/// The maximum length accepted for an invoice text field.
const MAX_TEXT_LENGTH: usize = 200;

/// A billing rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BillingError {
    /// A bill was submitted without any medicine.
    #[error("add at least one medicine to the bill")]
    NoLines,
    /// The same medicine appears on more than one bill line.
    #[error("each medicine can appear only once on a bill")]
    DuplicateLine,
    /// A line quantity is zero or negative.
    #[error("units must be a whole number greater than zero")]
    InvalidQuantity,
    /// A unit price is negative.
    #[error("unit price must not be negative")]
    InvalidPrice,
    /// A line discount is outside the inclusive 0%-100% range.
    #[error("discount must be between 0 and 100 percent")]
    InvalidDiscount,
    /// A split-tender amount is zero or negative.
    #[error("each payment amount must be greater than zero")]
    InvalidTenderAmount,
    /// The same payment mode appears twice in a split tender.
    #[error("each payment mode can appear only once on a bill")]
    DuplicateTender,
    /// The first split tender is not the bill's payment mode.
    #[error("the first payment must match the bill payment mode")]
    TenderModeMismatch,
    /// The GST rate is not one of the supported slabs.
    #[error("GST rate must be 0, 5, 12, or 18 percent")]
    InvalidGstRate,
    /// Totals exceeded the supported amount range.
    #[error("invoice totals exceed the supported amount")]
    AmountOverflow,
    /// The optional customer phone is not a mobile number.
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
    /// The branch invoice prefix is unusable.
    #[error("invoice prefix must contain 1-6 letters, numbers, hyphens, or slashes")]
    InvalidInvoicePrefix,
    /// The invoice sequence is below one.
    #[error("invoice sequence must be at least 1")]
    InvalidInvoiceSequence,
    /// The place-of-supply state code is malformed.
    #[error("place of supply must be a two-digit GST state code")]
    InvalidPlaceOfSupply,
    /// The place of supply conflicts with the customer GSTIN.
    #[error("place of supply does not match the customer GSTIN state")]
    PlaceOfSupplyMismatch,
    /// Scheduled medicines need prescriber and patient details.
    #[error(
        "scheduled medicines need the patient name, patient address, prescriber name, and prescriber registration number"
    )]
    PrescriptionDetailsRequired,
    /// A return exceeds the units still returnable on the bill line.
    #[error("cannot return {requested} units when only {available} remain returnable")]
    ReturnExceedsSold {
        /// Units requested for return.
        requested: i64,
        /// Units remaining on the original line.
        available: i64,
    },
    /// Ship-to details need a customer with a GSTIN.
    #[error("ship-to details need a customer account with a GSTIN")]
    ShipToRequiresBuyerGstin,
    /// The ship-to GSTIN is malformed.
    #[error("ship-to GSTIN must be 15 letters or digits")]
    InvalidShipToGstin,
    /// Export invoices cannot carry Indian ship-to details.
    #[error(
        "export invoices cannot carry ship-to details; use the customer fields for the foreign buyer"
    )]
    ExportShipToNotAllowed,
    /// Exports use place of supply 96.
    #[error("export place of supply is fixed at 96 (outside India)")]
    ExportPlaceOfSupply,
    /// SEZ supplies need the SEZ recipient GSTIN.
    #[error("SEZ supplies need the SEZ recipient GSTIN on the customer")]
    SezRequiresBuyerGstin,
}

/// How a customer paid for a bill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum PaymentMode {
    /// Paid in cash.
    #[default]
    Cash,
    /// Paid through a UPI application.
    Upi,
    /// Paid by debit or credit card.
    Card,
    /// Carried on the customer's account.
    Credit,
}

impl PaymentMode {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Upi => "upi",
            Self::Card => "card",
            Self::Credit => "credit",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cash => "Cash",
            Self::Upi => "UPI",
            Self::Card => "Card",
            Self::Credit => "Credit",
        }
    }

    /// Reads a payment mode from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "cash" => Some(Self::Cash),
            "upi" => Some(Self::Upi),
            "card" => Some(Self::Card),
            "credit" => Some(Self::Credit),
            _ => None,
        }
    }
}

impl Display for PaymentMode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// One medicine requested on a bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleLineDraft {
    /// The medicine to dispense.
    pub medicine_id: String,
    /// Units requested in dispensing units.
    pub units: i64,
    /// The line discount in basis points, where 10,000 means 100%.
    pub discount_bp: u16,
}

impl SaleLineDraft {
    /// Creates a sale line with no discount.
    #[must_use]
    pub fn new(medicine_id: impl Into<String>, units: i64) -> Self {
        Self {
            medicine_id: medicine_id.into(),
            units,
            discount_bp: 0,
        }
    }

    /// Sets the line discount in basis points.
    #[must_use]
    pub const fn with_discount_bp(mut self, discount_bp: u16) -> Self {
        self.discount_bp = discount_bp;
        self
    }
}

/// One payment tender on a bill, used for split payments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenderDraft {
    /// How this portion was paid.
    pub mode: PaymentMode,
    /// Amount paid with this mode, in integer paise.
    pub amount: Money,
}

/// The fields needed to issue a bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceDraft {
    /// The optional customer master identity carrying the balance or points.
    ///
    /// With [`PaymentMode::Credit`] the post-redemption payable is posted to
    /// that customer's ledger. For any payment mode, the identity earns loyalty
    /// points on the bill and may redeem points at checkout.
    pub customer_id: Option<String>,
    /// The optional customer name.
    pub customer_name: Option<String>,
    /// The optional customer mobile number.
    pub customer_phone: Option<String>,
    /// The optional customer address used by the prescription register.
    pub patient_address: Option<String>,
    /// The optional prescriber name.
    pub doctor_name: Option<String>,
    /// The optional prescriber registration number used by the register.
    pub prescriber_registration_number: Option<String>,
    /// The optional prescription number.
    pub prescription_number: Option<String>,
    /// How the customer pays (the main, first tender).
    pub payment_mode: PaymentMode,
    /// Split tenders summing to the payable amount. Empty keeps the legacy
    /// single-mode behaviour: the whole payable is paid by `payment_mode`.
    pub tenders: Vec<TenderDraft>,
    /// The medicines on the bill.
    pub lines: Vec<SaleLineDraft>,
}

impl InvoiceDraft {
    /// Sets the customer master identity carrying the balance.
    #[must_use]
    pub fn for_customer(mut self, customer_id: impl Into<String>) -> Self {
        self.customer_id = Some(customer_id.into());
        self
    }

    /// Validates the bill before stock is allocated.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), BillingError> {
        if self.lines.is_empty() {
            return Err(BillingError::NoLines);
        }

        let mut seen = HashSet::with_capacity(self.lines.len());
        for line in &self.lines {
            if line.medicine_id.trim().is_empty() {
                return Err(BillingError::NoLines);
            }
            if line.units <= 0 {
                return Err(BillingError::InvalidQuantity);
            }
            if line.discount_bp > 10_000 {
                return Err(BillingError::InvalidDiscount);
            }
            if !seen.insert(line.medicine_id.trim()) {
                return Err(BillingError::DuplicateLine);
            }
        }

        let mut tender_modes = HashSet::with_capacity(self.tenders.len());
        for (index, tender) in self.tenders.iter().enumerate() {
            if tender.amount.paise() <= 0 {
                return Err(BillingError::InvalidTenderAmount);
            }
            if !tender_modes.insert(tender.mode) {
                return Err(BillingError::DuplicateTender);
            }
            if index == 0 && tender.mode != self.payment_mode {
                return Err(BillingError::TenderModeMismatch);
            }
        }

        validate_optional_text("customer name", self.customer_name.as_deref())?;
        validate_optional_text("patient address", self.patient_address.as_deref())?;
        validate_optional_text("doctor name", self.doctor_name.as_deref())?;
        validate_optional_text(
            "prescriber registration number",
            self.prescriber_registration_number.as_deref(),
        )?;
        validate_optional_text("prescription number", self.prescription_number.as_deref())?;
        if let Some(phone) = self.customer_phone.as_deref() {
            validate_phone(phone)?;
        }

        Ok(())
    }
}

/// The tax-inclusive split of one batch line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineTotals {
    /// The tax-inclusive amount before discount.
    pub gross: Money,
    /// The discount deducted from the gross amount.
    pub discount: Money,
    /// The taxable value after removing GST.
    pub taxable: Money,
    /// The central GST share.
    pub cgst: Money,
    /// The state GST share.
    pub sgst: Money,
    /// The integrated GST share for inter-state sales.
    pub igst: Money,
    /// The printed line total, including GST.
    pub total: Money,
}

/// The totals printed on an invoice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvoiceTotals {
    /// The tax-inclusive amount before all line discounts.
    pub gross: Money,
    /// The total discount across all lines.
    pub discount: Money,
    /// The taxable value across all lines.
    pub taxable: Money,
    /// The central GST across all lines.
    pub cgst: Money,
    /// The state GST across all lines.
    pub sgst: Money,
    /// The integrated GST across all lines.
    pub igst: Money,
    /// The exact sum of the line totals.
    pub total: Money,
    /// The adjustment applied to reach a whole-rupee total.
    pub round_off: Money,
    /// The payable amount.
    pub grand_total: Money,
}

/// Splits a tax-inclusive line into taxable value, `CGST`, and `SGST`.
///
/// Tamil Nadu sales are intra-state, so the GST is split equally between the
/// central and state shares. Odd paise go to the state share.
///
/// # Errors
///
/// Returns [`BillingError::InvalidQuantity`], [`BillingError::InvalidPrice`],
/// [`BillingError::InvalidGstRate`], or [`BillingError::AmountOverflow`] for an
/// unusable line.
pub fn tax_inclusive_line(
    units: i64,
    unit_price: Money,
    gst_rate_percent: u8,
) -> Result<LineTotals, BillingError> {
    tax_inclusive_line_with_discount(units, unit_price, gst_rate_percent, 0)
}

/// Splits a tax-inclusive line after applying a basis-point discount.
///
/// The discount is rounded to the nearest paise using integer arithmetic. GST
/// is then removed from the discounted inclusive value, so tax is never charged
/// on the amount given away.
///
/// # Errors
///
/// Returns [`BillingError::InvalidQuantity`], [`BillingError::InvalidPrice`],
/// [`BillingError::InvalidDiscount`], [`BillingError::InvalidGstRate`], or
/// [`BillingError::AmountOverflow`] for an unusable line.
pub fn tax_inclusive_line_with_discount(
    units: i64,
    unit_price: Money,
    gst_rate_percent: u8,
    discount_bp: u16,
) -> Result<LineTotals, BillingError> {
    tax_inclusive_line_with_place(units, unit_price, gst_rate_percent, discount_bp, false)
}

/// Splits a tax-inclusive line for an intra-state or inter-state sale.
///
/// Intra-state lines split GST into CGST and SGST; inter-state lines book the
/// whole tax as IGST.
///
/// # Errors
///
/// Returns the same errors as [`tax_inclusive_line_with_discount`].
pub fn tax_inclusive_line_with_place(
    units: i64,
    unit_price: Money,
    gst_rate_percent: u8,
    discount_bp: u16,
    inter_state: bool,
) -> Result<LineTotals, BillingError> {
    tax_inclusive_line_with_split(
        units,
        unit_price,
        gst_rate_percent,
        discount_bp,
        if inter_state {
            crate::GstSplit::InterState
        } else {
            crate::GstSplit::IntraState
        },
    )
}

/// Splits a tax-inclusive line according to an intra-state, inter-state or
/// zero-rated GST split.
///
/// Zero-rated lines carry no GST: the discounted price is the taxable value.
///
/// # Errors
///
/// Returns the same errors as [`tax_inclusive_line_with_discount`].
pub fn tax_inclusive_line_with_split(
    units: i64,
    unit_price: Money,
    gst_rate_percent: u8,
    discount_bp: u16,
    split: crate::GstSplit,
) -> Result<LineTotals, BillingError> {
    if units <= 0 {
        return Err(BillingError::InvalidQuantity);
    }
    if unit_price.is_negative() {
        return Err(BillingError::InvalidPrice);
    }
    if discount_bp > 10_000 {
        return Err(BillingError::InvalidDiscount);
    }
    if !matches!(gst_rate_percent, 0 | 5 | 12 | 18) {
        return Err(BillingError::InvalidGstRate);
    }

    let gross_paise = units
        .checked_mul(unit_price.paise())
        .ok_or(BillingError::AmountOverflow)?;
    let discount_paise = gross_paise
        .checked_mul(i64::from(discount_bp))
        .and_then(|amount| amount.checked_add(5_000))
        .ok_or(BillingError::AmountOverflow)?
        / 10_000;
    let total_paise = gross_paise
        .checked_sub(discount_paise)
        .ok_or(BillingError::AmountOverflow)?;
    let gross = Money::from_paise(gross_paise);
    let discount = Money::from_paise(discount_paise);
    let total = Money::from_paise(total_paise);
    if gst_rate_percent == 0 || split == crate::GstSplit::ZeroRated {
        return Ok(LineTotals {
            gross,
            discount,
            taxable: total,
            cgst: Money::ZERO,
            sgst: Money::ZERO,
            igst: Money::ZERO,
            total,
        });
    }

    let denominator = i64::from(gst_rate_percent) + 100;
    let numerator = total_paise
        .checked_mul(100)
        .ok_or(BillingError::AmountOverflow)?;
    let taxable_paise = numerator
        .checked_add(denominator / 2)
        .ok_or(BillingError::AmountOverflow)?
        / denominator;
    let tax_paise = total_paise - taxable_paise;
    let (cgst_paise, sgst_paise, igst_paise) = if split == crate::GstSplit::InterState {
        (0, 0, tax_paise)
    } else {
        let cgst = tax_paise / 2;
        (cgst, tax_paise - cgst, 0)
    };

    Ok(LineTotals {
        gross,
        discount,
        taxable: Money::from_paise(taxable_paise),
        cgst: Money::from_paise(cgst_paise),
        sgst: Money::from_paise(sgst_paise),
        igst: Money::from_paise(igst_paise),
        total,
    })
}

/// Adds the line totals and rounds the payable amount to a whole rupee.
///
/// # Errors
///
/// Returns [`BillingError::NoLines`] for an empty list or
/// [`BillingError::AmountOverflow`] when the sums overflow.
pub fn invoice_totals(lines: &[LineTotals]) -> Result<InvoiceTotals, BillingError> {
    if lines.is_empty() {
        return Err(BillingError::NoLines);
    }

    let mut taxable = 0_i64;
    let mut gross = 0_i64;
    let mut discount = 0_i64;
    let mut cgst = 0_i64;
    let mut sgst = 0_i64;
    let mut igst = 0_i64;
    let mut total = 0_i64;
    for line in lines {
        gross = gross
            .checked_add(line.gross.paise())
            .ok_or(BillingError::AmountOverflow)?;
        discount = discount
            .checked_add(line.discount.paise())
            .ok_or(BillingError::AmountOverflow)?;
        taxable = taxable
            .checked_add(line.taxable.paise())
            .ok_or(BillingError::AmountOverflow)?;
        cgst = cgst
            .checked_add(line.cgst.paise())
            .ok_or(BillingError::AmountOverflow)?;
        sgst = sgst
            .checked_add(line.sgst.paise())
            .ok_or(BillingError::AmountOverflow)?;
        igst = igst
            .checked_add(line.igst.paise())
            .ok_or(BillingError::AmountOverflow)?;
        total = total
            .checked_add(line.total.paise())
            .ok_or(BillingError::AmountOverflow)?;
    }

    let rounded_total = total.checked_add(50).ok_or(BillingError::AmountOverflow)? / 100 * 100;

    Ok(InvoiceTotals {
        gross: Money::from_paise(gross),
        discount: Money::from_paise(discount),
        taxable: Money::from_paise(taxable),
        cgst: Money::from_paise(cgst),
        sgst: Money::from_paise(sgst),
        igst: Money::from_paise(igst),
        total: Money::from_paise(total),
        round_off: Money::from_paise(rounded_total - total),
        grand_total: Money::from_paise(rounded_total),
    })
}

/// Returns the first day of the Indian fiscal year that contains `date`.
#[must_use]
pub fn fiscal_year_start(date: BusinessDate) -> i32 {
    if date.month() >= 4 {
        date.year()
    } else {
        date.year() - 1
    }
}

/// Returns a fiscal year label such as `26-27` for a start year of 2026.
#[must_use]
pub fn fiscal_year_label(start_year: i32) -> String {
    format!(
        "{:02}-{:02}",
        start_year.rem_euclid(100),
        (start_year + 1).rem_euclid(100)
    )
}

/// Builds a branch invoice number such as `B1P1/26-27/0001`.
///
/// # Errors
///
/// Returns [`BillingError::InvalidInvoicePrefix`] for an unusable prefix and
/// [`BillingError::InvalidInvoiceSequence`] for a sequence below one.
pub fn format_invoice_number(
    prefix: &str,
    date: BusinessDate,
    sequence: i64,
) -> Result<String, BillingError> {
    let prefix = prefix.trim();
    let length = prefix.chars().count();
    if !(1..=6).contains(&length)
        || !prefix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '/'))
    {
        return Err(BillingError::InvalidInvoicePrefix);
    }
    if sequence < 1 {
        return Err(BillingError::InvalidInvoiceSequence);
    }

    let label = fiscal_year_label(fiscal_year_start(date));
    Ok(format!("{prefix}/{label}/{sequence:04}"))
}

/// Builds a terminal-scoped invoice number such as `A-MAIN/26-27/0001`.
///
/// Multi-terminal branches share one invoice prefix, so each terminal
/// issues its own series; the sequence stays per-terminal while the
/// terminal code keeps numbers unique across terminals.
///
/// # Errors
///
/// Returns [`BillingError::InvalidInvoicePrefix`] when the terminal code is
/// not 1-8 ASCII alphanumeric/`-` characters, or the same errors as
/// [`format_invoice_number`].
pub fn format_invoice_number_with_code(
    prefix: &str,
    code: &str,
    date: BusinessDate,
    sequence: i64,
) -> Result<String, BillingError> {
    let code = code.trim();
    if !(1..=8).contains(&code.chars().count())
        || !code
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err(BillingError::InvalidInvoicePrefix);
    }
    let plain = format_invoice_number(prefix, date, sequence)?;
    let prefix_len = prefix.trim().len();
    Ok(format!(
        "{}-{code}{}",
        &plain[..prefix_len],
        &plain[prefix_len..]
    ))
}

/// Builds a credit note number such as `B1P1/26-27/0001-R01`.
///
/// # Errors
///
/// Returns [`BillingError::InvalidInvoiceSequence`] when the sequence is below one
/// or the invoice number is empty.
pub fn format_credit_note_number(
    invoice_number: &str,
    sequence: i64,
) -> Result<String, BillingError> {
    if invoice_number.trim().is_empty() {
        return Err(BillingError::InvalidInvoicePrefix);
    }
    if sequence < 1 {
        return Err(BillingError::InvalidInvoiceSequence);
    }
    Ok(format!("{}-R{sequence:02}", invoice_number.trim()))
}

pub(crate) fn validate_optional_text(
    field: &'static str,
    value: Option<&str>,
) -> Result<(), BillingError> {
    let Some(text) = value else {
        return Ok(());
    };
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(BillingError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

pub(crate) fn validate_phone(phone: &str) -> Result<(), BillingError> {
    let trimmed = phone.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let valid = trimmed.len() == 10
        && trimmed.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(trimmed.as_bytes().first(), Some(b'6'..=b'9'));
    if !valid {
        return Err(BillingError::InvalidCustomerPhone);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::Money;

    use super::{
        BillingError, InvoiceDraft, InvoiceTotals, LineTotals, PaymentMode, SaleLineDraft,
        TenderDraft, fiscal_year_start, format_credit_note_number, format_invoice_number,
        format_invoice_number_with_code, invoice_totals, tax_inclusive_line,
    };

    fn date(text: &str) -> crate::BusinessDate {
        crate::BusinessDate::parse(text).unwrap()
    }

    fn draft() -> InvoiceDraft {
        InvoiceDraft {
            customer_id: None,
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            patient_address: Some("12 Anna Salai, Chennai".to_owned()),
            doctor_name: Some("Dr. Priya".to_owned()),
            prescriber_registration_number: Some("TN-MC-1234".to_owned()),
            prescription_number: Some("RX-100".to_owned()),
            payment_mode: PaymentMode::Upi,
            tenders: Vec::new(),
            lines: vec![SaleLineDraft {
                medicine_id: "medicine-1".to_owned(),
                units: 2,
                discount_bp: 0,
            }],
        }
    }

    #[test]
    fn a_complete_bill_is_accepted() {
        assert_eq!(draft().validate(), Ok(()));
    }

    #[test]
    fn split_tender_rules_are_enforced() {
        let tender = |mode: PaymentMode, paise: i64| TenderDraft {
            mode,
            amount: Money::from_paise(paise),
        };

        let mut split = draft();
        split.tenders = vec![
            tender(PaymentMode::Upi, 600),
            tender(PaymentMode::Cash, 400),
        ];
        assert_eq!(split.validate(), Ok(()));

        let mut zero = draft();
        zero.tenders = vec![tender(PaymentMode::Upi, 0)];
        assert_eq!(zero.validate(), Err(BillingError::InvalidTenderAmount));

        let mut duplicate = draft();
        duplicate.tenders = vec![tender(PaymentMode::Upi, 100), tender(PaymentMode::Upi, 100)];
        assert_eq!(duplicate.validate(), Err(BillingError::DuplicateTender));

        let mut wrong_main = draft();
        wrong_main.tenders = vec![tender(PaymentMode::Cash, 100)];
        assert_eq!(wrong_main.validate(), Err(BillingError::TenderModeMismatch));
    }

    #[test]
    fn bills_need_lines_and_unique_medicines() {
        let mut bill = draft();
        bill.lines.clear();
        assert_eq!(bill.validate(), Err(BillingError::NoLines));

        let mut bill = draft();
        bill.lines.push(SaleLineDraft {
            medicine_id: "medicine-1".to_owned(),
            units: 1,
            discount_bp: 0,
        });
        assert_eq!(bill.validate(), Err(BillingError::DuplicateLine));

        let mut bill = draft();
        bill.lines[0].units = 0;
        assert_eq!(bill.validate(), Err(BillingError::InvalidQuantity));
    }

    #[test]
    fn bills_reject_bad_phone_numbers() {
        let mut bill = draft();
        bill.customer_phone = Some("12345".to_owned());
        assert_eq!(bill.validate(), Err(BillingError::InvalidCustomerPhone));

        bill.customer_phone = Some("1234567890".to_owned());
        assert_eq!(bill.validate(), Err(BillingError::InvalidCustomerPhone));
    }

    #[test]
    fn tax_inclusive_split_removes_gst_from_the_printed_price() {
        let line = tax_inclusive_line(1, Money::from_paise(10_000), 12).unwrap();

        assert_eq!(line.total, Money::from_paise(10_000));
        assert_eq!(line.taxable, Money::from_paise(8_929));
        assert_eq!(line.cgst, Money::from_paise(535));
        assert_eq!(line.sgst, Money::from_paise(536));
        assert_eq!(
            line.taxable.paise() + line.cgst.paise() + line.sgst.paise(),
            line.total.paise()
        );
    }

    #[test]
    fn zero_gst_keeps_the_printed_price_as_taxable_value() {
        let line = tax_inclusive_line(3, Money::from_paise(500), 0).unwrap();

        assert_eq!(line.taxable, Money::from_paise(1_500));
        assert_eq!(line.cgst, Money::ZERO);
        assert_eq!(line.sgst, Money::ZERO);
    }

    #[test]
    fn invoice_totals_round_to_whole_rupees() {
        let totals = invoice_totals(&[LineTotals {
            gross: Money::from_paise(10_005),
            discount: Money::ZERO,
            taxable: Money::from_paise(8_929),
            cgst: Money::from_paise(535),
            sgst: Money::from_paise(536),
            igst: Money::ZERO,
            total: Money::from_paise(10_005),
        }])
        .unwrap();

        assert_eq!(
            totals,
            InvoiceTotals {
                gross: Money::from_paise(10_005),
                discount: Money::ZERO,
                taxable: Money::from_paise(8_929),
                cgst: Money::from_paise(535),
                sgst: Money::from_paise(536),
                igst: Money::ZERO,
                total: Money::from_paise(10_005),
                round_off: Money::from_paise(-5),
                grand_total: Money::from_paise(10_000),
            }
        );
    }

    #[test]
    fn invoice_totals_round_fifty_paise_up() {
        let totals = invoice_totals(&[LineTotals {
            gross: Money::from_paise(10_050),
            discount: Money::ZERO,
            taxable: Money::ZERO,
            cgst: Money::ZERO,
            sgst: Money::ZERO,
            igst: Money::ZERO,
            total: Money::from_paise(10_050),
        }])
        .unwrap();

        assert_eq!(totals.round_off, Money::from_paise(50));
        assert_eq!(totals.grand_total, Money::from_paise(10_100));
    }

    #[test]
    fn fiscal_year_changes_on_the_first_of_april() {
        assert_eq!(fiscal_year_start(date("2026-03-31")), 2025);
        assert_eq!(fiscal_year_start(date("2026-04-01")), 2026);
        assert_eq!(
            format_invoice_number("B1P1", date("2026-03-31"), 7).unwrap(),
            "B1P1/25-26/0007"
        );
        assert_eq!(
            format_invoice_number("B1P1", date("2026-04-01"), 1).unwrap(),
            "B1P1/26-27/0001"
        );
    }

    #[test]
    fn invoice_numbers_reject_bad_prefixes_and_sequences() {
        assert_eq!(
            format_invoice_number("", date("2026-04-01"), 1),
            Err(BillingError::InvalidInvoicePrefix)
        );
        assert_eq!(
            format_invoice_number("TOOLONGPREFIX", date("2026-04-01"), 1),
            Err(BillingError::InvalidInvoicePrefix)
        );
        assert_eq!(
            format_invoice_number("B1P1", date("2026-04-01"), 0),
            Err(BillingError::InvalidInvoiceSequence)
        );
    }

    #[test]
    fn terminal_scoped_invoice_numbers_keep_the_sequence() {
        assert_eq!(
            format_invoice_number_with_code("B1P1", "MAIN", date("2026-04-01"), 1).unwrap(),
            "B1P1-MAIN/26-27/0001"
        );
        assert_eq!(
            format_invoice_number_with_code("A", "TOOLONGCODE", date("2026-04-01"), 1),
            Err(BillingError::InvalidInvoicePrefix)
        );
        assert_eq!(
            format_invoice_number_with_code("A", "bad/code", date("2026-04-01"), 1),
            Err(BillingError::InvalidInvoicePrefix)
        );
    }

    #[test]
    fn credit_note_numbers_extend_the_bill_number() {
        assert_eq!(
            format_credit_note_number("B1P1/26-27/0007", 2).unwrap(),
            "B1P1/26-27/0007-R02"
        );
        assert_eq!(
            format_credit_note_number("", 1),
            Err(BillingError::InvalidInvoicePrefix)
        );
        assert_eq!(
            format_credit_note_number("B1P1/26-27/0007", 0),
            Err(BillingError::InvalidInvoiceSequence)
        );
    }

    #[test]
    fn tax_lines_reject_invalid_values() {
        assert_eq!(
            tax_inclusive_line(0, Money::from_paise(100), 12),
            Err(BillingError::InvalidQuantity)
        );
        assert_eq!(
            tax_inclusive_line(1, Money::from_paise(-1), 12),
            Err(BillingError::InvalidPrice)
        );
        assert_eq!(
            tax_inclusive_line(1, Money::from_paise(100), 7),
            Err(BillingError::InvalidGstRate)
        );
    }

    #[test]
    fn discounted_tax_line_rounds_discount_and_splits_gst_on_net_value() {
        let line = super::tax_inclusive_line_with_discount(3, Money::from_paise(2_001), 12, 1_000)
            .unwrap();

        assert_eq!(line.gross, Money::from_paise(6_003));
        assert_eq!(line.discount, Money::from_paise(600));
        assert_eq!(line.total, Money::from_paise(5_403));
        assert_eq!(line.taxable, Money::from_paise(4_824));
        assert_eq!(line.cgst, Money::from_paise(289));
        assert_eq!(line.sgst, Money::from_paise(290));
    }

    #[test]
    fn discount_boundaries_are_supported_and_out_of_range_is_rejected() {
        let no_discount =
            super::tax_inclusive_line_with_discount(1, Money::from_paise(10_000), 12, 0).unwrap();
        assert_eq!(no_discount.discount, Money::ZERO);

        let full_discount =
            super::tax_inclusive_line_with_discount(1, Money::from_paise(10_000), 12, 10_000)
                .unwrap();
        assert_eq!(full_discount.total, Money::ZERO);

        assert_eq!(
            super::tax_inclusive_line_with_discount(1, Money::from_paise(100), 12, 10_001),
            Err(BillingError::InvalidDiscount)
        );
    }

    #[test]
    fn discount_half_paise_rounds_up_without_rounding_the_unit_rate() {
        let line =
            super::tax_inclusive_line_with_discount(1, Money::from_paise(105), 0, 1_000).unwrap();
        assert_eq!(line.gross, Money::from_paise(105));
        assert_eq!(line.discount, Money::from_paise(11));
        assert_eq!(line.total, Money::from_paise(94));
        assert_eq!(line.taxable, Money::from_paise(94));
    }

    #[test]
    fn bill_line_constructor_defaults_to_zero_and_draft_rejects_invalid_discount() {
        let mut draft = draft();
        draft.lines = vec![SaleLineDraft::new("medicine-1", 2)];
        assert_eq!(draft.lines[0].discount_bp, 0);
        assert_eq!(draft.validate(), Ok(()));
        draft.lines[0] = SaleLineDraft::new("medicine-1", 2).with_discount_bp(10_001);
        assert_eq!(draft.validate(), Err(BillingError::InvalidDiscount));
    }

    #[test]
    fn discount_arithmetic_returns_overflow_instead_of_wrapping() {
        for (units, price, discount_bp) in [(2, i64::MAX, 0), (1, i64::MAX, 10_000)] {
            assert_eq!(
                super::tax_inclusive_line_with_discount(
                    units,
                    Money::from_paise(price),
                    12,
                    discount_bp,
                ),
                Err(BillingError::AmountOverflow)
            );
        }
    }
}
