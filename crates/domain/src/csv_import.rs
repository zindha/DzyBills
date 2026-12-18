//! Importing medicine masters from CSV text.

use thiserror::Error;

use crate::{DrugSchedule, MedicineDraft, PackConfiguration};

/// The header expected at the top of a medicine import file.
pub const MEDICINE_CSV_HEADER: &str = "name,generic_name,manufacturer,strength,dosage_form,schedule,hsn_code,gst_rate,units_per_strip,strips_per_box,reorder_level_units,barcode";

/// The number of columns in a medicine import row.
const COLUMNS: usize = 12;

/// A CSV import failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CsvError {
    /// The file contained no records.
    #[error("the CSV file is empty")]
    Empty,
    /// The header did not match the expected columns.
    #[error("the CSV header must be: {header}")]
    InvalidHeader {
        /// The required header line.
        header: &'static str,
    },
    /// A row did not contain the expected number of columns.
    #[error("row {row}: expected {expected} columns but found {found}")]
    WrongColumnCount {
        /// The one-based row number in the file.
        row: usize,
        /// The required column count.
        expected: usize,
        /// The column count found.
        found: usize,
    },
    /// A row value was invalid.
    #[error("row {row}: {message}")]
    InvalidRow {
        /// The one-based row number in the file.
        row: usize,
        /// The reason the row was rejected.
        message: String,
    },
}

/// Parses a medicine import file into validated drafts.
///
/// The header must match [`MEDICINE_CSV_HEADER`]. Optional text columns may be
/// empty. Quoted fields with commas are supported.
///
/// # Errors
///
/// Returns [`CsvError`] for an empty file, a wrong header, a column-count
/// mismatch, or an invalid value in a row.
pub fn parse_medicine_csv(text: &str) -> Result<Vec<MedicineDraft>, CsvError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let records = parse_records(text, ',');
    if records.is_empty() {
        return Err(CsvError::Empty);
    }

    let expected = MEDICINE_CSV_HEADER.split(',').collect::<Vec<_>>();
    let header = &records[0];
    if header.len() != expected.len()
        || header
            .iter()
            .zip(&expected)
            .any(|(found, expected)| !found.trim().eq_ignore_ascii_case(expected))
    {
        return Err(CsvError::InvalidHeader {
            header: MEDICINE_CSV_HEADER,
        });
    }

    let mut drafts = Vec::with_capacity(records.len().saturating_sub(1));
    for (offset, record) in records.iter().enumerate().skip(1) {
        let row = offset + 1;
        if record.iter().all(|field| field.trim().is_empty()) {
            continue;
        }
        if record.len() != COLUMNS {
            return Err(CsvError::WrongColumnCount {
                row,
                expected: COLUMNS,
                found: record.len(),
            });
        }

        let field = |index: usize| record[index].trim();
        let optional = |index: usize| {
            let value = field(index);
            (!value.is_empty()).then(|| value.to_owned())
        };
        let schedule = match field(5) {
            "" => DrugSchedule::General,
            code => DrugSchedule::from_code(code).ok_or_else(|| CsvError::InvalidRow {
                row,
                message: "schedule must be general, h, h1, or x".to_owned(),
            })?,
        };
        let gst_rate_percent = field(7).parse::<u8>().map_err(|_| CsvError::InvalidRow {
            row,
            message: "gst_rate must be 0, 5, 12, or 18".to_owned(),
        })?;

        let draft = MedicineDraft {
            name: field(0).to_owned(),
            generic_name: optional(1),
            manufacturer: optional(2),
            strength: optional(3),
            dosage_form: field(4).to_owned(),
            schedule,
            hsn_code: field(6).to_owned(),
            gst_rate_percent,
            pack: PackConfiguration {
                units_per_strip: parse_count(field(8), "units_per_strip", row)?,
                strips_per_box: parse_count(field(9), "strips_per_box", row)?,
            },
            reorder_level_units: parse_count(field(10), "reorder_level_units", row)?,
            barcode: optional(11),
        };
        draft.validate().map_err(|error| CsvError::InvalidRow {
            row,
            message: error.to_string(),
        })?;
        drafts.push(draft);
    }

    Ok(drafts)
}

fn parse_count(text: &str, field: &str, row: usize) -> Result<i64, CsvError> {
    text.parse::<i64>().map_err(|_| CsvError::InvalidRow {
        row,
        message: format!("{field} must be a whole number"),
    })
}

pub(crate) fn parse_records(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(character) = chars.next() {
        match character {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            }
            '"' if field.is_empty() => in_quotes = true,
            character if character == delimiter && !in_quotes => {
                record.push(std::mem::take(&mut field));
            }
            '\r' if !in_quotes => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            '\n' if !in_quotes => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            _ => field.push(character),
        }
    }

    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }

    records
        .into_iter()
        .filter(|record| !(record.len() == 1 && record[0].trim().is_empty()))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::DrugSchedule;

    use super::{CsvError, MEDICINE_CSV_HEADER, parse_medicine_csv};

    #[test]
    fn a_valid_file_parses_into_drafts() {
        let csv = format!(
            "{MEDICINE_CSV_HEADER}\n\
             Paracetamol 500,,Dzy Labs,500 mg,Tablet,general,30049099,12,10,10,20,8901234567890\n\
             \"Cough Syrup, Adult\",,Dzy Labs,100 ml,Syrup,h1,30049099,12,1,1,5,\n"
        );

        let drafts = parse_medicine_csv(&csv).unwrap();

        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].name, "Paracetamol 500");
        assert_eq!(drafts[0].schedule, DrugSchedule::General);
        assert_eq!(drafts[0].gst_rate_percent, 12);
        assert_eq!(drafts[0].barcode.as_deref(), Some("8901234567890"));
        assert_eq!(drafts[1].name, "Cough Syrup, Adult");
        assert_eq!(drafts[1].schedule, DrugSchedule::H1);
        assert!(drafts[1].barcode.is_none());
    }

    #[test]
    fn a_header_only_file_is_empty_but_valid() {
        assert_eq!(parse_medicine_csv(MEDICINE_CSV_HEADER).unwrap().len(), 0);
    }

    #[test]
    fn the_wrong_header_is_rejected() {
        assert_eq!(
            parse_medicine_csv("name,generic\n"),
            Err(CsvError::InvalidHeader {
                header: MEDICINE_CSV_HEADER
            })
        );
    }

    #[test]
    fn malformed_rows_report_their_line() {
        let csv = format!("{MEDICINE_CSV_HEADER}\nParacetamol 500\n");

        assert_eq!(
            parse_medicine_csv(&csv),
            Err(CsvError::WrongColumnCount {
                row: 2,
                expected: 12,
                found: 1
            })
        );
    }

    #[test]
    fn invalid_gst_and_schedule_values_are_rejected() {
        let csv = format!(
            "{MEDICINE_CSV_HEADER}\n\
             Paracetamol 500,,Dzy Labs,500 mg,Tablet,general,30049099,7,10,10,20,\n"
        );
        assert!(matches!(
            parse_medicine_csv(&csv),
            Err(CsvError::InvalidRow { row: 2, .. })
        ));

        let csv = format!(
            "{MEDICINE_CSV_HEADER}\n\
             Paracetamol 500,,Dzy Labs,500 mg,Tablet,schedule-z,30049099,12,10,10,20,\n"
        );
        assert!(matches!(
            parse_medicine_csv(&csv),
            Err(CsvError::InvalidRow { row: 2, .. })
        ));
    }

    #[test]
    fn an_empty_file_is_rejected() {
        assert_eq!(parse_medicine_csv(""), Err(CsvError::Empty));
    }
}
