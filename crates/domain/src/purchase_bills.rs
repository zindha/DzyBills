//! Direct supplier bills whose posting receives stock atomically.

use thiserror::Error;

use crate::{BusinessDate, InventoryError, Money, StockReceipt};

/// A direct purchase bill validation failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PurchaseBillError {
    /// A required header or medicine identity is missing.
    #[error("{field} is required")]
    RequiredField { field: &'static str },
    /// A text field exceeds the supported length.
    #[error("{field} must be at most {max} characters")]
    FieldTooLong { field: &'static str, max: usize },
    /// A bill contains no stock receipts.
    #[error("add at least one medicine to the purchase bill")]
    NoLines,
    /// A bill exceeds the finalized sync payload line limit.
    #[error("a purchase bill must contain at most 1000 lines")]
    TooManyLines,
    /// A supplier invoice is dated after the local business date.
    #[error("invoice date must not be in the future")]
    FutureInvoiceDate,
    /// The printed maximum retail price is not positive.
    #[error("MRP must be greater than zero")]
    InvalidMrp,
    /// Integer paise cannot represent a line or bill total.
    #[error("purchase bill total is too large")]
    TotalOverflow,
    /// The purchase GST slab is unsupported.
    #[error("purchase GST rate must be 0, 5, 12, or 18 percent")]
    InvalidGstRate,
    /// Scheme free units are negative or exceed the received quantity.
    #[error("free units must be zero or more and no greater than the received quantity")]
    InvalidFreeUnits,
    /// A receipt violates the same stock rules as a standalone receipt.
    #[error(transparent)]
    Inventory(#[from] InventoryError),
}

/// A supplier invoice to post together with all its stock receipts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseBillDraft {
    /// The supplier in the active branch.
    pub supplier_id: String,
    /// The supplier's invoice number, unique per supplier and branch.
    pub invoice_number: String,
    /// The date printed on the supplier invoice.
    pub invoice_date: BusinessDate,
    /// Optional notes, limited to 200 characters after trimming.
    pub notes: Option<String>,
    /// Stock receipts in supplier invoice order, limited to 1000 lines.
    pub lines: Vec<PurchaseBillLineDraft>,
}

/// One medicine batch received on a supplier invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseBillLineDraft {
    /// An active medicine in the branch's medicine master.
    pub medicine_id: String,
    /// Total quantity received in dispensing units, including scheme free units.
    pub units: i64,
    /// Units supplied free of charge, never included in the payable total.
    pub free_units: i64,
    /// Landed cost of one dispensing unit in integer paise.
    pub unit_cost: Money,
    /// Printed maximum retail price of one dispensing unit.
    pub mrp: Money,
    /// The manufacturer's batch number, following [`StockReceipt`] rules.
    pub batch_number: String,
    /// The last day the batch may be dispensed.
    pub expiry: BusinessDate,
    /// GST slab on the supplier invoice.
    pub gst_rate_percent: u8,
    /// Whether the supplier invoice is inter-state (IGST instead of CGST/SGST).
    pub inter_state: bool,
}

impl From<&PurchaseBillLineDraft> for StockReceipt {
    fn from(line: &PurchaseBillLineDraft) -> Self {
        Self {
            batch_number: line.batch_number.clone(),
            expiry: line.expiry,
            units: line.units,
            cost_per_unit: line.unit_cost,
            mrp_per_unit: line.mrp,
        }
    }
}

impl PurchaseBillLineDraft {
    /// Units actually charged on the supplier invoice.
    ///
    /// # Errors
    ///
    /// Returns [`PurchaseBillError::InvalidFreeUnits`] when free units are
    /// negative or exceed the received quantity.
    pub fn paid_units(&self) -> Result<i64, PurchaseBillError> {
        if self.free_units < 0 || self.free_units > self.units {
            return Err(PurchaseBillError::InvalidFreeUnits);
        }
        Ok(self.units - self.free_units)
    }

    /// Validates the line and calculates its extended landed cost.
    ///
    /// # Errors
    ///
    /// Returns [`PurchaseBillError`] for invalid medicine, quantity, free units,
    /// cost, MRP, or batch fields, or [`PurchaseBillError::TotalOverflow`] on
    /// overflow.
    pub fn line_total(&self) -> Result<Money, PurchaseBillError> {
        validate_text("medicine", &self.medicine_id, true)?;
        if self.mrp.paise() <= 0 {
            return Err(PurchaseBillError::InvalidMrp);
        }
        StockReceipt::from(self).validate()?;
        if !matches!(self.gst_rate_percent, 0 | 5 | 12 | 18) {
            return Err(PurchaseBillError::InvalidGstRate);
        }
        self.paid_units()?
            .checked_mul(self.unit_cost.paise())
            .map(Money::from_paise)
            .ok_or(PurchaseBillError::TotalOverflow)
    }

    /// Returns the taxable value: the pre-GST goods total.
    ///
    /// # Errors
    ///
    /// Returns a line validation error or monetary overflow.
    pub fn tax_split(&self) -> Result<Money, PurchaseBillError> {
        self.line_total()
    }

    /// Returns `(taxable, CGST, SGST, IGST)` for the line.
    ///
    /// # Errors
    ///
    /// Returns a line validation error or monetary overflow.
    pub fn tax_breakdown(&self) -> Result<(Money, Money, Money, Money), PurchaseBillError> {
        let taxable = self.tax_split()?;
        if self.gst_rate_percent == 0 {
            return Ok((taxable, Money::ZERO, Money::ZERO, Money::ZERO));
        }
        let numerator = i128::from(taxable.paise()) * i128::from(self.gst_rate_percent) + 50;
        let tax = i64::try_from(numerator / 100)
            .map(Money::from_paise)
            .map_err(|_| PurchaseBillError::TotalOverflow)?;
        if self.inter_state {
            Ok((taxable, Money::ZERO, Money::ZERO, tax))
        } else {
            let cgst = Money::from_paise(tax.paise() / 2);
            let sgst = Money::from_paise(tax.paise() - cgst.paise());
            Ok((taxable, cgst, sgst, Money::ZERO))
        }
    }

    /// Returns the tax component of the pre-GST line total.
    ///
    /// # Errors
    ///
    /// Returns a line validation error or monetary overflow.
    pub fn tax(&self) -> Result<Money, PurchaseBillError> {
        let (_, cgst, sgst, igst) = self.tax_breakdown()?;
        Ok(Money::from_paise(
            cgst.paise() + sgst.paise() + igst.paise(),
        ))
    }
}

impl PurchaseBillDraft {
    /// Validates all fields independently of the current date.
    ///
    /// # Errors
    ///
    /// Returns [`PurchaseBillError`] for missing or oversized fields, invalid
    /// receipts, too few/many lines, or monetary overflow.
    pub fn validate(&self) -> Result<(), PurchaseBillError> {
        self.total().map(|_| ())
    }

    /// Validates against the local business date, including expiry today.
    ///
    /// # Errors
    ///
    /// Returns any [`Self::validate`] error, [`PurchaseBillError::FutureInvoiceDate`]
    /// for future invoices, or an inventory error for stock expired before `today`.
    pub fn validate_for(&self, today: BusinessDate) -> Result<(), PurchaseBillError> {
        self.validate()?;
        if self.invoice_date > today {
            return Err(PurchaseBillError::FutureInvoiceDate);
        }
        for line in &self.lines {
            StockReceipt::from(line).validate_for(today)?;
        }
        Ok(())
    }

    /// Validates and totals all lines with checked integer arithmetic.
    ///
    /// # Errors
    ///
    /// Returns [`PurchaseBillError`] for any invalid field or monetary overflow.
    pub fn total(&self) -> Result<Money, PurchaseBillError> {
        validate_text("supplier", &self.supplier_id, true)?;
        validate_text("invoice number", &self.invoice_number, true)?;
        if let Some(notes) = &self.notes {
            validate_text("notes", notes, false)?;
        }
        if self.lines.is_empty() {
            return Err(PurchaseBillError::NoLines);
        }
        if self.lines.len() > 1000 {
            return Err(PurchaseBillError::TooManyLines);
        }
        self.lines
            .iter()
            .try_fold(0_i64, |total, line| {
                total
                    .checked_add(line.line_total()?.paise())
                    .ok_or(PurchaseBillError::TotalOverflow)
            })
            .map(Money::from_paise)
    }

    /// Sum of input tax on all lines.
    ///
    /// # Errors
    ///
    /// Returns any line validation error.
    pub fn tax_total(&self) -> Result<Money, PurchaseBillError> {
        self.lines
            .iter()
            .try_fold(0_i64, |total, line| {
                total
                    .checked_add(line.tax()?.paise())
                    .ok_or(PurchaseBillError::TotalOverflow)
            })
            .map(Money::from_paise)
    }

    /// Taxable goods total plus input tax.
    ///
    /// # Errors
    ///
    /// Returns any line validation error.
    pub fn grand_total(&self) -> Result<Money, PurchaseBillError> {
        let total = self.total()?.paise();
        total
            .checked_add(self.tax_total()?.paise())
            .map(Money::from_paise)
            .ok_or(PurchaseBillError::TotalOverflow)
    }
}

fn validate_text(
    field: &'static str,
    value: &str,
    required: bool,
) -> Result<(), PurchaseBillError> {
    let value = value.trim();
    if required && value.is_empty() {
        return Err(PurchaseBillError::RequiredField { field });
    }
    if value.chars().count() > 200 {
        return Err(PurchaseBillError::FieldTooLong { field, max: 200 });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> BusinessDate {
        BusinessDate::parse(text).unwrap()
    }

    fn bill() -> PurchaseBillDraft {
        PurchaseBillDraft {
            supplier_id: "supplier-1".to_owned(),
            invoice_number: "INV/26/001".to_owned(),
            invoice_date: date("2026-11-28"),
            notes: None,
            lines: vec![PurchaseBillLineDraft {
                medicine_id: "medicine-1".to_owned(),
                units: 3,
                free_units: 0,
                unit_cost: Money::from_paise(125),
                mrp: Money::from_paise(200),
                batch_number: "LOT-1".to_owned(),
                expiry: date("2026-11-29"),
                gst_rate_percent: 0,
                inter_state: false,
            }],
        }
    }

    #[test]
    fn purchase_bill_totals_use_checked_integer_paise() {
        let mut draft = bill();
        draft.lines.push(PurchaseBillLineDraft {
            units: 2,
            free_units: 0,
            unit_cost: Money::from_paise(210),
            batch_number: "LOT-2".to_owned(),
            ..draft.lines[0].clone()
        });
        assert_eq!(draft.validate_for(date("2026-11-29")), Ok(()));
        assert_eq!(draft.lines[0].line_total().unwrap().paise(), 375);
        assert_eq!(draft.total().unwrap().paise(), 795);
        draft.lines[0].unit_cost = Money::ZERO;
        assert_eq!(draft.total().unwrap().paise(), 420);
    }

    #[test]
    fn purchase_gst_is_split_out_of_the_inclusive_line_total() {
        let mut line = PurchaseBillLineDraft {
            medicine_id: "medicine-1".to_owned(),
            units: 1,
            free_units: 0,
            unit_cost: Money::from_paise(10_000),
            mrp: Money::from_paise(20_000),
            batch_number: "LOT-1".to_owned(),
            expiry: date("2026-11-29"),
            gst_rate_percent: 12,
            inter_state: false,
        };
        let (taxable, cgst, sgst, igst) = line.tax_breakdown().unwrap();
        assert_eq!(taxable, Money::from_paise(10_000));
        assert_eq!(cgst, Money::from_paise(600));
        assert_eq!(sgst, Money::from_paise(600));
        assert_eq!(igst, Money::ZERO);
        line.inter_state = true;
        let (_, cgst, sgst, igst) = line.tax_breakdown().unwrap();
        assert_eq!(cgst, Money::ZERO);
        assert_eq!(sgst, Money::ZERO);
        assert_eq!(igst, Money::from_paise(1_200));
    }

    #[test]
    fn purchase_scheme_free_units_receive_stock_but_are_not_payable() {
        let mut draft = bill();
        draft.lines[0].units = 13;
        draft.lines[0].free_units = 3;
        draft.lines[0].unit_cost = Money::from_paise(100);
        assert_eq!(draft.lines[0].paid_units(), Ok(10));
        assert_eq!(
            draft.lines[0].line_total().unwrap(),
            Money::from_paise(1_000)
        );
        // All 13 units are received in the batch; only 10 are charged.
        assert_eq!(
            StockReceipt::from(&draft.lines[0]).units,
            13,
            "free units must still be received"
        );
        assert_eq!(draft.total().unwrap(), Money::from_paise(1_000));

        for free in [-1, 14] {
            draft.lines[0].free_units = free;
            assert_eq!(
                draft.lines[0].line_total(),
                Err(PurchaseBillError::InvalidFreeUnits)
            );
        }
        draft.lines[0].free_units = 13;
        assert_eq!(draft.lines[0].line_total().unwrap(), Money::ZERO);
        assert_eq!(draft.total().unwrap(), Money::ZERO);
    }

    #[test]
    fn purchase_bills_require_supplier_invoice_and_lines() {
        let mut draft = bill();
        draft.supplier_id = " ".to_owned();
        assert_eq!(
            draft.validate(),
            Err(PurchaseBillError::RequiredField { field: "supplier" })
        );
        draft = bill();
        draft.invoice_number = " ".to_owned();
        assert_eq!(
            draft.validate(),
            Err(PurchaseBillError::RequiredField {
                field: "invoice number"
            })
        );
        draft = bill();
        draft.invoice_number = "x".repeat(201);
        assert!(matches!(
            draft.validate(),
            Err(PurchaseBillError::FieldTooLong {
                field: "invoice number",
                ..
            })
        ));
        draft = bill();
        draft.supplier_id = "x".repeat(201);
        assert!(matches!(
            draft.validate(),
            Err(PurchaseBillError::FieldTooLong {
                field: "supplier",
                ..
            })
        ));
        draft = bill();
        draft.lines.clear();
        assert_eq!(draft.validate(), Err(PurchaseBillError::NoLines));
    }

    #[test]
    fn purchase_bills_reject_future_invoices_and_expired_stock() {
        let mut draft = bill();
        assert_eq!(
            draft.validate_for(date("2026-11-27")),
            Err(PurchaseBillError::FutureInvoiceDate)
        );
        draft.lines[0].expiry = date("2026-11-28");
        assert!(matches!(
            draft.validate_for(date("2026-11-29")),
            Err(PurchaseBillError::Inventory(
                InventoryError::ExpiredBatch { .. }
            ))
        ));
        draft.lines[0].expiry = date("2026-11-29");
        assert_eq!(draft.validate_for(date("2026-11-29")), Ok(()));
        assert!(BusinessDate::parse("2026-02-29").is_err());
    }

    #[test]
    fn purchase_bill_lines_require_valid_receipts_and_positive_mrp() {
        let original = bill().lines.remove(0);
        let mut line = original.clone();
        line.units = 0;
        assert!(matches!(
            line.line_total(),
            Err(PurchaseBillError::Inventory(
                InventoryError::NonPositiveQuantity
            ))
        ));
        line = original.clone();
        line.unit_cost = Money::from_paise(-1);
        assert!(matches!(
            line.line_total(),
            Err(PurchaseBillError::Inventory(InventoryError::InvalidAmount))
        ));
        line = original.clone();
        line.mrp = Money::ZERO;
        assert_eq!(line.line_total(), Err(PurchaseBillError::InvalidMrp));
        line = original.clone();
        line.batch_number.clear();
        assert!(matches!(
            line.line_total(),
            Err(PurchaseBillError::Inventory(
                InventoryError::RequiredField {
                    field: "batch number"
                }
            ))
        ));
        line = original.clone();
        line.batch_number = "invalid batch".to_owned();
        assert!(matches!(
            line.line_total(),
            Err(PurchaseBillError::Inventory(
                InventoryError::InvalidBatchNumber
            ))
        ));
        line = original;
        line.medicine_id.clear();
        assert_eq!(
            line.line_total(),
            Err(PurchaseBillError::RequiredField { field: "medicine" })
        );
    }

    #[test]
    fn purchase_bills_reject_line_and_bill_total_overflow() {
        let mut draft = bill();
        draft.lines[0].units = 2;
        draft.lines[0].unit_cost = Money::from_paise(i64::MAX);
        assert_eq!(draft.total(), Err(PurchaseBillError::TotalOverflow));
        draft.lines[0].units = 1;
        draft.lines.push(draft.lines[0].clone());
        assert_eq!(draft.total(), Err(PurchaseBillError::TotalOverflow));
        draft.lines.truncate(1);
        draft.lines[0].gst_rate_percent = 12;
        assert_eq!(draft.grand_total(), Err(PurchaseBillError::TotalOverflow));
    }
}
