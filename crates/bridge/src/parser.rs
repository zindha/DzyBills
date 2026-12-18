//! Conservative OCR suggestions. Unlabelled numbers never become quantities or money.
//!
//! Two extraction paths are supported:
//!
//! 1. Supplier tables with a detectable column header (`Qty`, `Free`, `Rate`,
//!    `Disc`, `GST`, `MRP`, `Batch`, `Expiry`, `Pack`). Rows are mapped right to
//!    left against that header; a single failed field abandons the table mapping
//!    for that row instead of guessing a column.
//! 2. Explicitly labelled fields (`Qty: 10`, `MRP 2.50`), used when no table
//!    header is active or a row cannot be anchored.
//!
//! Suggestions only. A printed discount is applied to the printed taxable rate,
//! pack quantities are converted using only the pack size printed on the bill,
//! and the desktop review still confirms every line, tax slab and dispensing unit.

use dzybills_domain::{BusinessDate, Money};
use dzybills_storage::MobileBillDraftLine;
use sqlx::Row;
use uuid::Uuid;

use crate::{BridgeError, State, routes::map_storage};

#[derive(Default, Clone)]
struct Fields {
    qty: Option<i64>,
    free_units: Option<i64>,
    cost: Option<i64>,
    mrp: Option<i64>,
    discount_bp: Option<i64>,
    gst_rate_percent: Option<i64>,
    tax_basis: Option<String>,
    pack_units: Option<i64>,
    qty_basis: Option<String>,
    batch: Option<String>,
    expiry: Option<String>,
}

/// One detected supplier-table column.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Column {
    Name,
    Pack,
    Qty,
    Free,
    Rate,
    Discount,
    Gst,
    Amount,
    Mrp,
    Batch,
    Expiry,
    Ignore,
}

#[derive(Clone, Debug)]
struct Table {
    columns: Vec<Column>,
    tax_basis: Option<String>,
}

pub(crate) async fn parse_lines(
    state: &State,
    pages: &[&str],
) -> Result<Vec<MobileBillDraftLine>, BridgeError> {
    let mut lines = Vec::new();
    for text in pages {
        // A header is page-local: supplier tables repeat their columns per page.
        let mut table: Option<Table> = None;
        for raw in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            if lines.len() >= 500 {
                return Err(BridgeError::TooLarge(
                    "bill contains more than 500 OCR lines",
                ));
            }
            if is_summary(raw) {
                continue;
            }
            if let Some(detected) = detect_header(raw) {
                table = Some(detected);
                continue;
            }
            let lower = raw.to_lowercase();
            if [
                "invoice",
                "supplier",
                "gstin",
                "subtotal",
                "date:",
                "s.no",
                "description qty",
                "medicine qty",
            ]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
            {
                continue;
            }
            let (name, fields) = match table.as_ref() {
                Some(table) => match parse_table(table, raw) {
                    Some(parsed) => parsed,
                    None => extract(raw),
                },
                None => extract(raw),
            };
            if name.is_empty() {
                continue;
            }
            let (suggested_name, medicine_id, reference_match) = resolve_name(state, &name).await?;
            let complete = medicine_id.is_some()
                && fields.qty.is_some()
                && fields.cost.is_some()
                && fields.mrp.is_some()
                && fields.batch.is_some()
                && fields.expiry.is_some();
            let confidence = if complete {
                0.95
            } else if medicine_id.is_some() {
                0.7
            } else if reference_match {
                0.5
            } else {
                0.15
            };
            // The printed quantity may be in strips or boxes. `qty` remains the
            // printed count until the desktop maps a master and converts it.
            lines.push(MobileBillDraftLine {
                id: Uuid::new_v4().to_string(),
                line_no: i64::try_from(lines.len() + 1)
                    .map_err(|_| BridgeError::TooLarge("too many lines"))?,
                raw_text: raw.to_owned(),
                medicine_id,
                name: suggested_name,
                qty: fields.qty,
                free_units: fields.free_units,
                discount_bp: fields.discount_bp,
                pack_units: fields.pack_units,
                qty_basis: fields.qty_basis,
                gst_rate_percent: fields.gst_rate_percent,
                tax_basis: fields.tax_basis,
                unit_cost_paise: fields.cost,
                mrp_paise: fields.mrp,
                batch_number: fields.batch,
                expiry_date: fields.expiry,
                confidence,
                needs_review: !complete,
            });
        }
    }
    Ok(lines)
}

fn is_summary(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    [
        "grand total",
        "tax total",
        "sub total",
        "subtotal",
        "invoice total",
        "net amount",
        "total amount",
        "amount payable",
        "round off",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

/// Recognizes a column header and records its order and tax notation.
fn detect_header(raw: &str) -> Option<Table> {
    let tokens = header_tokens(raw);
    if tokens.len() < 3 {
        return None;
    }
    let mut columns = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let lower = tokens[index].to_lowercase();
        let pair = tokens
            .get(index + 1)
            .map(|next| format!("{lower} {}", next.to_lowercase()));
        let (column, consumed) = match pair.as_deref().and_then(label_column) {
            Some(column) => (column, 2),
            None => (label_column(&lower).unwrap_or(Column::Ignore), 1),
        };
        columns.push(column);
        index += consumed;
    }
    let has_quantity = columns
        .iter()
        .any(|column| matches!(column, Column::Qty | Column::Free));
    let has_price = columns
        .iter()
        .any(|column| matches!(column, Column::Rate | Column::Mrp));
    if !has_quantity || !has_price {
        return None;
    }
    let flat = raw.to_lowercase();
    let tax_basis = if flat.contains("igst") {
        Some("inter".to_owned())
    } else if flat.contains("cgst") || flat.contains("sgst") {
        Some("intra".to_owned())
    } else {
        None
    };
    Some(Table { columns, tax_basis })
}

fn header_tokens(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(|token| token.trim_matches(['|', ',', ';', ':', '.']).to_owned())
        .filter(|token| !token.is_empty())
        .collect()
}

fn label_column(text: &str) -> Option<Column> {
    match text {
        "name" | "product" | "products" | "description" | "particulars" | "medicine"
        | "medicines" | "item" | "items" => Some(Column::Name),
        "pack" | "packing" | "pack size" | "packsize" | "packs" => Some(Column::Pack),
        // Strip/box headers still select the quantity column; the printed unit
        // basis is recovered from the pack cell or review.
        "qty" | "quantity" | "qnty" | "quant" | "nos" | "qty." | "strip" | "strips" | "str"
        | "box" | "boxes" => Some(Column::Qty),
        "free" | "free qty" | "bonus" | "bonus qty" | "scheme" | "free units" => Some(Column::Free),
        "rate" | "cost" | "ptr" | "unit rate" | "pur rate" | "purchase rate" => Some(Column::Rate),
        "disc" | "discount" | "disc%" | "discount%" | "dis" | "dis%" => Some(Column::Discount),
        "gst" | "gst%" | "gst %" | "tax" | "tax%" | "tax %" | "igst" | "cgst" | "sgst" => {
            Some(Column::Gst)
        }
        "amount" | "value" | "net" | "net amount" | "amt" => Some(Column::Amount),
        "mrp" | "m.r.p" | "mrp." => Some(Column::Mrp),
        "batch" | "batch no" | "batch no." | "batchno" | "b.no" | "bat" | "b.no." => {
            Some(Column::Batch)
        }
        "exp" | "exp." | "expiry" | "exp date" | "expiry date" | "exp dt" => Some(Column::Expiry),
        _ => None,
    }
}

/// Maps one row right to left against the active header.
///
/// Returns `None` when any anchored field is invalid, so a shifted or merged
/// OCR row never produces a plausible-looking but wrong quantity or price.
fn parse_table(table: &Table, raw: &str) -> Option<(String, Fields)> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    // A row with exactly one token per printed column is unambiguous; align by
    // position, which also handles uppercase/abbreviated tax headers.
    if tokens.len() == table.columns.len() {
        return aligned_row(table, &tokens);
    }
    let mut fields = Fields::default();
    let mut printed_rate: Option<i64> = None;
    let mut cursor = tokens.len();
    for column in table.columns.iter().rev() {
        match column {
            Column::Name | Column::Ignore => {}
            Column::Amount => {
                cursor = cursor.checked_sub(1)?;
                parse_money(tokens[cursor])?;
            }
            Column::Qty => {
                cursor = cursor.checked_sub(1)?;
                let value = tokens[cursor].parse::<i64>().ok()?;
                if !(1..=9999).contains(&value) {
                    return None;
                }
                fields.qty = Some(value);
            }
            Column::Free => {
                cursor = cursor.checked_sub(1)?;
                let value = tokens[cursor].parse::<i64>().ok()?;
                if !(0..=9999).contains(&value) {
                    return None;
                }
                fields.free_units = Some(value);
            }
            Column::Rate => {
                cursor = cursor.checked_sub(1)?;
                printed_rate = Some(parse_money(tokens[cursor])?);
            }
            Column::Discount => {
                cursor = cursor.checked_sub(1)?;
                fields.discount_bp = Some(parse_discount(tokens[cursor])?);
            }
            Column::Gst => {
                cursor = cursor.checked_sub(1)?;
                fields.gst_rate_percent = Some(parse_gst(tokens[cursor])?);
            }
            Column::Mrp => {
                cursor = cursor.checked_sub(1)?;
                let value = parse_money(tokens[cursor])?;
                if value <= 0 {
                    return None;
                }
                fields.mrp = Some(value);
            }
            Column::Batch => {
                cursor = cursor.checked_sub(1)?;
                let value = tokens[cursor];
                if !valid_batch(value) {
                    return None;
                }
                fields.batch = Some(value.to_owned());
            }
            Column::Expiry => {
                cursor = cursor.checked_sub(1)?;
                fields.expiry = Some(parse_expiry(tokens[cursor])?);
            }
            Column::Pack => {
                cursor = cursor.checked_sub(1)?;
                let (units, basis) = parse_pack(tokens[cursor])?;
                fields.pack_units = Some(units);
                fields.qty_basis = basis;
            }
        }
    }
    if let Some(rate) = printed_rate {
        fields.cost = Some(apply_discount(rate, fields.discount_bp.unwrap_or(0))?);
    }
    fields.tax_basis.clone_from(&table.tax_basis);
    let name = tokens[..cursor]
        .join(" ")
        .trim_matches(['|', ':', ','])
        .trim()
        .to_owned();
    if name.is_empty()
        || name.chars().all(|character| character.is_ascii_digit())
        || name.chars().count() > 200
    {
        return None;
    }
    Some((name, fields))
}

fn aligned_row(table: &Table, tokens: &[&str]) -> Option<(String, Fields)> {
    let mut fields = Fields::default();
    let mut printed_rate = None;
    let mut name_parts = Vec::new();
    for (column, token) in table.columns.iter().zip(tokens) {
        match column {
            Column::Name | Column::Ignore => name_parts.push(*token),
            Column::Amount => {
                parse_money(token)?;
            }
            Column::Qty => {
                let value = token.parse::<i64>().ok()?;
                if !(1..=9999).contains(&value) {
                    return None;
                }
                fields.qty = Some(value);
            }
            Column::Free => {
                let value = token.parse::<i64>().ok()?;
                if !(0..=9999).contains(&value) {
                    return None;
                }
                fields.free_units = Some(value);
            }
            Column::Rate => printed_rate = Some(parse_money(token)?),
            Column::Discount => fields.discount_bp = Some(parse_discount(token)?),
            Column::Gst => fields.gst_rate_percent = Some(parse_gst(token)?),
            Column::Mrp => {
                let value = parse_money(token)?;
                if value <= 0 {
                    return None;
                }
                fields.mrp = Some(value);
            }
            Column::Batch => {
                if !valid_batch(token) {
                    return None;
                }
                fields.batch = Some((*token).to_owned());
            }
            Column::Expiry => fields.expiry = Some(parse_expiry(token)?),
            Column::Pack => {
                let (units, basis) = parse_pack(token)?;
                fields.pack_units = Some(units);
                fields.qty_basis = basis;
            }
        }
    }
    if let Some(rate) = printed_rate {
        fields.cost = Some(apply_discount(rate, fields.discount_bp.unwrap_or(0))?);
    }
    fields.tax_basis.clone_from(&table.tax_basis);
    let name = name_parts
        .join(" ")
        .trim_matches(['|', ':', ','])
        .trim()
        .to_owned();
    if name.is_empty() || name.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    Some((name, fields))
}

fn parse_money(token: &str) -> Option<i64> {
    let cleaned = token
        .trim_matches(['|', ',', ';', ':'])
        .replace(['₹', '¥'], "");
    Some(Money::parse_rupees(&cleaned).ok()?.paise())
}

/// Converts a printed `10`, `10%` or `10.5%` discount to basis points.
fn parse_discount(token: &str) -> Option<i64> {
    let value: String = token
        .chars()
        .filter(|character| character.is_ascii_digit() || *character == '.')
        .collect();
    let (whole, fraction) = value.split_once('.').unwrap_or((&value, ""));
    if fraction.len() > 2 || whole.is_empty() {
        return None;
    }
    let whole = whole.parse::<i64>().ok()?;
    let fraction = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().ok()? * 10,
        _ => fraction.parse::<i64>().ok()?,
    };
    let basis_points = whole.checked_mul(100)?.checked_add(fraction)?;
    (0..=10_000).contains(&basis_points).then_some(basis_points)
}

fn parse_gst(token: &str) -> Option<i64> {
    let value: String = token.chars().filter(char::is_ascii_digit).collect();
    let value = value.parse::<i64>().ok()?;
    matches!(value, 0 | 5 | 12 | 18).then_some(value)
}

fn parse_expiry(token: &str) -> Option<String> {
    BusinessDate::parse_expiry(token)
        .ok()
        .map(BusinessDate::to_iso)
}

/// Reads a printed pack such as `10x10`, `10's` or `10s`.
fn parse_pack(token: &str) -> Option<(i64, Option<String>)> {
    let lower = token.to_lowercase();
    if let Some((left, right)) = lower.split_once('x') {
        let units = left.trim().parse::<i64>().ok()?;
        let strips = right
            .trim()
            .trim_end_matches(['s', '\''])
            .parse::<i64>()
            .ok()?;
        let pack = units
            .checked_mul(strips)
            .filter(|pack| (1..=9999).contains(pack))?;
        return Some((pack, Some("box".to_owned())));
    }
    let digits: String = lower.chars().take_while(char::is_ascii_digit).collect();
    let units = digits.parse::<i64>().ok()?;
    if !(1..=9999).contains(&units) {
        return None;
    }
    let rest = &lower[digits.len()..];
    let basis = if rest.contains("box") {
        Some("box".to_owned())
    } else if rest.contains('s') || rest.contains("strip") || rest.contains('\'') {
        Some("strip".to_owned())
    } else {
        None
    };
    Some((units, basis))
}

/// Applies a taxable-rate discount and rounds to the nearest paise.
fn apply_discount(rate_paise: i64, discount_bp: i64) -> Option<i64> {
    if rate_paise < 0 || !(0..=10_000).contains(&discount_bp) {
        return None;
    }
    let numerator = i128::from(rate_paise) * i128::from(10_000 - discount_bp) + 5_000;
    i64::try_from(numerator / 10_000).ok()
}

async fn resolve_name(
    state: &State,
    name: &str,
) -> Result<(String, Option<String>, bool), BridgeError> {
    let products = state
        .database
        .search_medicine_catalog(name, 25, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    let normalized = normalize(name);
    let mut candidates: Vec<_> = products
        .iter()
        .filter(|m| normalize(&m.name) == normalized)
        .collect();
    let exact_name = !candidates.is_empty();
    if candidates.is_empty() {
        candidates = products
            .iter()
            .filter(|m| normalize(&m.composition) == normalized)
            .collect();
    }
    let matched = if candidates.len() == 1 {
        candidates.first().copied()
    } else {
        None
    };
    let suggested_name = matched.map_or_else(|| name.to_owned(), |m| m.name.clone());
    let c = &state.scope;
    let masters=sqlx::query("SELECT id,name,manufacturer FROM medicines WHERE tenant_id = ? AND branch_id = ? AND is_active = 1 AND lower(trim(name)) = lower(?) ORDER BY id LIMIT 3")
            .bind(&c.tenant_id).bind(&c.branch_id).bind(&suggested_name).fetch_all(state.database.pool()).await?;
    let mut eligible = Vec::new();
    for row in &masters {
        let manufacturer: Option<String> = row.try_get("manufacturer")?;
        if matched.is_none_or(|m| {
            manufacturer
                .is_some_and(|manufacturer| normalize(&manufacturer) == normalize(&m.manufacturer))
        }) {
            eligible.push(row);
        }
    }
    let medicine_id =
        if eligible.len() == 1 && candidates.len() <= 1 && (matched.is_none() || exact_name) {
            Some(eligible[0].try_get::<String, _>("id")?)
        } else {
            None
        };
    Ok((suggested_name, medicine_id, matched.is_some()))
}

fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn label(text: &str) -> Option<&'static str> {
    match text
        .trim_matches([':', '=', '.', '|'])
        .to_ascii_lowercase()
        .as_str()
    {
        "qty" | "quantity" => Some("qty"),
        "free" | "bonus" | "scheme" | "free qty" => Some("free"),
        "cost" | "rate" | "ptr" => Some("cost"),
        "mrp" => Some("mrp"),
        "disc" | "discount" | "dis" => Some("discount"),
        "gst" | "tax" | "gst%" => Some("gst"),
        "pack" | "packing" => Some("pack"),
        "batch" | "batch_no" | "batchno" | "b.no" => Some("batch"),
        "exp" | "expiry" => Some("expiry"),
        _ => None,
    }
}

fn extract(raw: &str) -> (String, Fields) {
    let tokens: Vec<_> = raw.split_whitespace().collect();
    let mut fields = Fields::default();
    let mut first = tokens.len();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        let (key, inline) = token.split_once([':', '=']).unwrap_or((token, ""));
        if let Some(key) = label(key) {
            first = first.min(index);
            let value = if inline.is_empty() {
                index += 1;
                tokens.get(index).copied().unwrap_or("")
            } else {
                inline
            };
            let value = value.trim_matches(['|', ',', ';', '%']);
            match key {
                "qty" => fields.qty = value.parse::<i64>().ok().filter(|n| (1..=9999).contains(n)),
                "free" => {
                    fields.free_units =
                        value.parse::<i64>().ok().filter(|n| (0..=9999).contains(n));
                }
                "cost" => fields.cost = parse_money(value),
                "mrp" => fields.mrp = parse_money(value).filter(|n| *n > 0),
                "discount" => fields.discount_bp = parse_discount(value),
                "gst" => fields.gst_rate_percent = parse_gst(value),
                "pack" => {
                    if let Some((units, basis)) = parse_pack(value) {
                        fields.pack_units = Some(units);
                        fields.qty_basis = basis;
                    }
                }
                "batch" => fields.batch = valid_batch(value).then(|| value.to_owned()),
                "expiry" => fields.expiry = parse_expiry(value),
                _ => {}
            }
        }
        index += 1;
    }
    // A printed scheme discount applies to the taxable rate regardless of label order.
    if let (Some(rate), Some(discount)) = (fields.cost, fields.discount_bp) {
        fields.cost = apply_discount(rate, discount);
    }
    (
        tokens[..first]
            .join(" ")
            .trim_matches(['|', ':'])
            .trim()
            .to_owned(),
        fields,
    )
}

fn valid_batch(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 40
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-/.".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::{Fields, Table, detect_header, extract, parse_table};

    fn table(raw: &str) -> Table {
        detect_header(raw).expect("header should be recognized")
    }

    fn row(header: &str, raw: &str) -> (String, Fields) {
        parse_table(&table(header), raw).expect("row should anchor")
    }

    #[test]
    fn labelled_fields_use_integer_paise_and_preserve_missing_values() {
        let (name, f) = extract("Dolo 650 Qty:10 Cost:1.25 MRP:2.50 Batch:B-01 Exp:2999-12-31");
        assert_eq!(name, "Dolo 650");
        assert_eq!(f.qty, Some(10));
        assert_eq!(f.cost, Some(125));
        assert_eq!(f.mrp, Some(250));
        assert_eq!(f.batch.as_deref(), Some("B-01"));
        assert_eq!(f.expiry.as_deref(), Some("2999-12-31"));
        let (_, f) = extract("Unclear tablets 20 12.50");
        assert!(f.qty.is_none());
        assert!(f.cost.is_none());
        let (_, f) = extract("Tablet Qty:-1 Cost:1.234 MRP:0 Batch:../ Exp:2030-02-31");
        assert!(f.qty.is_none());
        assert!(f.cost.is_none());
        assert!(f.mrp.is_none());
        assert!(f.expiry.is_none());
    }

    #[test]
    fn labelled_free_discount_gst_and_pack_are_evidence_only() {
        let (_, f) = extract("Dolo Qty:10 Free:2 Rate:100 Disc:10% GST:12 Pack:10's");
        assert_eq!(f.qty, Some(10));
        assert_eq!(f.free_units, Some(2));
        assert_eq!(f.discount_bp, Some(1_000));
        assert_eq!(f.gst_rate_percent, Some(12));
        assert_eq!(f.pack_units, Some(10));
        assert_eq!(f.qty_basis.as_deref(), Some("strip"));
        // The printed taxable rate is reduced by the printed discount.
        assert_eq!(f.cost, Some(9_000));
    }

    #[test]
    fn supplier_table_maps_columns_right_to_left() {
        let (name, f) = row(
            "Product Pack Qty Free Rate Disc GST Amount MRP Batch Exp",
            "Dolo 650 10x10 2 1 100.00 10 12 190.00 250.00 B-99 02/27",
        );
        assert_eq!(name, "Dolo 650");
        assert_eq!(f.pack_units, Some(100));
        assert_eq!(f.qty_basis.as_deref(), Some("box"));
        assert_eq!(f.qty, Some(2));
        assert_eq!(f.free_units, Some(1));
        // 100.00 less a 10% supplier discount.
        assert_eq!(f.cost, Some(9_000));
        assert_eq!(f.discount_bp, Some(1_000));
        assert_eq!(f.gst_rate_percent, Some(12));
        assert_eq!(f.mrp, Some(25_000));
        assert_eq!(f.batch.as_deref(), Some("B-99"));
        // A month-only printed expiry means the last day of that month.
        assert_eq!(f.expiry.as_deref(), Some("2027-02-28"));
    }

    #[test]
    fn supplier_table_detects_inter_state_tax_notation() {
        let header = "Item Qty Rate IGST MRP Batch Exp";
        assert_eq!(table(header).tax_basis.as_deref(), Some("inter"));
        let (_, f) = row(header, "Amoxy 5 20.00 12 30.00 A-1 11/26");
        assert_eq!(f.tax_basis.as_deref(), Some("inter"));
    }

    #[test]
    fn a_shifted_row_is_declined_instead_of_guessed() {
        let header = "Item Qty Rate MRP Batch Exp";
        // Missing the batch token shifts every trailing column; the row must not
        // silently become a quantity/price guess.
        assert!(parse_table(&table(header), "Dolo 2 100.00 200.00 02/27").is_none());
        // A non-numeric amount likewise breaks alignment.
        assert!(
            parse_table(
                &table("Item Qty Rate Amount MRP Batch Exp"),
                "Dolo 2 100.00 pending 200.00 B 02/27"
            )
            .is_none()
        );
    }

    #[test]
    fn headers_without_quantity_and_price_are_not_tables() {
        assert!(detect_header("Invoice No Date Supplier GSTIN").is_none());
        assert!(detect_header("Batch Expiry MRP").is_none());
        assert!(detect_header("Product Qty Rate").is_some());
    }
}
