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
    /// Quantity in dispensing units, not packs.
    pub units: i64,
    /// Landed cost of one dispensing unit in integer paise.
    pub unit_cost: Money,
    /// Printed maximum retail price of one dispensing unit.
    pub mrp: Money,
    /// The manufacturer's batch number, following [`StockReceipt`] rules.
    pub batch_number: String,
    /// The last day the batch may be dispensed.
    pub expiry: BusinessDate,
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
    /// Validates the line and calculates its extended landed cost.
    ///
    /// # Errors
    ///
    /// Returns [`PurchaseBillError`] for invalid medicine, quantity, cost, MRP,
    /// or batch fields, or [`PurchaseBillError::TotalOverflow`] on overflow.
    pub fn line_total(&self) -> Result<Money, PurchaseBillError> {
        validate_text("medicine", &self.medicine_id, true)?;
        if self.mrp.paise() <= 0 {
            return Err(PurchaseBillError::InvalidMrp);
        }
        StockReceipt::from(self).validate()?;
        self.units
            .checked_mul(self.unit_cost.paise())
            .map(Money::from_paise)
            .ok_or(PurchaseBillError::TotalOverflow)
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
                unit_cost: Money::from_paise(125),
                mrp: Money::from_paise(200),
                batch_number: "LOT-1".to_owned(),
                expiry: date("2026-11-29"),
            }],
        }
    }

    #[test]
    fn purchase_bill_totals_use_checked_integer_paise() {
        let mut draft = bill();
        draft.lines.push(PurchaseBillLineDraft {
            units: 2,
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
    }
}
