//! Code 39 barcode labels rendered as printable SVG.

use core::fmt::Write as _;

use thiserror::Error;

use crate::Money;

/// A label could not be encoded.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LabelError {
    /// The barcode contains characters Code 39 cannot represent or has an unusable length.
    #[error("barcode must contain 6 to 20 uppercase letters, digits, or - . $ / + %")]
    InvalidBarcode,
    /// The label dimensions are outside the supported range.
    #[error("label width/height must be between 20 and 120 mm")]
    InvalidLayout,
}

/// The content of one shelf or pack label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// The pharmacy trading name.
    pub pharmacy_name: String,
    /// The medicine name.
    pub medicine_name: String,
    /// The optional strength printed under the name.
    pub strength: Option<String>,
    /// The barcode digits or letters.
    pub barcode: String,
    /// The optional selling price.
    pub price: Option<Money>,
    /// The optional batch number.
    pub batch_number: Option<String>,
    /// The optional expiry date.
    pub expiry: Option<String>,
}

/// Renders a printable SVG label with a Code 39 barcode.
///
/// # Errors
///
/// Returns [`LabelError::InvalidBarcode`] when the barcode cannot be encoded.
pub fn render_label_svg(label: &Label) -> Result<String, LabelError> {
    let encoded = encode_code39(&label.barcode)?;
    let module = 2;
    let margin = 12;
    let bar_top = 34;
    let bar_height = 70;

    let mut bars = String::new();
    let mut x = margin;
    for (index, width) in encoded.iter().enumerate() {
        let width = i32::from(*width) * module;
        if index % 2 == 0 {
            let _ = writeln!(
                bars,
                r##"<rect x="{x}" y="{bar_top}" width="{width}" height="{bar_height}" fill="#000000"/>"##
            );
        }
        x += width;
    }
    let content_width = x - margin;
    let width = content_width + margin * 2;
    let center = width / 2;

    let mut text = String::new();
    let _ = writeln!(
        text,
        r##"<text x="{center}" y="9" font-family="Arial, sans-serif" font-size="8" text-anchor="middle" fill="#000000">{}</text>"##,
        escape_xml(&label.pharmacy_name)
    );
    let _ = writeln!(
        text,
        r##"<text x="{center}" y="21" font-family="Arial, sans-serif" font-size="12" text-anchor="middle" fill="#000000">{}</text>"##,
        escape_xml(&label.medicine_name)
    );
    if let Some(strength) = non_empty(label.strength.as_deref()) {
        let _ = writeln!(
            text,
            r##"<text x="{center}" y="32" font-family="Arial, sans-serif" font-size="10" text-anchor="middle" fill="#000000">{}</text>"##,
            escape_xml(strength)
        );
    }
    let detail = match (
        non_empty(label.batch_number.as_deref()),
        non_empty(label.expiry.as_deref()),
    ) {
        (Some(batch), Some(expiry)) => Some(format!("Batch {batch}  Exp {expiry}")),
        (Some(batch), None) => Some(format!("Batch {batch}")),
        (None, Some(expiry)) => Some(format!("Exp {expiry}")),
        (None, None) => None,
    };
    if let Some(detail) = detail {
        let _ = writeln!(
            text,
            r##"<text x="{center}" y="130" font-family="Arial, sans-serif" font-size="9" text-anchor="middle" fill="#000000">{}</text>"##,
            escape_xml(&detail)
        );
    }
    let _ = writeln!(
        text,
        r##"<text x="{center}" y="119" font-family="monospace" font-size="11" text-anchor="middle" fill="#000000">{}</text>"##,
        escape_xml(&label.barcode)
    );
    if let Some(price) = label.price {
        let _ = writeln!(
            text,
            r##"<text x="{center}" y="146" font-family="Arial, sans-serif" font-size="12" font-weight="bold" text-anchor="middle" fill="#000000">MRP ₹{price}</text>"##
        );
    }

    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="152" viewBox="0 0 {width} 152">
<rect width="100%" height="100%" fill="#ffffff"/>
{bars}{text}</svg>
"##
    ))
}

/// Renders a TSPL label command for direct thermal label printers.
///
/// # Errors
///
/// Returns [`LabelError::InvalidBarcode`] or [`LabelError::InvalidLayout`].
pub fn render_label_tspl(
    label: &Label,
    width_mm: u16,
    height_mm: u16,
) -> Result<String, LabelError> {
    validate_layout(width_mm, height_mm)?;
    encode_code39(&label.barcode)?;
    let mut out = String::new();
    let _ = writeln!(out, "SIZE {width_mm} mm,{height_mm} mm");
    let _ = writeln!(out, "GAP 2 mm,0 mm");
    let _ = writeln!(out, "CLS");
    let _ = writeln!(
        out,
        "TEXT 8,8,\"2\",0,1,1,\"{}\"",
        tspl_text(&label.pharmacy_name)
    );
    let _ = writeln!(
        out,
        "TEXT 8,34,\"3\",0,1,1,\"{}\"",
        tspl_text(&label.medicine_name)
    );
    let mut y = 56;
    if let Some(strength) = non_empty(label.strength.as_deref()) {
        let _ = writeln!(out, "TEXT 8,{y},\"2\",0,1,1,\"{}\"", tspl_text(strength));
        y += 22;
    }
    let _ = writeln!(
        out,
        "BARCODE 8,{y},\"39\",50,1,0,2,4,\"{}\"",
        tspl_text(&label.barcode)
    );
    y += 60;
    if let Some(price) = label.price {
        let _ = writeln!(out, "TEXT 8,{y},\"3\",0,1,1,\"MRP Rs.{price}\"");
        y += 24;
    }
    if let Some(detail) = label_detail(label) {
        let _ = writeln!(out, "TEXT 8,{y},\"1\",0,1,1,\"{}\"", tspl_text(&detail));
    }
    let _ = writeln!(out, "PRINT 1,1");
    Ok(out)
}

/// Renders a ZPL II label command for Zebra-compatible printers.
///
/// # Errors
///
/// Returns [`LabelError::InvalidBarcode`] or [`LabelError::InvalidLayout`].
pub fn render_label_zpl(
    label: &Label,
    width_mm: u16,
    height_mm: u16,
) -> Result<String, LabelError> {
    validate_layout(width_mm, height_mm)?;
    encode_code39(&label.barcode)?;
    let width = i32::from(width_mm) * 8;
    let height = i32::from(height_mm) * 8;
    let mut out = String::new();
    let _ = writeln!(out, "^XA");
    let _ = writeln!(out, "^PW{width}");
    let _ = writeln!(out, "^LL{height}");
    let _ = writeln!(
        out,
        "^FO8,8^A0N,18,18^FD{}^FS",
        zpl_text(&label.pharmacy_name)
    );
    let _ = writeln!(
        out,
        "^FO8,28^A0N,24,24^FD{}^FS",
        zpl_text(&label.medicine_name)
    );
    let mut y = 56;
    if let Some(strength) = non_empty(label.strength.as_deref()) {
        let _ = writeln!(out, "^FO8,{y}^A0N,18,18^FD{}^FS", zpl_text(strength));
        y += 22;
    }
    let _ = writeln!(
        out,
        "^FO8,{y}^BY2,2,60^BCN,60,Y,N,N^FD{}^FS",
        zpl_text(&label.barcode)
    );
    y += 70;
    if let Some(price) = label.price {
        let _ = writeln!(out, "^FO8,{y}^A0N,22,22^FDMRP Rs.{price}^FS");
        y += 24;
    }
    if let Some(detail) = label_detail(label) {
        let _ = writeln!(out, "^FO8,{y}^A0N,16,16^FD{}^FS", zpl_text(&detail));
    }
    let _ = writeln!(out, "^XZ");
    Ok(out)
}

fn validate_layout(width_mm: u16, height_mm: u16) -> Result<(), LabelError> {
    if !(20..=120).contains(&width_mm) || !(20..=120).contains(&height_mm) {
        return Err(LabelError::InvalidLayout);
    }
    Ok(())
}

fn label_detail(label: &Label) -> Option<String> {
    match (
        non_empty(label.batch_number.as_deref()),
        non_empty(label.expiry.as_deref()),
    ) {
        (Some(batch), Some(expiry)) => Some(format!("Batch {batch}  Exp {expiry}")),
        (Some(batch), None) => Some(format!("Batch {batch}")),
        (None, Some(expiry)) => Some(format!("Exp {expiry}")),
        (None, None) => None,
    }
}

fn tspl_text(text: &str) -> String {
    text.replace(['"', '\\'], " ").trim().to_owned()
}

fn zpl_text(text: &str) -> String {
    text.replace(['^', '~', '\\'], " ").trim().to_owned()
}

fn encode_code39(barcode: &str) -> Result<Vec<u8>, LabelError> {
    let barcode = barcode.trim();
    if !(6..=20).contains(&barcode.len())
        || !barcode.bytes().all(|byte| {
            byte.is_ascii_digit()
                || byte.is_ascii_uppercase()
                || matches!(byte, b'-' | b'.' | b' ' | b'$' | b'/' | b'+' | b'%')
        })
    {
        return Err(LabelError::InvalidBarcode);
    }

    let wrapped = format!("*{barcode}*");
    let mut elements = Vec::with_capacity(wrapped.len() * 10);
    for (index, character) in wrapped.chars().enumerate() {
        let pattern = pattern(character).ok_or(LabelError::InvalidBarcode)?;
        for module in pattern.bytes() {
            elements.push(if module == b'1' { 3 } else { 1 });
        }
        if index + 1 < wrapped.len() {
            elements.push(1);
        }
    }
    Ok(elements)
}

fn pattern(character: char) -> Option<&'static str> {
    let pattern = match character {
        '0' => "000110100",
        '1' => "100100001",
        '2' => "001100001",
        '3' => "101100000",
        '4' => "000110001",
        '5' => "100110000",
        '6' => "001110000",
        '7' => "000100101",
        '8' => "100100100",
        '9' => "001100100",
        'A' => "100001001",
        'B' => "001001001",
        'C' => "101001000",
        'D' => "000011001",
        'E' => "100011000",
        'F' => "001011000",
        'G' => "000001101",
        'H' => "100001100",
        'I' => "001001100",
        'J' => "000011100",
        'K' => "100000011",
        'L' => "001000011",
        'M' => "101000010",
        'N' => "000010011",
        'O' => "100010010",
        'P' => "001010010",
        'Q' => "000000111",
        'R' => "100000110",
        'S' => "001000110",
        'T' => "000010110",
        'U' => "110000001",
        'V' => "011000001",
        'W' => "111000000",
        'X' => "010010001",
        'Y' => "110010000",
        'Z' => "011010000",
        '-' => "010000101",
        '.' => "110000100",
        ' ' => "011000100",
        '$' => "010101000",
        '/' => "010100010",
        '+' => "010001010",
        '%' => "000101010",
        '*' => "010010100",
        _ => return None,
    };
    Some(pattern)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use crate::Money;

    use super::{
        Label, LabelError, encode_code39, render_label_svg, render_label_tspl, render_label_zpl,
    };

    fn label() -> Label {
        Label {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            medicine_name: "Paracetamol 500".to_owned(),
            strength: Some("500 mg".to_owned()),
            barcode: "8901234567890".to_owned(),
            price: Some(Money::from_paise(2_500)),
            batch_number: Some("B-001".to_owned()),
            expiry: Some("2999-12-31".to_owned()),
        }
    }

    #[test]
    fn code39_encoding_wraps_the_barcode_in_start_and_stop_patterns() {
        let elements = encode_code39("ABC123").unwrap();

        let characters = 6 + 2;
        let expected = characters * 9 + (characters - 1);
        assert_eq!(elements.len(), expected);
        assert!(elements.iter().all(|width| *width == 1 || *width == 3));
    }

    #[test]
    fn a_label_svg_contains_bars_and_human_text() {
        let svg = render_label_svg(&label()).unwrap();

        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("Paracetamol 500"));
        assert!(svg.contains("8901234567890"));
        assert!(svg.contains("Batch B-001"));
        assert!(svg.contains("MRP ₹25.00"));
        assert!(svg.contains("<rect"));
    }

    #[test]
    fn tspl_and_zpl_labels_encode_code39_and_text() {
        let label = label();
        let tspl = render_label_tspl(&label, 50, 25).unwrap();
        assert!(tspl.starts_with("SIZE 50 mm,25 mm"));
        assert!(tspl.contains("BARCODE 8,"));
        assert!(tspl.contains("\"39\""));
        assert!(tspl.ends_with("PRINT 1,1\n"));
        let zpl = render_label_zpl(&label, 50, 25).unwrap();
        assert!(zpl.starts_with("^XA"));
        assert!(zpl.contains("^BCN,60"));
        assert!(zpl.contains("^FD8901234567890^FS"));
        assert!(zpl.ends_with("^XZ\n"));
        assert_eq!(
            render_label_tspl(&label, 10, 25),
            Err(LabelError::InvalidLayout)
        );
    }

    #[test]
    fn invalid_barcodes_are_rejected() {
        let mut draft = label();
        draft.barcode = "abc123".to_owned();
        assert_eq!(render_label_svg(&draft), Err(LabelError::InvalidBarcode));

        draft.barcode = "123".to_owned();
        assert_eq!(render_label_svg(&draft), Err(LabelError::InvalidBarcode));
    }

    #[test]
    fn label_text_is_xml_escaped() {
        let mut draft = label();
        draft.medicine_name = "A & B <500>".to_owned();

        let svg = render_label_svg(&draft).unwrap();

        assert!(svg.contains("A &amp; B &lt;500&gt;"));
    }
}
