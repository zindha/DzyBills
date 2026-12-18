//! GSTR-2A/2B portal statement parsing for purchase reconciliation.

use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{BusinessDate, Money};

/// A GSTR-2A/2B import failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Gstr2Error {
    /// The selected file is not valid JSON.
    #[error("GSTR-2A/2B file is not valid JSON: {0}")]
    InvalidJson(String),
    /// The file has no supplier invoice section.
    #[error("GSTR-2A/2B file has no b2b supplier invoices")]
    MissingB2b,
    /// A return period is malformed.
    #[error("GSTR-2A/2B return period must be MMYYYY")]
    InvalidPeriod,
    /// An invoice or note date is malformed.
    #[error("GSTR-2A/2B date {0} is not DD-MM-YYYY")]
    InvalidDate(String),
    /// A monetary value is malformed.
    #[error("GSTR-2A/2B amount {0} is not a valid rupee value")]
    InvalidAmount(String),
    /// A required field is absent.
    #[error("GSTR-2A/2B field {0} is required")]
    MissingField(&'static str),
    /// A monetary value is negative.
    #[error("GSTR-2A/2B field {field} cannot be negative")]
    NegativeAmount {
        /// The field name.
        field: &'static str,
    },
}

/// The kind of supplier document in a GSTR-2A/2B statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gstr2DocumentKind {
    /// An original supplier invoice.
    Invoice,
    /// An amended supplier invoice.
    Amendment,
    /// A supplier credit note.
    CreditNote,
    /// A supplier debit note.
    DebitNote,
}

impl Gstr2DocumentKind {
    /// Returns the stable label shown in reconciliation output.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Invoice => "Invoice",
            Self::Amendment => "Amendment",
            Self::CreditNote => "Credit note",
            Self::DebitNote => "Debit note",
        }
    }

    /// Returns the stable code stored in the statement archive.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Invoice => "invoice",
            Self::Amendment => "amendment",
            Self::CreditNote => "credit_note",
            Self::DebitNote => "debit_note",
        }
    }

    /// Parses a stored archive code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "invoice" => Some(Self::Invoice),
            "amendment" => Some(Self::Amendment),
            "credit_note" => Some(Self::CreditNote),
            "debit_note" => Some(Self::DebitNote),
            _ => None,
        }
    }
}

/// Returns the SHA-256 hex fingerprint of an imported statement file.
#[must_use]
pub fn gstr2_fingerprint(text: &str) -> String {
    use core::fmt::Write as _;
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// One supplier document in a GSTR-2A/2B statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2Invoice {
    /// Invoice, amendment, or note.
    pub kind: Gstr2DocumentKind,
    /// The supplier GSTIN, normalized to uppercase.
    pub supplier_gstin: String,
    /// The supplier trade name, when supplied.
    pub supplier_name: String,
    /// The supplier document number, normalized to uppercase.
    pub invoice_number: String,
    /// The document date in `YYYY-MM-DD` form.
    pub invoice_date: String,
    /// The invoice or note value including tax.
    pub invoice_value: Money,
    /// The taxable value.
    pub taxable: Money,
    /// Input central GST.
    pub cgst: Money,
    /// Input state GST.
    pub sgst: Money,
    /// Input integrated GST.
    pub igst: Money,
    /// Input cess.
    pub cess: Money,
    /// Whether the portal marks this document's ITC as available.
    pub itc_available: bool,
    /// Whether the supplier placed this document under reverse charge.
    pub reverse_charge: bool,
    /// The portal's ITC-unavailability reason, when present.
    pub reason: String,
}

/// A parsed GSTR-2A or GSTR-2B statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gstr2Statement {
    /// The statement kind, `GSTR-2A` or `GSTR-2B`.
    pub source: String,
    /// The recipient GSTIN printed in the file, when present.
    pub gstin: Option<String>,
    /// The return period in `MMYYYY` form, when present.
    pub period: Option<String>,
    /// Supplier documents from `b2b`, `b2ba`, `cdnr` and `cdnra`.
    pub invoices: Vec<Gstr2Invoice>,
}

/// Parses a GSTR-2B (portal 3.x) or GSTR-2A JSON file.
///
/// Real 2B files put taxable and tax amounts on `itms[].itm_det`; 2A may put
/// them at document level. Both are accepted, and `dt` is accepted as a date
/// alias for `idt`. Amendments and supplier notes are included.
///
/// # Errors
///
/// Returns [`Gstr2Error`] for malformed JSON, dates, periods, amounts, or a
/// missing invoice/note section.
pub fn parse_gstr2(text: &str) -> Result<Gstr2Statement, Gstr2Error> {
    let root: Value =
        serde_json::from_str(text).map_err(|error| Gstr2Error::InvalidJson(error.to_string()))?;
    if !root.is_object() {
        return Err(Gstr2Error::InvalidJson("root is not an object".to_owned()));
    }
    let effective = root
        .get("data")
        .filter(|value| value.is_object())
        .unwrap_or(&root);
    let gstin = optional_text(effective.get("gstin")).map(|value| value.to_uppercase());
    let raw_period =
        optional_text(effective.get("rtnprd")).or_else(|| optional_text(effective.get("fp")));
    let period = raw_period
        .map(|value| validate_period(&value))
        .transpose()?;

    let docdata = effective.get("docdata");
    let source = if docdata.is_some() {
        "GSTR-2B"
    } else {
        "GSTR-2A"
    };
    let mut invoices = Vec::new();
    let mut saw_section = false;
    for (section, kind) in [
        ("b2b", Gstr2DocumentKind::Invoice),
        ("b2ba", Gstr2DocumentKind::Amendment),
    ] {
        if let Some(parties) = section_value(docdata, effective, section) {
            saw_section = true;
            invoices.extend(parse_parties(parties, kind, "inv")?);
        }
    }
    for section in ["cdnr", "cdnra"] {
        if let Some(parties) = section_value(docdata, effective, section) {
            saw_section = true;
            invoices.extend(parse_parties(parties, Gstr2DocumentKind::CreditNote, "nt")?);
        }
    }
    if !saw_section {
        return Err(Gstr2Error::MissingB2b);
    }
    Ok(Gstr2Statement {
        source: source.to_owned(),
        gstin,
        period,
        invoices,
    })
}

fn section_value<'a>(
    docdata: Option<&'a Value>,
    root: &'a Value,
    section: &str,
) -> Option<&'a Value> {
    docdata
        .and_then(|value| value.get(section))
        .filter(|value| value.is_array())
        .or_else(|| root.get(section).filter(|value| value.is_array()))
}

fn parse_parties(
    parties: &Value,
    kind: Gstr2DocumentKind,
    document_field: &'static str,
) -> Result<Vec<Gstr2Invoice>, Gstr2Error> {
    let parties = parties.as_array().ok_or(Gstr2Error::MissingB2b)?;
    let mut invoices = Vec::new();
    for party in parties {
        let supplier_gstin = optional_text(party.get("ctin"))
            .map(|value| value.to_uppercase())
            .filter(|value| !value.is_empty())
            .ok_or(Gstr2Error::MissingField("ctin"))?;
        let supplier_name = optional_text(party.get("trdnm"))
            .or_else(|| optional_text(party.get("cname")))
            .unwrap_or_default();
        let documents = party
            .get(document_field)
            .and_then(Value::as_array)
            .ok_or(Gstr2Error::MissingField(document_field))?;
        for document in documents {
            invoices.push(parse_document(
                kind,
                &supplier_gstin,
                &supplier_name,
                document,
            )?);
        }
    }
    Ok(invoices)
}

fn parse_document(
    kind: Gstr2DocumentKind,
    supplier_gstin: &str,
    supplier_name: &str,
    document: &Value,
) -> Result<Gstr2Invoice, Gstr2Error> {
    let (number_field, date_fields): (&'static str, &'static [&'static str]) = match kind {
        Gstr2DocumentKind::CreditNote | Gstr2DocumentKind::DebitNote => ("ntnum", &["ntdt", "dt"]),
        Gstr2DocumentKind::Invoice | Gstr2DocumentKind::Amendment => ("inum", &["idt", "dt"]),
    };
    let kind = if matches!(
        kind,
        Gstr2DocumentKind::CreditNote | Gstr2DocumentKind::DebitNote
    ) {
        match optional_text(document.get("typ"))
            .or_else(|| optional_text(document.get("ntty")))
            .as_deref()
        {
            Some(value) if value.eq_ignore_ascii_case("D") => Gstr2DocumentKind::DebitNote,
            _ => Gstr2DocumentKind::CreditNote,
        }
    } else {
        kind
    };
    let invoice_number = optional_text(document.get(number_field))
        .map(|value| value.trim().to_uppercase())
        .filter(|value| !value.is_empty())
        .ok_or(Gstr2Error::MissingField(number_field))?;
    let raw_date = date_fields
        .iter()
        .find_map(|field| optional_text(document.get(*field)))
        .ok_or(Gstr2Error::MissingField(date_fields[0]))?;
    let invoice_date = parse_portal_date(&raw_date)?;
    let invoice_value = amount(document.get("val"), "val")?;

    let items = document
        .get("itms")
        .or_else(|| document.get("items"))
        .and_then(Value::as_array);
    let (taxable, cgst, sgst, igst, cess, item_itc_available) =
        if let Some(items) = items.filter(|items| !items.is_empty()) {
            let mut taxable = 0_i64;
            let mut cgst = 0_i64;
            let mut sgst = 0_i64;
            let mut igst = 0_i64;
            let mut cess = 0_i64;
            let mut itc_available = true;
            for item in items {
                let detail = item.get("itm_det").unwrap_or(item);
                taxable = add_paise(taxable, amount(detail.get("txval"), "txval")?.paise())?;
                cgst = add_paise(cgst, amount_any(detail, &["camt", "cgst"], "camt")?.paise())?;
                sgst = add_paise(sgst, amount_any(detail, &["samt", "sgst"], "samt")?.paise())?;
                igst = add_paise(igst, amount_any(detail, &["iamt", "igst"], "iamt")?.paise())?;
                cess = add_paise(
                    cess,
                    amount_any(detail, &["csamt", "cess"], "csamt")?.paise(),
                )?;
                if optional_text(detail.get("itcavl"))
                    .is_some_and(|value| value.eq_ignore_ascii_case("N"))
                {
                    itc_available = false;
                }
            }
            (
                Money::from_paise(taxable),
                Money::from_paise(cgst),
                Money::from_paise(sgst),
                Money::from_paise(igst),
                Money::from_paise(cess),
                itc_available,
            )
        } else {
            (
                amount(document.get("txval"), "txval")?,
                amount_any(document, &["camt", "cgst"], "camt")?,
                amount_any(document, &["samt", "sgst"], "samt")?,
                amount_any(document, &["iamt", "igst"], "iamt")?,
                amount_any(document, &["csamt", "cess"], "csamt")?,
                true,
            )
        };

    let itc_available = optional_text(document.get("itcavl"))
        .is_none_or(|value| !value.trim().eq_ignore_ascii_case("N"))
        && item_itc_available;
    let reverse_charge = optional_text(document.get("rchrg"))
        .or_else(|| optional_text(document.get("rev")))
        .is_some_and(|value| value.eq_ignore_ascii_case("Y"));
    let reason = optional_text(document.get("rsn")).unwrap_or_default();
    Ok(Gstr2Invoice {
        kind,
        supplier_gstin: supplier_gstin.to_owned(),
        supplier_name: supplier_name.to_owned(),
        invoice_number,
        invoice_date,
        invoice_value,
        taxable,
        cgst,
        sgst,
        igst,
        cess,
        itc_available,
        reverse_charge,
        reason,
    })
}

fn add_paise(total: i64, amount: i64) -> Result<i64, Gstr2Error> {
    total
        .checked_add(amount)
        .ok_or(Gstr2Error::InvalidAmount("itms total overflow".to_owned()))
}

fn optional_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.trim().to_owned()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn validate_period(text: &str) -> Result<String, Gstr2Error> {
    let text = text.trim();
    if text.len() != 6 || !text.chars().all(|character| character.is_ascii_digit()) {
        return Err(Gstr2Error::InvalidPeriod);
    }
    let month = text[..2]
        .parse::<u8>()
        .map_err(|_| Gstr2Error::InvalidPeriod)?;
    if !(1..=12).contains(&month) {
        return Err(Gstr2Error::InvalidPeriod);
    }
    Ok(text.to_owned())
}

fn parse_portal_date(text: &str) -> Result<String, Gstr2Error> {
    let text = text.trim();
    let normalized = if let Some((day, month, year)) = split_dmy(text) {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        text.to_owned()
    };
    BusinessDate::parse(&normalized)
        .map(BusinessDate::to_iso)
        .map_err(|_| Gstr2Error::InvalidDate(text.to_owned()))
}

fn split_dmy(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split(['-', '/']);
    let day = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let year = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((day, month, year))
}

fn amount_any(object: &Value, fields: &[&str], field: &'static str) -> Result<Money, Gstr2Error> {
    fields
        .iter()
        .find_map(|name| object.get(*name))
        .map_or(Ok(Money::ZERO), |value| amount(Some(value), field))
}

fn amount(value: Option<&Value>, field: &'static str) -> Result<Money, Gstr2Error> {
    let Some(value) = value else {
        return Ok(Money::ZERO);
    };
    let text = match value {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.trim().to_owned(),
        Value::Null => return Ok(Money::ZERO),
        _ => return Err(Gstr2Error::InvalidAmount(value.to_string())),
    };
    let paise = decimal_paise(&text).ok_or_else(|| Gstr2Error::InvalidAmount(text.clone()))?;
    if paise < 0 {
        return Err(Gstr2Error::NegativeAmount { field });
    }
    Ok(Money::from_paise(paise))
}

fn decimal_paise(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if text.starts_with('+') {
        return None;
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole.chars().all(|character| character.is_ascii_digit())
        || !fraction.chars().all(|character| character.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() {
        0_i128
    } else {
        whole.parse::<i128>().ok()?
    };
    let mut fraction_digits = fraction.chars();
    let first = fraction_digits
        .next()
        .and_then(|c| c.to_digit(10))
        .unwrap_or(0);
    let second = fraction_digits
        .next()
        .and_then(|c| c.to_digit(10))
        .unwrap_or(0);
    let paise = whole
        .checked_mul(100)?
        .checked_add(i128::from(first * 10 + second))?;
    let paise = if negative { -paise } else { paise };
    i64::try_from(paise).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GSTR2B: &str = r#"{
        "gstin": "33AAACB1234C1Z5",
        "rtnprd": "122026",
        "version": "3.0",
        "docdata": {
            "b2b": [{
                "ctin": "33AAACB1234C1Z5",
                "trdnm": "Example Distributor",
                "inv": [{
                    "inum": "INV/42",
                    "idt": "01-12-2026",
                    "val": 11200.00,
                    "itms": [{
                        "num": 1,
                        "itm_det": {
                            "rt": 12,
                            "txval": 10000.00,
                            "camt": 600.00,
                            "samt": 600.00,
                            "iamt": 0,
                            "csamt": 0
                        }
                    }],
                    "itcavl": "Y"
                }]
            }],
            "b2ba": [{
                "ctin": "33AAACB1234C1Z5",
                "trdnm": "Example Distributor",
                "inv": [{
                    "inum": "INV/43",
                    "dt": "02-12-2026",
                    "val": 5600.00,
                    "itms": [{
                        "num": 1,
                        "itm_det": {
                            "rt": 12,
                            "txval": 5000.00,
                            "camt": 300.00,
                            "samt": 300.00
                        }
                    }]
                }]
            }],
            "cdnr": [{
                "ctin": "33AAACB1234C1Z5",
                "trdnm": "Example Distributor",
                "nt": [{
                    "ntnum": "CN/1",
                    "ntdt": "03-12-2026",
                    "val": 1120.00,
                    "itms": [{
                        "num": 1,
                        "itm_det": {
                            "txval": 1000.00,
                            "camt": 60.00,
                            "samt": 60.00
                        }
                    }]
                }]
            }]
        }
    }"#;

    const GSTR2A: &str = r#"{
        "gstin": "33AAACB1234C1Z5",
        "fp": "122026",
        "b2b": [{
            "ctin": "33AAACB1234C1Z5",
            "trdnm": "Example Distributor",
            "inv": [{
                "inum": "inv/42",
                "idt": "01/12/2026",
                "val": 11200,
                "txval": 10000,
                "camt": 600,
                "samt": 600
            }]
        }]
    }"#;

    #[test]
    fn parses_gstr2b_items_amendments_and_notes() {
        let statement = parse_gstr2(GSTR2B).unwrap();
        assert_eq!(statement.source, "GSTR-2B");
        assert_eq!(statement.period.as_deref(), Some("122026"));
        assert_eq!(statement.invoices.len(), 3);
        let invoice = &statement.invoices[0];
        assert_eq!(invoice.kind, Gstr2DocumentKind::Invoice);
        assert_eq!(invoice.invoice_date, "2026-12-01");
        assert_eq!(invoice.supplier_gstin, "33AAACB1234C1Z5");
        assert_eq!(invoice.invoice_number, "INV/42");
        assert_eq!(invoice.invoice_value, Money::from_paise(1_120_000));
        assert_eq!(invoice.taxable, Money::from_paise(1_000_000));
        assert_eq!(invoice.cgst, Money::from_paise(60_000));
        assert!(invoice.itc_available);
        assert_eq!(statement.invoices[1].kind, Gstr2DocumentKind::Amendment);
        assert_eq!(statement.invoices[1].invoice_date, "2026-12-02");
        assert_eq!(statement.invoices[2].kind, Gstr2DocumentKind::CreditNote);
        assert_eq!(statement.invoices[2].invoice_number, "CN/1");
        assert_eq!(statement.invoices[2].taxable, Money::from_paise(100_000));
    }

    #[test]
    fn parses_gstr2a_document_level_amounts() {
        let statement = parse_gstr2(GSTR2A).unwrap();
        assert_eq!(statement.source, "GSTR-2A");
        let invoice = &statement.invoices[0];
        assert_eq!(invoice.invoice_number, "INV/42");
        assert_eq!(invoice.taxable, Money::from_paise(1_000_000));
        assert_eq!(invoice.igst, Money::ZERO);
        assert_eq!(invoice.cess, Money::ZERO);
        assert!(invoice.itc_available);
    }

    #[test]
    fn parses_fractional_rupees_without_float_rounding() {
        let value = serde_json::json!({"val": "11200.05"});
        assert_eq!(
            amount(value.get("val"), "val").unwrap(),
            Money::from_paise(1_120_005)
        );
        assert_eq!(decimal_paise("123.4"), Some(12_340));
        assert_eq!(decimal_paise("123.45"), Some(12_345));
        assert_eq!(decimal_paise("bad"), None);
    }

    #[test]
    fn rejects_bad_period_date_and_missing_sections() {
        assert_eq!(parse_gstr2("{}"), Err(Gstr2Error::MissingB2b));
        let bad_period = GSTR2B.replace("122026", "132026");
        assert_eq!(parse_gstr2(&bad_period), Err(Gstr2Error::InvalidPeriod));
        let bad_date = GSTR2B.replace("01-12-2026", "31-02-2026");
        assert!(parse_gstr2(&bad_date).is_err());
    }

    #[test]
    fn itc_unavailable_items_and_reverse_charge_are_kept() {
        let statement = parse_gstr2(
            &GSTR2B.replace(
                "\"itcavl\": \"Y\"",
                "\"itcavl\": \"Y\", \"rchrg\": \"Y\", \"rsn\": \"POS mismatch\"",
            )
            .replace(
                "\"samt\": 600.00,\n                            \"iamt\": 0,",
                "\"samt\": 600.00, \"itcavl\": \"N\",\n                            \"iamt\": 0,",
            ),
        )
        .unwrap();
        assert!(!statement.invoices[0].itc_available);
        assert!(statement.invoices[0].reverse_charge);
        assert_eq!(statement.invoices[0].reason, "POS mismatch");
    }

    const PORTAL_2B: &str = r#"{
        "data": {
            "gstin": "33AAACB1234C1Z5",
            "rtnprd": "122026",
            "docdata": {
                "b2b": [{
                    "ctin": "33AAACB1234C1Z5",
                    "trdnm": "Portal Distributor",
                    "inv": [{
                        "inum": "PORTAL/1",
                        "dt": "15-12-2026",
                        "val": 11200.00,
                        "items": [{
                            "num": 1,
                            "txval": 10000.00,
                            "cgst": 600.00,
                            "sgst": 600.00,
                            "igst": 0,
                            "cess": 0
                        }],
                        "rev": "Y"
                    }]
                }]
            }
        }
    }"#;

    #[test]
    fn parses_data_wrapper_direct_item_taxes_and_reverse_charge() {
        let statement = parse_gstr2(PORTAL_2B).unwrap();
        assert_eq!(statement.source, "GSTR-2B");
        assert_eq!(statement.gstin.as_deref(), Some("33AAACB1234C1Z5"));
        assert_eq!(statement.period.as_deref(), Some("122026"));
        let invoice = &statement.invoices[0];
        assert_eq!(invoice.invoice_number, "PORTAL/1");
        assert_eq!(invoice.invoice_date, "2026-12-15");
        assert_eq!(invoice.taxable, Money::from_paise(1_000_000));
        assert_eq!(invoice.cgst, Money::from_paise(60_000));
        assert_eq!(invoice.sgst, Money::from_paise(60_000));
        assert!(invoice.reverse_charge);
    }

    #[test]
    fn distinguishes_credit_and_debit_notes() {
        let debit = GSTR2B.replace("\"ntnum\": \"CN/1\"", "\"ntnum\": \"DN/1\", \"typ\": \"D\"");
        let statement = parse_gstr2(&debit).unwrap();
        assert_eq!(statement.invoices[2].kind, Gstr2DocumentKind::DebitNote);
        assert_eq!(statement.invoices[2].invoice_number, "DN/1");
    }

    #[test]
    fn kind_codes_round_trip_and_fingerprint_is_stable_sha256() {
        for kind in [
            Gstr2DocumentKind::Invoice,
            Gstr2DocumentKind::Amendment,
            Gstr2DocumentKind::CreditNote,
            Gstr2DocumentKind::DebitNote,
        ] {
            assert_eq!(
                Gstr2DocumentKind::from_code(kind.code()),
                Some(kind),
                "round trip {}",
                kind.code()
            );
        }
        assert_eq!(Gstr2DocumentKind::from_code("other"), None);
        let fingerprint = super::gstr2_fingerprint("{\"a\":1}");
        assert_eq!(fingerprint.len(), 64);
        assert!(fingerprint.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(fingerprint, super::gstr2_fingerprint("{\"a\":1}"));
        assert_ne!(fingerprint, super::gstr2_fingerprint("{\"a\":2}"));
    }
}
