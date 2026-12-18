//! Importing supplier purchase bills from distributor spreadsheet/CSV files.
//!
//! Files vary by distributor, so columns are matched by header synonyms.
//! A row that cannot be read exactly becomes a per-row error; valid rows
//! still import. Nothing here guesses a medicine, price or conversion: the
//! desktop matches lines to branch masters and the operator confirms them.

use thiserror::Error;

use crate::{BusinessDate, Money, StockReceipt, csv_import::parse_records};

/// How an imported quantity is expressed on the supplier bill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QtyBasis {
    /// Dispensing units.
    Unit,
    /// Strips (converted with the medicine master's units per strip).
    Strips,
    /// Boxes (converted with units per strip × strips per box).
    Boxes,
}

impl QtyBasis {
    /// Converts a raw imported quantity to dispensing units.
    #[must_use]
    pub fn to_dispensing_units(
        self,
        raw: i64,
        units_per_strip: i64,
        strips_per_box: i64,
    ) -> Option<i64> {
        match self {
            Self::Unit => Some(raw),
            Self::Strips => raw.checked_mul(units_per_strip),
            Self::Boxes => raw
                .checked_mul(units_per_strip)
                .and_then(|value| value.checked_mul(strips_per_box)),
        }
    }
}

/// One validated purchase-bill row read from a distributor file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPurchaseLine {
    /// Product name as printed in the file.
    pub name: String,
    /// Manufacturer as printed, when the file carries one.
    pub manufacturer: Option<String>,
    /// Barcode as printed, when the file carries one.
    pub barcode: Option<String>,
    /// Quantity exactly as printed, in [`ImportedPurchaseLine::basis`] units.
    pub quantity: i64,
    /// Whether the quantity counts units, strips or boxes.
    pub basis: QtyBasis,
    /// Free/scheme quantity in the same basis as `quantity`.
    pub free_units: i64,
    /// Pre-GST unit cost in paise.
    pub unit_cost: Money,
    /// Printed MRP per dispensing unit in paise.
    pub mrp: Money,
    /// Manufacturer batch number.
    pub batch_number: String,
    /// Batch expiry (month-only values already resolved to month-end).
    pub expiry: BusinessDate,
    /// GST slab from the file, when printed.
    pub gst_rate_percent: Option<u8>,
    /// Inter-state flag from the file, when printed.
    pub inter_state: Option<bool>,
}

/// A row that could not be imported, with its one-based file row number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseImportRowError {
    /// One-based row number in the file (the header is row 1).
    pub row: usize,
    /// Why the row was rejected.
    pub message: String,
}

/// The outcome of parsing a purchase-bill file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PurchaseImport {
    /// Rows that passed validation, in file order.
    pub lines: Vec<ImportedPurchaseLine>,
    /// Rows that were rejected, in file order.
    pub errors: Vec<PurchaseImportRowError>,
}

/// A whole-file purchase import failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PurchaseImportError {
    /// The file contained no records.
    #[error("the purchase file is empty")]
    Empty,
    /// Required columns were not found in the header row.
    #[error("the purchase file header is missing required columns: {}", columns.join(", "))]
    MissingColumns {
        /// Canonical names of the missing columns.
        columns: Vec<&'static str>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    Name,
    Manufacturer,
    Barcode,
    Quantity,
    FreeUnits,
    UnitCost,
    Mrp,
    Batch,
    Expiry,
    GstRate,
    Basis,
    InterState,
}

const REQUIRED: [(Col, &str); 6] = [
    (Col::Name, "name"),
    (Col::Quantity, "quantity"),
    (Col::UnitCost, "unit cost"),
    (Col::Mrp, "mrp"),
    (Col::Batch, "batch"),
    (Col::Expiry, "expiry"),
];

fn col_for(header: &str) -> Option<Col> {
    let normalized: String = header
        .trim()
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    Some(match normalized.as_str() {
        "name" | "product" | "medicine" | "item" | "productname" | "itemname" => Col::Name,
        "manufacturer" | "company" | "mfr" | "manufacturername" => Col::Manufacturer,
        "barcode" | "ean" => Col::Barcode,
        "qty" | "quantity" | "units" | "qtyunits" | "quantityunits" => Col::Quantity,
        "freeqty" | "free" | "bonus" | "freeunits" | "freequantity" => Col::FreeUnits,
        "rate" | "unitcost" | "cost" | "ptr" | "purchaserate" | "costperunit" => Col::UnitCost,
        "mrp" => Col::Mrp,
        "batch" | "batchno" | "batchnumber" | "batchnum" => Col::Batch,
        "expiry" | "exp" | "expirydate" | "expdate" => Col::Expiry,
        "gstrate" | "gst" | "gstpercent" | "gstpercentage" => Col::GstRate,
        "qtybasis" | "basis" | "unitstype" | "qtytype" => Col::Basis,
        "interstate" | "taxtype" | "taxbasis" => Col::InterState,
        _ => return None,
    })
}

/// Parses purchase-bill records whose first row is the header.
///
/// Columns are matched by common distributor header names. Required
/// columns are name, quantity, unit cost, MRP, batch and expiry. Rows that
/// fail validation are returned as per-row errors; they never abort the
/// import of the remaining rows.
///
/// # Errors
///
/// Returns [`PurchaseImportError::Empty`] for no records and
/// [`PurchaseImportError::MissingColumns`] when required headers are absent.
pub fn parse_purchase_records(
    records: &[Vec<String>],
) -> Result<PurchaseImport, PurchaseImportError> {
    let Some(header) = records.first() else {
        return Err(PurchaseImportError::Empty);
    };
    let mut columns: Vec<Option<Col>> = header.iter().map(|cell| col_for(cell)).collect();
    // De-duplicate keeping the first index for each column.
    let mut seen: Vec<Col> = Vec::new();
    for slot in &mut columns {
        if let Some(col) = *slot {
            if seen.contains(&col) {
                *slot = None;
            } else {
                seen.push(col);
            }
        }
    }
    let missing: Vec<&'static str> = REQUIRED
        .iter()
        .filter(|(col, _)| !columns.contains(&Some(*col)))
        .map(|(_, name)| *name)
        .collect();
    if !missing.is_empty() {
        return Err(PurchaseImportError::MissingColumns { columns: missing });
    }

    let mut import = PurchaseImport::default();
    for (offset, row) in records.iter().enumerate().skip(1) {
        let row_number = offset + 1;
        if row.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        if row.len() != header.len() {
            import.errors.push(PurchaseImportRowError {
                row: row_number,
                message: format!("expected {} columns but found {}", header.len(), row.len()),
            });
            continue;
        }
        match parse_row(row, &columns) {
            Ok(line) => import.lines.push(line),
            Err(message) => import.errors.push(PurchaseImportRowError {
                row: row_number,
                message,
            }),
        }
    }
    Ok(import)
}

fn field_at<'a>(columns: &[Option<Col>], row: &'a [String], col: Col) -> &'a str {
    columns
        .iter()
        .position(|slot| *slot == Some(col))
        .map_or("", |index| row[index].trim())
}

fn parse_row(row: &[String], columns: &[Option<Col>]) -> Result<ImportedPurchaseLine, String> {
    let field = |col: Col| field_at(columns, row, col);
    let name = field(Col::Name);
    if name.is_empty() {
        return Err("name is required".to_owned());
    }
    let quantity = parse_whole(field(Col::Quantity), "quantity")?;
    if quantity <= 0 {
        return Err("quantity must be greater than zero".to_owned());
    }
    let free_text = field(Col::FreeUnits);
    let free_units = if free_text.is_empty() {
        0
    } else {
        parse_whole(free_text, "free quantity")?
    };
    if free_units < 0 {
        return Err("free quantity must be zero or more".to_owned());
    }
    if free_units > quantity {
        return Err("free quantity exceeds quantity".to_owned());
    }
    let unit_cost = parse_money(field(Col::UnitCost), "unit cost")?;
    let mrp = parse_money(field(Col::Mrp), "mrp")?;
    if mrp.paise() == 0 {
        return Err("mrp must be greater than zero".to_owned());
    }
    let expiry = parse_import_expiry(field(Col::Expiry))?;
    let batch_number = field(Col::Batch).to_owned();
    StockReceipt {
        batch_number: batch_number.clone(),
        expiry,
        units: quantity,
        cost_per_unit: unit_cost,
        mrp_per_unit: mrp,
    }
    .validate()
    .map_err(|error| error.to_string())?;

    let gst_text = field(Col::GstRate);
    let gst_rate_percent = if gst_text.is_empty() {
        None
    } else {
        let value: u8 = gst_text
            .trim_end_matches('%')
            .trim()
            .parse()
            .map_err(|_| "gst rate must be 0, 5, 12, or 18".to_owned())?;
        if !matches!(value, 0 | 5 | 12 | 18) {
            return Err("gst rate must be 0, 5, 12, or 18".to_owned());
        }
        Some(value)
    };
    let basis = match field(Col::Basis).to_lowercase().as_str() {
        "" | "unit" | "units" => QtyBasis::Unit,
        "strip" | "strips" => QtyBasis::Strips,
        "box" | "boxes" | "carton" | "cartons" => QtyBasis::Boxes,
        _ => return Err("qty basis must be unit, strips, or boxes".to_owned()),
    };
    let inter_state = match field(Col::InterState).to_lowercase().as_str() {
        "" => None,
        "inter" | "interstate" | "igst" => Some(true),
        "intra" | "cgst+sgst" | "cgst/sgst" => Some(false),
        _ => return Err("tax type must be intra or inter".to_owned()),
    };
    let optional = |col: Col| {
        let value = field(col);
        (!value.is_empty()).then(|| value.to_owned())
    };

    Ok(ImportedPurchaseLine {
        name: name.to_owned(),
        manufacturer: optional(Col::Manufacturer),
        barcode: optional(Col::Barcode),
        quantity,
        basis,
        free_units,
        unit_cost,
        mrp,
        batch_number,
        expiry,
        gst_rate_percent,
        inter_state,
    })
}

fn parse_whole(text: &str, label: &str) -> Result<i64, String> {
    text.trim()
        .replace(',', "")
        .parse::<i64>()
        .map_err(|_| format!("{label} must be a whole number"))
}

fn parse_money(text: &str, label: &str) -> Result<Money, String> {
    let cleaned = text
        .trim()
        .trim_start_matches('₹')
        .trim()
        .trim_start_matches("Rs.")
        .trim_start_matches("Rs")
        .trim()
        .replace(',', "");
    Money::parse_rupees(&cleaned).map_err(|_| format!("{label} must be a rupee amount"))
}

fn parse_import_expiry(text: &str) -> Result<BusinessDate, String> {
    let text = text.trim();
    if let Ok(date) = BusinessDate::parse(text) {
        return Ok(date);
    }
    // Indian distributor files commonly print DD/MM/YYYY or DD-MM-YYYY.
    let parts: Vec<&str> = text.split(['/', '-', '.']).collect();
    if parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        && parts[0].len() <= 2
    {
        let day: u8 = parts[0].parse().map_err(|_| invalid_expiry())?;
        let month: u8 = parts[1].parse().map_err(|_| invalid_expiry())?;
        let mut year: i32 = parts[2].parse().map_err(|_| invalid_expiry())?;
        if parts[2].len() == 2 {
            year += 2000;
        }
        return BusinessDate::new(year, month, day).map_err(|_| invalid_expiry());
    }
    BusinessDate::parse_expiry(text).map_err(|_| invalid_expiry())
}

fn invalid_expiry() -> String {
    "expiry must be YYYY-MM-DD, DD/MM/YYYY, MM/YYYY, or MM/YY".to_owned()
}

/// Parses purchase-bill text (comma- or tab-separated, BOM tolerated).
///
/// # Errors
///
/// Returns the same errors as [`parse_purchase_records`].
pub fn parse_purchase_text(text: &str) -> Result<PurchaseImport, PurchaseImportError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let delimiter = if text.lines().next().is_some_and(|line| line.contains('\t')) {
        '\t'
    } else {
        ','
    };
    parse_purchase_records(&parse_records(text, delimiter))
}

#[cfg(test)]
mod tests {
    use super::{
        BusinessDate, ImportedPurchaseLine, Money, PurchaseImportError, QtyBasis,
        parse_purchase_records, parse_purchase_text,
    };

    fn records(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
            .collect()
    }

    #[test]
    fn synonym_headers_money_and_expiry_parse() {
        let import = parse_purchase_records(&records(&[
            &[
                "Product",
                "Manufacturer",
                "Quantity",
                "Free Qty",
                "Unit Cost",
                "MRP",
                "Batch No",
                "Expiry",
                "GST %",
                "Qty Basis",
                "Barcode",
            ],
            &[
                "Dolo 650",
                "Micro Labs",
                "100",
                "10",
                "₹15.50",
                "25.00",
                "AB1234",
                "02/27",
                "12",
                "strips",
                "8901234567890",
            ],
            &[
                "Paracetamol 500",
                "Dzy Labs",
                "10",
                "",
                "₹1,250.50",
                "2,000",
                "XY-9",
                "31/01/2028",
                "",
                "unit",
                "",
            ],
        ]))
        .unwrap();

        assert!(import.errors.is_empty(), "{:?}", import.errors);
        assert_eq!(import.lines.len(), 2);
        let first = &import.lines[0];
        assert_eq!(first.name, "Dolo 650");
        assert_eq!(first.manufacturer.as_deref(), Some("Micro Labs"));
        assert_eq!(first.barcode.as_deref(), Some("8901234567890"));
        assert_eq!(first.quantity, 100);
        assert_eq!(first.basis, QtyBasis::Strips);
        assert_eq!(first.free_units, 10);
        assert_eq!(first.unit_cost, Money::from_paise(1550));
        assert_eq!(first.mrp, Money::from_paise(2500));
        assert_eq!(first.batch_number, "AB1234");
        assert_eq!(first.expiry, BusinessDate::parse("2027-02-28").unwrap());
        assert_eq!(first.gst_rate_percent, Some(12));
        assert_eq!(first.inter_state, None);

        let second = &import.lines[1];
        assert_eq!(second.unit_cost, Money::from_paise(125_050));
        assert_eq!(second.mrp, Money::from_paise(200_000));
        assert_eq!(second.expiry, BusinessDate::parse("2028-01-31").unwrap());
        assert_eq!(second.basis, QtyBasis::Unit);
        assert_eq!(second.free_units, 0);
        assert_eq!(second.gst_rate_percent, None);
    }

    #[test]
    fn row_errors_do_not_block_valid_rows() {
        let header = &[
            "name", "qty", "rate", "mrp", "batch", "expiry", "gst_rate", "free_qty",
        ];
        let import = parse_purchase_records(&records(&[
            header,
            &["Valid 500", "10", "5.00", "9.00", "B1", "12/28", "12", "0"],
            &["Bad Gst", "10", "5.00", "9.00", "B2", "12/28", "7", "0"],
            &[
                "Free Exceeds",
                "5",
                "5.00",
                "9.00",
                "B3",
                "12/28",
                "12",
                "9",
            ],
            &["No Batch", "5", "5.00", "9.00", "", "12/28", "12", "0"],
            &["Bad Expiry", "5", "5.00", "9.00", "B5", "99/99", "12", "0"],
            &["Zero Qty", "0", "5.00", "9.00", "B6", "12/28", "12", "0"],
        ]))
        .unwrap();

        assert_eq!(import.lines.len(), 1);
        assert_eq!(import.lines[0].name, "Valid 500");
        let rows: Vec<usize> = import.errors.iter().map(|error| error.row).collect();
        assert_eq!(rows, [3, 4, 5, 6, 7]);
        assert!(import.errors.iter().all(|error| !error.message.is_empty()));
    }

    #[test]
    fn missing_columns_and_empty_files_are_rejected() {
        let error = parse_purchase_records(&records(&[&["name", "qty", "rate"]])).unwrap_err();
        assert_eq!(
            error,
            PurchaseImportError::MissingColumns {
                columns: vec!["mrp", "batch", "expiry"],
            }
        );
        assert_eq!(
            parse_purchase_records(&[]).unwrap_err(),
            PurchaseImportError::Empty
        );
        let header_only = parse_purchase_records(&records(&[&[
            "name", "qty", "rate", "mrp", "batch", "expiry",
        ]]))
        .unwrap();
        assert!(header_only.lines.is_empty() && header_only.errors.is_empty());
    }

    #[test]
    fn qty_basis_conversion_and_overflow() {
        assert_eq!(QtyBasis::Unit.to_dispensing_units(7, 10, 5), Some(7));
        assert_eq!(QtyBasis::Strips.to_dispensing_units(7, 10, 5), Some(70));
        assert_eq!(QtyBasis::Boxes.to_dispensing_units(2, 10, 5), Some(100));
        assert_eq!(QtyBasis::Strips.to_dispensing_units(i64::MAX, 10, 5), None);
        assert_eq!(
            QtyBasis::Boxes.to_dispensing_units(i64::MAX / 2, 10, 5),
            None
        );
    }

    #[test]
    fn tab_separated_text_parses() {
        let import = parse_purchase_text(
            "name\tqty\trate\tmrp\tbatch\texpiry\nDolo 650\t10\t15.50\t25.00\tAB1\t02/27\n",
        )
        .unwrap();
        assert_eq!(import.lines.len(), 1);
        let line: &ImportedPurchaseLine = &import.lines[0];
        assert_eq!(line.name, "Dolo 650");
        assert_eq!(line.unit_cost, Money::from_paise(1550));
    }
}
