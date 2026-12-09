//! Medicine masters, pack arithmetic, batches, and `FEFO` allocation.

use core::fmt::{self, Display, Formatter};
use std::collections::HashSet;

use thiserror::Error;

/// The maximum length accepted for a medicine text field.
const MAX_TEXT_LENGTH: usize = 120;

/// The maximum length accepted for a batch number.
const MAX_BATCH_NUMBER_LENGTH: usize = 40;
/// The maximum length accepted for a rack label.
const MAX_RACK_LENGTH: usize = 40;
/// The maximum length accepted for a bin label.
const MAX_BIN_LENGTH: usize = 20;

/// An inventory rule failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum InventoryError {
    /// A required text field was empty.
    #[error("{field} is required")]
    RequiredField {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A text field exceeded the supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong {
        /// The field shown to the user.
        field: &'static str,
        /// The longest accepted value.
        max: usize,
    },
    /// The GST rate is not one of the supported slabs.
    #[error("GST rate must be 0, 5, 12, or 18 percent")]
    InvalidGstRate,
    /// The HSN code is not 4 to 8 digits.
    #[error("HSN code must contain 4 to 8 digits")]
    InvalidHsnCode,
    /// A barcode does not look like a retail barcode.
    #[error("barcode must contain 6 to 20 letters or digits")]
    InvalidBarcode,
    /// A batch number contains unsupported characters.
    #[error("batch number must contain 1 to 40 letters, digits, dots, hyphens, or slashes")]
    InvalidBatchNumber,
    /// A whole-number field is not positive.
    #[error("{field} must be a whole number greater than zero")]
    InvalidPositiveInteger {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A whole-number field is negative.
    #[error("{field} must be a whole number of zero or more")]
    InvalidNonNegativeInteger {
        /// The field shown to the user.
        field: &'static str,
    },
    /// A money value could not be read.
    #[error("amount must be a non-negative rupee value with at most two decimals")]
    InvalidAmount,
    /// A calendar date is invalid.
    #[error("date must be a valid calendar date in YYYY-MM-DD form")]
    InvalidDate,
    /// A batch's expiry date is in the past.
    #[error("batch {batch_number} expired on {expired_on} and cannot be received")]
    ExpiredBatch {
        /// The rejected batch number.
        batch_number: String,
        /// The expiry date in ISO form.
        expired_on: String,
    },
    /// There is not enough non-expired stock to fulfil a request.
    #[error("requested {requested} units but only {available} are available")]
    InsufficientStock {
        /// Units requested.
        requested: i64,
        /// Units available in non-expired batches.
        available: i64,
    },
    /// A quantity was zero or negative.
    #[error("quantity must be greater than zero")]
    NonPositiveQuantity,
    /// Pack arithmetic exceeded the supported quantity range.
    #[error("pack conversion exceeds the supported quantity range")]
    QuantityOverflow,
    /// A stock audit was submitted without any batch.
    #[error("add at least one batch to the stock audit")]
    EmptyAudit,
    /// The same batch appears on more than one audit line.
    #[error("each batch can appear only once in a stock audit")]
    DuplicateAuditLine,
    /// An audit count is negative.
    #[error("counted units must be zero or more")]
    InvalidCountedUnits,
}

/// A monetary amount stored as whole paise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Money(i64);

impl Money {
    /// A zero amount.
    pub const ZERO: Self = Self(0);

    /// Wraps an amount in paise.
    #[must_use]
    pub const fn from_paise(paise: i64) -> Self {
        Self(paise)
    }

    /// Returns the amount in paise.
    #[must_use]
    pub const fn paise(self) -> i64 {
        self.0
    }

    /// Reports whether the amount is below zero.
    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// Parses a non-negative rupee amount such as `12`, `12.5`, or `12.50`.
    ///
    /// # Errors
    ///
    /// Returns [`InventoryError::InvalidAmount`] when the text is empty, negative,
    /// has more than two decimal places, or is not a plain number.
    pub fn parse_rupees(text: &str) -> Result<Self, InventoryError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(InventoryError::InvalidAmount);
        }

        let (whole_text, fraction_text) = match trimmed.split_once('.') {
            Some((whole, fraction)) => {
                if fraction.is_empty() {
                    return Err(InventoryError::InvalidAmount);
                }
                (whole, fraction)
            }
            None => (trimmed, ""),
        };

        if whole_text.is_empty()
            || !whole_text.bytes().all(|byte| byte.is_ascii_digit())
            || !fraction_text.bytes().all(|byte| byte.is_ascii_digit())
            || fraction_text.len() > 2
        {
            return Err(InventoryError::InvalidAmount);
        }

        let whole_rupees = whole_text
            .parse::<i64>()
            .map_err(|_| InventoryError::InvalidAmount)?;
        let fraction_paise = match fraction_text.len() {
            0 => 0,
            1 => {
                fraction_text
                    .parse::<i64>()
                    .map_err(|_| InventoryError::InvalidAmount)?
                    * 10
            }
            _ => fraction_text
                .parse::<i64>()
                .map_err(|_| InventoryError::InvalidAmount)?,
        };

        whole_rupees
            .checked_mul(100)
            .and_then(|paise| paise.checked_add(fraction_paise))
            .map(Self)
            .ok_or(InventoryError::InvalidAmount)
    }
}

impl Display for Money {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let absolute = self.0.unsigned_abs();
        let sign = if self.0 < 0 { "-" } else { "" };
        write!(formatter, "{sign}{}.{:02}", absolute / 100, absolute % 100)
    }
}

/// A validated calendar date without a time or timezone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BusinessDate {
    year: i32,
    month: u8,
    day: u8,
}

impl BusinessDate {
    /// Creates a date after checking the calendar rules.
    ///
    /// # Errors
    ///
    /// Returns [`InventoryError::InvalidDate`] for an impossible date or a year
    /// outside 1900-2999.
    pub fn new(year: i32, month: u8, day: u8) -> Result<Self, InventoryError> {
        if !(1900..=2999).contains(&year)
            || !(1..=12).contains(&month)
            || day == 0
            || day > days_in_month(year, month)
        {
            return Err(InventoryError::InvalidDate);
        }

        Ok(Self { year, month, day })
    }

    /// Parses a date written as `YYYY-MM-DD`.
    ///
    /// # Errors
    ///
    /// Returns [`InventoryError::InvalidDate`] for any other shape or value.
    pub fn parse(text: &str) -> Result<Self, InventoryError> {
        let mut parts = text.trim().split('-');
        let (Some(year_text), Some(month_text), Some(day_text), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(InventoryError::InvalidDate);
        };

        let year = year_text
            .parse::<i32>()
            .map_err(|_| InventoryError::InvalidDate)?;
        let month = month_text
            .parse::<u8>()
            .map_err(|_| InventoryError::InvalidDate)?;
        let day = day_text
            .parse::<u8>()
            .map_err(|_| InventoryError::InvalidDate)?;

        Self::new(year, month, day)
    }

    /// Parses a printed pack expiry as `MM/YY`, `MM/YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    ///
    /// Month-only values expire on the last calendar day of that month. A
    /// two-digit year means 2000-2099; a full ISO date keeps its exact day.
    ///
    /// # Errors
    ///
    /// Returns [`InventoryError::InvalidDate`] for another shape, an impossible
    /// calendar value, or a year outside 1900-2999.
    pub fn parse_expiry(text: &str) -> Result<Self, InventoryError> {
        let text = text.trim();
        if text.len() == 10
            && text.bytes().enumerate().all(|(index, byte)| {
                if matches!(index, 4 | 7) {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            })
        {
            return Self::parse(text);
        }
        let (month_text, year_text) = if let Some((month, year)) = text.split_once('/') {
            if !matches!(year.len(), 2 | 4) {
                return Err(InventoryError::InvalidDate);
            }
            (month, year)
        } else if let Some((year, month)) = text.split_once('-') {
            if year.len() != 4 {
                return Err(InventoryError::InvalidDate);
            }
            (month, year)
        } else {
            return Err(InventoryError::InvalidDate);
        };
        if month_text.len() != 2
            || !month_text.bytes().all(|byte| byte.is_ascii_digit())
            || !year_text.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(InventoryError::InvalidDate);
        }
        let year = year_text
            .parse::<i32>()
            .map_err(|_| InventoryError::InvalidDate)?;
        let year = if year_text.len() == 2 {
            2000 + year
        } else {
            year
        };
        let month = month_text
            .parse::<u8>()
            .map_err(|_| InventoryError::InvalidDate)?;
        Self::new(year, month, days_in_month(year, month))
    }

    /// Returns the printed pack expiry as zero-padded `MM/YY`.
    #[must_use]
    pub fn format_expiry_mm_yy(self) -> String {
        format!("{:02}/{:02}", self.month, self.year % 100)
    }

    /// Returns the date in `YYYY-MM-DD` form.
    #[must_use]
    pub fn to_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Returns the calendar year.
    #[must_use]
    pub const fn year(self) -> i32 {
        self.year
    }

    /// Returns the calendar month, from 1 to 12.
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }
}

impl Display for BusinessDate {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02}",
            self.year, self.month, self.day
        )
    }
}

const fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// The statutory schedule printed on a medicine package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrugSchedule {
    /// A general-sale medicine with no scheduled warning.
    #[default]
    General,
    /// A Schedule H medicine sold on prescription.
    H,
    /// A Schedule H1 medicine with a separate prescription register.
    H1,
    /// A Schedule X medicine with restricted handling.
    X,
}

impl DrugSchedule {
    /// Returns the stable code stored in the database.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::H => "h",
            Self::H1 => "h1",
            Self::X => "x",
        }
    }

    /// Returns the label shown to pharmacy staff.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::H => "Schedule H",
            Self::H1 => "Schedule H1",
            Self::X => "Schedule X",
        }
    }

    /// Reads a schedule from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "general" => Some(Self::General),
            "h" => Some(Self::H),
            "h1" => Some(Self::H1),
            "x" => Some(Self::X),
            _ => None,
        }
    }
}

/// The strip and box layout used to convert packs into dispensing units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackConfiguration {
    /// Units (tablets, capsules, millilitres) in one strip.
    pub units_per_strip: i64,
    /// Strips in one full box.
    pub strips_per_box: i64,
}

impl PackConfiguration {
    /// A pack that is sold as single units.
    #[must_use]
    pub const fn single_unit() -> Self {
        Self {
            units_per_strip: 1,
            strips_per_box: 1,
        }
    }

    /// Checks that both pack sizes are positive.
    ///
    /// # Errors
    ///
    /// Returns [`InventoryError::InvalidPositiveInteger`] for a zero or negative size.
    pub fn validate(self) -> Result<(), InventoryError> {
        if self.units_per_strip <= 0 {
            return Err(InventoryError::InvalidPositiveInteger {
                field: "units per strip",
            });
        }
        if self.strips_per_box <= 0 {
            return Err(InventoryError::InvalidPositiveInteger {
                field: "strips per box",
            });
        }
        Ok(())
    }

    /// Returns the number of units in one full box.
    ///
    /// # Errors
    ///
    /// Returns a validation or overflow error for an unusable configuration.
    pub fn units_per_box(self) -> Result<i64, InventoryError> {
        self.validate()?;
        self.units_per_strip
            .checked_mul(self.strips_per_box)
            .ok_or(InventoryError::QuantityOverflow)
    }

    /// Converts a strip count into dispensing units.
    ///
    /// # Errors
    ///
    /// Returns a validation or overflow error for a negative strip count.
    pub fn units_for_strips(self, strips: i64) -> Result<i64, InventoryError> {
        if strips < 0 {
            return Err(InventoryError::InvalidNonNegativeInteger { field: "strips" });
        }
        self.validate()?;
        strips
            .checked_mul(self.units_per_strip)
            .ok_or(InventoryError::QuantityOverflow)
    }

    /// Converts a box count into dispensing units.
    ///
    /// # Errors
    ///
    /// Returns a validation or overflow error for a negative box count.
    pub fn units_for_boxes(self, boxes: i64) -> Result<i64, InventoryError> {
        if boxes < 0 {
            return Err(InventoryError::InvalidNonNegativeInteger { field: "boxes" });
        }
        boxes
            .checked_mul(self.units_per_box()?)
            .ok_or(InventoryError::QuantityOverflow)
    }
}

/// The fields needed to create a medicine master record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicineDraft {
    /// The brand or label name printed on the package.
    pub name: String,
    /// The generic or salt name.
    pub generic_name: Option<String>,
    /// The manufacturer shown on the pack.
    pub manufacturer: Option<String>,
    /// The strength such as `500 mg` or `125 mg/5 ml`.
    pub strength: Option<String>,
    /// The dosage form such as `Tablet` or `Syrup`.
    pub dosage_form: String,
    /// The statutory schedule.
    pub schedule: DrugSchedule,
    /// The GST HSN classification.
    pub hsn_code: String,
    /// The GST slab: 0, 5, 12, or 18 percent.
    pub gst_rate_percent: u8,
    /// The strip and box layout.
    pub pack: PackConfiguration,
    /// The stock level that triggers replenishment.
    pub reorder_level_units: i64,
    /// The optional scannable barcode.
    pub barcode: Option<String>,
}

impl MedicineDraft {
    /// Validates the medicine master fields.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), InventoryError> {
        require_text("medicine name", &self.name)?;
        require_text("dosage form", &self.dosage_form)?;
        validate_optional_text("generic name", self.generic_name.as_deref())?;
        validate_optional_text("manufacturer", self.manufacturer.as_deref())?;
        validate_optional_text("strength", self.strength.as_deref())?;
        validate_hsn(&self.hsn_code)?;
        if !matches!(self.gst_rate_percent, 0 | 5 | 12 | 18) {
            return Err(InventoryError::InvalidGstRate);
        }
        self.pack.validate()?;
        if self.reorder_level_units < 0 {
            return Err(InventoryError::InvalidNonNegativeInteger {
                field: "reorder level",
            });
        }
        if let Some(barcode) = self.barcode.as_deref() {
            validate_barcode(barcode)?;
        }
        Ok(())
    }
}

/// A purchase receipt for one medicine batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockReceipt {
    /// The manufacturer's batch or lot number.
    pub batch_number: String,
    /// The last day the batch may be dispensed.
    pub expiry: BusinessDate,
    /// Units received in dispensing units.
    pub units: i64,
    /// The landed cost of one dispensing unit.
    pub cost_per_unit: Money,
    /// The printed maximum retail price of one dispensing unit.
    pub mrp_per_unit: Money,
}

impl StockReceipt {
    /// Validates the receipt fields independently of the calendar.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the receipt.
    pub fn validate(&self) -> Result<(), InventoryError> {
        let batch_number = self.batch_number.trim();
        if batch_number.is_empty() {
            return Err(InventoryError::RequiredField {
                field: "batch number",
            });
        }
        if batch_number.chars().count() > MAX_BATCH_NUMBER_LENGTH
            || !batch_number.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '/' | '.')
            })
        {
            return Err(InventoryError::InvalidBatchNumber);
        }
        if self.units <= 0 {
            return Err(InventoryError::NonPositiveQuantity);
        }
        if self.cost_per_unit.is_negative() || self.mrp_per_unit.is_negative() {
            return Err(InventoryError::InvalidAmount);
        }
        Ok(())
    }

    /// Validates the receipt and rejects a batch that has already expired.
    ///
    /// # Errors
    ///
    /// Returns any validation error, or [`InventoryError::ExpiredBatch`] when the
    /// expiry date is before `today`.
    pub fn validate_for(&self, today: BusinessDate) -> Result<(), InventoryError> {
        self.validate()?;
        if self.expiry < today {
            return Err(InventoryError::ExpiredBatch {
                batch_number: self.batch_number.trim().to_owned(),
                expired_on: self.expiry.to_iso(),
            });
        }
        Ok(())
    }
}

/// A batch lot considered during first-expiry-first-out allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockLot {
    /// The stored batch identity.
    pub lot_id: String,
    /// The last day the batch may be dispensed.
    pub expiry: BusinessDate,
    /// The day the batch was received.
    pub received_on: BusinessDate,
    /// Units currently on hand.
    pub units_available: i64,
    /// The landed cost of one unit in this batch.
    pub cost_per_unit: Money,
}

/// The units taken from one batch for a dispensing request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allocation {
    /// The batch the units come from.
    pub lot_id: String,
    /// Units taken from that batch.
    pub units: i64,
    /// The landed cost of one unit in that batch.
    pub cost_per_unit: Money,
}

/// Allocates stock first-expiry-first-out across non-expired batches.
///
/// Batches with the same expiry are ordered by receipt day and then by batch
/// identity so the result is stable. Expired batches are never allocated.
///
/// # Errors
///
/// Returns [`InventoryError::NonPositiveQuantity`] for a zero or negative request
/// and [`InventoryError::InsufficientStock`] when the non-expired batches cannot
/// cover the request.
pub fn allocate_fefo(
    lots: &[StockLot],
    requested_units: i64,
    as_of: BusinessDate,
) -> Result<Vec<Allocation>, InventoryError> {
    if requested_units <= 0 {
        return Err(InventoryError::NonPositiveQuantity);
    }

    let mut eligible = lots
        .iter()
        .filter(|lot| lot.units_available > 0 && lot.expiry >= as_of)
        .collect::<Vec<_>>();
    eligible.sort_by(|left, right| {
        (left.expiry, left.received_on, &left.lot_id).cmp(&(
            right.expiry,
            right.received_on,
            &right.lot_id,
        ))
    });

    let mut remaining = requested_units;
    let mut available = 0_i64;
    let mut allocations = Vec::new();
    for lot in eligible {
        available = available.saturating_add(lot.units_available);
        if remaining == 0 {
            continue;
        }
        let units = lot.units_available.min(remaining);
        remaining -= units;
        allocations.push(Allocation {
            lot_id: lot.lot_id.clone(),
            units,
            cost_per_unit: lot.cost_per_unit,
        });
    }

    if remaining > 0 {
        return Err(InventoryError::InsufficientStock {
            requested: requested_units,
            available,
        });
    }

    Ok(allocations)
}

/// The direction and reason of a stock movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockMovementKind {
    /// The first count entered for a batch.
    Opening,
    /// Units received from a purchase.
    Purchase,
    /// Units handed to a customer.
    Sale,
    /// Units returned to the supplier.
    PurchaseReturn,
    /// Units returned by a customer.
    CustomerReturn,
    /// Units added after a physical count.
    AdjustmentIncrease,
    /// Units removed after a physical count or damage.
    AdjustmentDecrease,
    /// Units removed because the batch expired.
    ExpiryWriteOff,
    /// Units sent to another branch.
    TransferOut,
    /// Units received from another branch.
    TransferIn,
    /// Units restored after an in-transit transfer was cancelled.
    TransferCancel,
}

impl StockMovementKind {
    /// Returns the stable code stored in the ledger.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Purchase => "purchase",
            Self::Sale => "sale",
            Self::PurchaseReturn => "purchase_return",
            Self::CustomerReturn => "customer_return",
            Self::AdjustmentIncrease => "adjustment_increase",
            Self::AdjustmentDecrease => "adjustment_decrease",
            Self::ExpiryWriteOff => "expiry_write_off",
            Self::TransferOut => "transfer_out",
            Self::TransferIn => "transfer_in",
            Self::TransferCancel => "transfer_cancel",
        }
    }

    /// Reads a movement kind from its stable code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "opening" => Some(Self::Opening),
            "purchase" => Some(Self::Purchase),
            "sale" => Some(Self::Sale),
            "purchase_return" => Some(Self::PurchaseReturn),
            "customer_return" => Some(Self::CustomerReturn),
            "adjustment_increase" => Some(Self::AdjustmentIncrease),
            "adjustment_decrease" => Some(Self::AdjustmentDecrease),
            "expiry_write_off" => Some(Self::ExpiryWriteOff),
            "transfer_out" => Some(Self::TransferOut),
            "transfer_in" => Some(Self::TransferIn),
            "transfer_cancel" => Some(Self::TransferCancel),
            _ => None,
        }
    }
}

/// One batch count in a physical stock audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockAuditLineDraft {
    /// The medicine being counted.
    pub medicine_id: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The units physically counted.
    pub counted_units: i64,
}

/// The fields needed to record a physical stock audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockAuditDraft {
    /// The day the count was taken.
    pub date: BusinessDate,
    /// Optional notes about the audit.
    pub notes: Option<String>,
    /// The counted batches.
    pub lines: Vec<StockAuditLineDraft>,
}

impl StockAuditDraft {
    /// Validates the audit before stock is adjusted.
    ///
    /// # Errors
    ///
    /// Returns the first missing or invalid field found in the draft.
    pub fn validate(&self) -> Result<(), InventoryError> {
        if self.lines.is_empty() {
            return Err(InventoryError::EmptyAudit);
        }

        let mut seen = HashSet::with_capacity(self.lines.len());
        for line in &self.lines {
            if line.medicine_id.trim().is_empty() || line.batch_number.trim().is_empty() {
                return Err(InventoryError::RequiredField {
                    field: "audit batch",
                });
            }
            if line.counted_units < 0 {
                return Err(InventoryError::InvalidCountedUnits);
            }
            if !seen.insert((line.medicine_id.trim(), line.batch_number.trim())) {
                return Err(InventoryError::DuplicateAuditLine);
            }
        }

        validate_optional_text("audit notes", self.notes.as_deref())?;
        Ok(())
    }
}

/// Validates optional rack and bin labels on a medicine master.
///
/// # Errors
///
/// Returns [`InventoryError::FieldTooLong`] when either label exceeds its limit.
pub fn validate_medicine_location(
    rack: Option<&str>,
    bin: Option<&str>,
) -> Result<(), InventoryError> {
    for (field, value, max) in [
        ("rack", rack, MAX_RACK_LENGTH),
        ("bin", bin, MAX_BIN_LENGTH),
    ] {
        if let Some(text) = value {
            if text.trim().chars().count() > max {
                return Err(InventoryError::FieldTooLong { field, max });
            }
        }
    }
    Ok(())
}

fn require_text(field: &'static str, value: &str) -> Result<(), InventoryError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(InventoryError::RequiredField { field });
    }
    if trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(InventoryError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

fn validate_optional_text(field: &'static str, value: Option<&str>) -> Result<(), InventoryError> {
    let Some(text) = value else {
        return Ok(());
    };
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().count() > MAX_TEXT_LENGTH {
        return Err(InventoryError::FieldTooLong {
            field,
            max: MAX_TEXT_LENGTH,
        });
    }
    Ok(())
}

fn validate_hsn(hsn_code: &str) -> Result<(), InventoryError> {
    let trimmed = hsn_code.trim();
    if !(4..=8).contains(&trimmed.len()) || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(InventoryError::InvalidHsnCode);
    }
    Ok(())
}

fn validate_barcode(barcode: &str) -> Result<(), InventoryError> {
    let trimmed = barcode.trim();
    if !(6..=20).contains(&trimmed.len())
        || !trimmed.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(InventoryError::InvalidBarcode);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        BusinessDate, DrugSchedule, InventoryError, MedicineDraft, Money, PackConfiguration,
        StockAuditDraft, StockAuditLineDraft, StockLot, StockReceipt, allocate_fefo,
    };

    fn date(text: &str) -> BusinessDate {
        BusinessDate::parse(text).unwrap()
    }

    fn medicine_draft() -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol 500".to_owned(),
            generic_name: Some("Paracetamol".to_owned()),
            manufacturer: Some("Dzy Labs".to_owned()),
            strength: Some("500 mg".to_owned()),
            dosage_form: "Tablet".to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 20,
            barcode: Some("8901234567890".to_owned()),
        }
    }

    fn lot(id: &str, expiry: &str, received_on: &str, units: i64) -> StockLot {
        StockLot {
            lot_id: id.to_owned(),
            expiry: date(expiry),
            received_on: date(received_on),
            units_available: units,
            cost_per_unit: Money::from_paise(125),
        }
    }

    #[test]
    fn money_reads_rupees_with_up_to_two_decimals() {
        assert_eq!(Money::parse_rupees("12").unwrap(), Money::from_paise(1200));
        assert_eq!(
            Money::parse_rupees("12.5").unwrap(),
            Money::from_paise(1250)
        );
        assert_eq!(
            Money::parse_rupees(" 12.50 ").unwrap(),
            Money::from_paise(1250)
        );
        assert_eq!(Money::parse_rupees("0").unwrap(), Money::ZERO);
    }

    #[test]
    fn money_rejects_malformed_rupees() {
        for text in ["", " ", "-1", "1.234", "1.", ".5", "twelve", "1,00"] {
            assert_eq!(
                Money::parse_rupees(text),
                Err(InventoryError::InvalidAmount),
                "expected {text:?} to be rejected"
            );
        }
    }

    #[test]
    fn money_display_uses_two_decimal_places() {
        assert_eq!(Money::from_paise(1250).to_string(), "12.50");
        assert_eq!(Money::from_paise(5).to_string(), "0.05");
        assert_eq!(Money::from_paise(-5).to_string(), "-0.05");
    }

    #[test]
    fn dates_parse_and_order_by_calendar() {
        assert_eq!(date("2026-02-28").to_iso(), "2026-02-28");
        assert_eq!(date("2028-02-29").to_iso(), "2028-02-29");
        assert!(date("2026-01-31") < date("2026-02-01"));
    }

    #[test]
    fn dates_reject_impossible_calendar_values() {
        for text in [
            "2026-02-30",
            "2027-02-29",
            "2026-13-01",
            "2026-00-10",
            "26-01-01",
        ] {
            assert_eq!(
                BusinessDate::parse(text),
                Err(InventoryError::InvalidDate),
                "expected {text:?} to be rejected"
            );
        }
    }

    #[test]
    fn expiry_reads_printed_month_year_and_iso_inputs() {
        for (text, expected) in [
            ("02/27", "2027-02-28"),
            (" 11/26 ", "2026-11-30"),
            ("02/2027", "2027-02-28"),
            ("2027-02", "2027-02-28"),
            ("2027-02-14", "2027-02-14"),
            ("01/00", "2000-01-31"),
            ("12/99", "2099-12-31"),
            ("01/1900", "1900-01-31"),
            ("2999-12", "2999-12-31"),
        ] {
            assert_eq!(
                BusinessDate::parse_expiry(text).unwrap().to_iso(),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn expiry_months_end_on_the_last_real_day_including_leap_years() {
        for (text, expected) in [
            ("01/27", "2027-01-31"),
            ("04/27", "2027-04-30"),
            ("06/27", "2027-06-30"),
            ("09/27", "2027-09-30"),
            ("11/27", "2027-11-30"),
            ("02/28", "2028-02-29"),
            ("02/2000", "2000-02-29"),
            ("1900-02", "1900-02-28"),
            ("2100-02", "2100-02-28"),
        ] {
            assert_eq!(
                BusinessDate::parse_expiry(text).unwrap().to_iso(),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn expiry_rejects_malformed_shapes_and_impossible_calendar_values() {
        for text in [
            "",
            "02",
            "2/27",
            "02/7",
            "02/027",
            "2027-2",
            "02/27/01",
            "02-2027",
            "02/1899",
            "01/3000",
            "1899-12",
            "3000-01",
            "00/27",
            "13/27",
            "2027-00",
            "2027-13",
            "2027-02-29",
            "2027-04-31",
            "2028-02-00",
            "2027-01-32",
            "mm/yy",
            "02/+027",
            "02/ 27",
            "２０２７-02",
        ] {
            assert_eq!(
                BusinessDate::parse_expiry(text),
                Err(InventoryError::InvalidDate),
                "{text}"
            );
        }
    }

    #[test]
    fn expiry_format_uses_zero_padded_month_and_two_digit_year() {
        assert_eq!(date("2027-02-14").format_expiry_mm_yy(), "02/27");
        assert_eq!(date("2000-01-31").format_expiry_mm_yy(), "01/00");
        assert_eq!(date("2099-12-31").format_expiry_mm_yy(), "12/99");
        assert_eq!(date("2027-02-14").to_string(), "2027-02-14");
        for text in ["02/27", "02/2027", "2027-02"] {
            assert_eq!(BusinessDate::parse(text), Err(InventoryError::InvalidDate));
        }
    }

    #[test]
    fn location_labels_are_optional_and_bounded() {
        use super::validate_medicine_location;
        assert!(validate_medicine_location(None, None).is_ok());
        assert!(validate_medicine_location(Some(" R-01 "), Some("B-02")).is_ok());
        assert!(matches!(
            validate_medicine_location(Some(&"x".repeat(41)), None),
            Err(InventoryError::FieldTooLong { field: "rack", .. })
        ));
        assert!(matches!(
            validate_medicine_location(None, Some(&"x".repeat(21))),
            Err(InventoryError::FieldTooLong { field: "bin", .. })
        ));
    }

    #[test]
    fn stock_receipts_keep_pack_expiry_valid_through_month_end() {
        let receipt = StockReceipt {
            batch_number: "PACK-EXP".to_owned(),
            expiry: BusinessDate::parse_expiry("11/26").unwrap(),
            units: 1,
            cost_per_unit: Money::from_paise(100),
            mrp_per_unit: Money::from_paise(200),
        };
        assert_eq!(receipt.validate_for(date("2026-11-01")), Ok(()));
        assert_eq!(receipt.validate_for(date("2026-11-30")), Ok(()));
        assert_eq!(
            receipt.validate_for(date("2026-12-01")),
            Err(InventoryError::ExpiredBatch {
                batch_number: "PACK-EXP".to_owned(),
                expired_on: "2026-11-30".to_owned(),
            })
        );
    }

    #[test]
    fn pack_configuration_converts_strips_and_boxes() {
        let pack = PackConfiguration {
            units_per_strip: 10,
            strips_per_box: 10,
        };

        assert_eq!(pack.units_per_box(), Ok(100));
        assert_eq!(pack.units_for_strips(3), Ok(30));
        assert_eq!(pack.units_for_boxes(2), Ok(200));
    }

    #[test]
    fn pack_configuration_rejects_zero_sizes_and_negative_counts() {
        let invalid = PackConfiguration {
            units_per_strip: 0,
            strips_per_box: 10,
        };

        assert_eq!(
            invalid.units_per_box(),
            Err(InventoryError::InvalidPositiveInteger {
                field: "units per strip"
            })
        );
        assert!(matches!(
            PackConfiguration::single_unit().units_for_boxes(-1),
            Err(InventoryError::InvalidNonNegativeInteger { field: "boxes" })
        ));
    }

    #[test]
    fn a_complete_medicine_draft_is_accepted() {
        assert_eq!(medicine_draft().validate(), Ok(()));
    }

    #[test]
    fn medicine_validation_rejects_bad_master_fields() {
        let mut draft = medicine_draft();
        draft.gst_rate_percent = 7;
        assert_eq!(draft.validate(), Err(InventoryError::InvalidGstRate));

        let mut draft = medicine_draft();
        draft.hsn_code = "12AB".to_owned();
        assert_eq!(draft.validate(), Err(InventoryError::InvalidHsnCode));

        let mut draft = medicine_draft();
        draft.barcode = Some("123".to_owned());
        assert_eq!(draft.validate(), Err(InventoryError::InvalidBarcode));

        let mut draft = medicine_draft();
        draft.name = "   ".to_owned();
        assert_eq!(
            draft.validate(),
            Err(InventoryError::RequiredField {
                field: "medicine name"
            })
        );

        let mut draft = medicine_draft();
        draft.reorder_level_units = -1;
        assert_eq!(
            draft.validate(),
            Err(InventoryError::InvalidNonNegativeInteger {
                field: "reorder level"
            })
        );
    }

    #[test]
    fn stock_receipts_reject_an_expired_batch() {
        let receipt = StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: date("2026-01-31"),
            units: 10,
            cost_per_unit: Money::from_paise(1000),
            mrp_per_unit: Money::from_paise(1500),
        };

        assert_eq!(receipt.validate(), Ok(()));
        assert_eq!(
            receipt.validate_for(date("2026-02-01")),
            Err(InventoryError::ExpiredBatch {
                batch_number: "B-001".to_owned(),
                expired_on: "2026-01-31".to_owned()
            })
        );
    }

    #[test]
    fn stock_receipts_reject_bad_batch_numbers_and_quantities() {
        let mut receipt = StockReceipt {
            batch_number: "B 001".to_owned(),
            expiry: date("2027-01-31"),
            units: 10,
            cost_per_unit: Money::from_paise(1000),
            mrp_per_unit: Money::from_paise(1500),
        };
        assert_eq!(receipt.validate(), Err(InventoryError::InvalidBatchNumber));

        receipt.batch_number = "B-001".to_owned();
        receipt.units = 0;
        assert_eq!(receipt.validate(), Err(InventoryError::NonPositiveQuantity));
    }

    #[test]
    fn fefo_allocates_the_earliest_expiry_first() {
        let lots = [
            lot("late", "2027-06-30", "2026-01-05", 40),
            lot("early", "2026-12-31", "2026-02-01", 10),
            lot("middle", "2027-03-31", "2026-01-15", 20),
        ];

        let allocations = allocate_fefo(&lots, 25, date("2026-11-28")).unwrap();

        assert_eq!(allocations.len(), 2);
        assert_eq!(allocations[0].lot_id, "early");
        assert_eq!(allocations[0].units, 10);
        assert_eq!(allocations[1].lot_id, "middle");
        assert_eq!(allocations[1].units, 15);
    }

    #[test]
    fn fefo_skips_expired_and_empty_batches() {
        let lots = [
            lot("expired", "2026-01-31", "2025-06-01", 100),
            lot("empty", "2027-06-30", "2026-01-05", 0),
            lot("usable", "2027-06-30", "2026-01-05", 5),
        ];

        let allocations = allocate_fefo(&lots, 5, date("2026-11-28")).unwrap();

        assert_eq!(allocations.len(), 1);
        assert_eq!(allocations[0].lot_id, "usable");
    }

    #[test]
    fn fefo_reports_available_non_expired_units() {
        let lots = [
            lot("expired", "2026-01-31", "2025-06-01", 100),
            lot("usable", "2027-06-30", "2026-01-05", 5),
        ];

        assert_eq!(
            allocate_fefo(&lots, 10, date("2026-11-28")),
            Err(InventoryError::InsufficientStock {
                requested: 10,
                available: 5
            })
        );
    }

    #[test]
    fn fefo_rejects_a_zero_request() {
        assert_eq!(
            allocate_fefo(&[], 0, date("2026-11-28")),
            Err(InventoryError::NonPositiveQuantity)
        );
    }

    fn audit_draft() -> StockAuditDraft {
        StockAuditDraft {
            date: date("2026-11-28"),
            notes: Some("Monthly count".to_owned()),
            lines: vec![StockAuditLineDraft {
                medicine_id: "medicine-1".to_owned(),
                batch_number: "B-001".to_owned(),
                counted_units: 35,
            }],
        }
    }

    #[test]
    fn a_complete_stock_audit_is_accepted() {
        assert_eq!(audit_draft().validate(), Ok(()));
    }

    #[test]
    fn stock_audits_need_unique_batches_and_non_negative_counts() {
        let mut draft = audit_draft();
        draft.lines.clear();
        assert_eq!(draft.validate(), Err(InventoryError::EmptyAudit));

        let mut draft = audit_draft();
        draft.lines.push(draft.lines[0].clone());
        assert_eq!(draft.validate(), Err(InventoryError::DuplicateAuditLine));

        let mut draft = audit_draft();
        draft.lines[0].counted_units = -1;
        assert_eq!(draft.validate(), Err(InventoryError::InvalidCountedUnits));
    }
}
