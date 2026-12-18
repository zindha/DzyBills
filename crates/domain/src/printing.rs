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
const MAX_PRINTER_NAME_LENGTH: usize = 120;
const MAX_PRINTER_HOST_LENGTH: usize = 253;

/// A physical destination for a rendered receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintOutput {
    /// Write a text file and open it in Notepad, as earlier builds did.
    #[default]
    TextFile,
    /// Submit raw ESC/POS bytes to a Windows printer queue.
    WindowsPrinter,
    /// Send raw ESC/POS bytes to a network printer on TCP port 9100 by default.
    NetworkPrinter,
}

impl PrintOutput {
    /// Returns the stable settings/UI code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::TextFile => "text_file",
            Self::WindowsPrinter => "windows_printer",
            Self::NetworkPrinter => "network_printer",
        }
    }

    /// Returns a human-readable destination label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::TextFile => "Text file",
            Self::WindowsPrinter => "Windows printer",
            Self::NetworkPrinter => "Network printer",
        }
    }

    /// Parses a stable settings/UI code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "text_file" => Some(Self::TextFile),
            "windows_printer" => Some(Self::WindowsPrinter),
            "network_printer" => Some(Self::NetworkPrinter),
            _ => None,
        }
    }
}

/// Paper/document medium selected for customer invoices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintMedia {
    /// Thermal receipt printer (ESC/POS or text file).
    #[default]
    Thermal,
    /// Dot-matrix continuous stationery using a fixed character width.
    DotMatrix,
    /// A4 invoice document opened for printing.
    A4,
    /// A3 invoice document opened for printing.
    A3,
}

impl PrintMedia {
    /// Returns the stable settings/UI code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Thermal => "thermal",
            Self::DotMatrix => "dot_matrix",
            Self::A4 => "a4",
            Self::A3 => "a3",
        }
    }

    /// Parses a stable settings/UI code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "thermal" => Some(Self::Thermal),
            "dot_matrix" => Some(Self::DotMatrix),
            "a4" => Some(Self::A4),
            "a3" => Some(Self::A3),
            _ => None,
        }
    }

    /// Returns the human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Thermal => "Thermal",
            Self::DotMatrix => "Dot matrix",
            Self::A4 => "A4",
            Self::A3 => "A3",
        }
    }
}

/// Label command language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelFormat {
    /// Code 39 SVG for the operating-system print dialog.
    #[default]
    Svg,
    /// TSPL/TSPL2 direct printer commands.
    Tspl,
    /// ZPL II direct printer commands.
    Zpl,
}

impl LabelFormat {
    /// Returns the stable settings/UI code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Tspl => "tspl",
            Self::Zpl => "zpl",
        }
    }

    /// Returns the human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Svg => "SVG",
            Self::Tspl => "TSPL",
            Self::Zpl => "ZPL",
        }
    }

    /// Parses a stable settings/UI code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "svg" => Some(Self::Svg),
            "tspl" => Some(Self::Tspl),
            "zpl" => Some(Self::Zpl),
            _ => None,
        }
    }
}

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
    /// Network output was selected without a host.
    #[error("a network printer host is required")]
    MissingPrinterHost,
    /// The network port cannot be used.
    #[error("network printer port must be between 1 and 65535")]
    InvalidPrinterPort,
    /// Label dimensions are outside the supported range.
    #[error("label width and height must be between 20 and 120 mm")]
    InvalidLabelSize,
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
    /// Paper/document medium for customer invoices.
    pub media: PrintMedia,
    /// Optional logo image path used by A4/A3 invoice documents.
    pub logo_path: String,
    /// Receipt paper width in characters.
    pub paper_width_chars: u16,
    /// Number of copies requested by a print client.
    pub copies: u8,
    /// Whether a print client should start printing automatically.
    pub auto_print: bool,
    /// Where rendered receipts are delivered.
    pub output: PrintOutput,
    /// Windows printer queue name; empty selects the default printer.
    pub printer_name: String,
    /// Network printer host name or IPv4 address.
    pub network_host: String,
    /// Network printer raw-print port, normally 9100.
    pub network_port: u16,
    /// Whether ESC/POS output cuts the paper after the receipt.
    pub cut_paper: bool,
    /// Whether ESC/POS output kicks the cash drawer after the receipt.
    pub open_cash_drawer: bool,
    /// Label command language.
    pub label_format: LabelFormat,
    /// Label width in millimetres.
    pub label_width_mm: u16,
    /// Label height in millimetres.
    pub label_height_mm: u16,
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
            media: PrintMedia::Thermal,
            logo_path: String::new(),
            paper_width_chars: 42,
            copies: 1,
            auto_print: false,
            output: PrintOutput::TextFile,
            printer_name: String::new(),
            network_host: String::new(),
            network_port: 9100,
            cut_paper: true,
            open_cash_drawer: false,
            label_format: LabelFormat::Svg,
            label_width_mm: 50,
            label_height_mm: 25,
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
        let width_ok = match self.media {
            PrintMedia::Thermal => matches!(self.paper_width_chars, 32 | 42 | 58),
            PrintMedia::DotMatrix => matches!(self.paper_width_chars, 80 | 132),
            PrintMedia::A4 | PrintMedia::A3 => {
                matches!(self.paper_width_chars, 32 | 42 | 58 | 80 | 132)
            }
        };
        if !width_ok {
            return Err(PrintSettingsError::InvalidPaperWidth);
        }
        if self.logo_path.chars().count() > 1000 || self.logo_path.chars().any(char::is_control) {
            return Err(PrintSettingsError::FieldTooLong {
                field: "logo path",
                max: 1000,
            });
        }
        if !(1..=3).contains(&self.copies) {
            return Err(PrintSettingsError::InvalidCopies);
        }
        if self.printer_name.chars().count() > MAX_PRINTER_NAME_LENGTH {
            return Err(PrintSettingsError::FieldTooLong {
                field: "printer name",
                max: MAX_PRINTER_NAME_LENGTH,
            });
        }
        if self.network_host.chars().count() > MAX_PRINTER_HOST_LENGTH {
            return Err(PrintSettingsError::FieldTooLong {
                field: "network host",
                max: MAX_PRINTER_HOST_LENGTH,
            });
        }
        if self.output == PrintOutput::NetworkPrinter {
            if self.network_host.trim().is_empty() {
                return Err(PrintSettingsError::MissingPrinterHost);
            }
            if self.network_port == 0 {
                return Err(PrintSettingsError::InvalidPrinterPort);
            }
        }
        if !(20..=120).contains(&self.label_width_mm) || !(20..=120).contains(&self.label_height_mm)
        {
            return Err(PrintSettingsError::InvalidLabelSize);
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
    /// Free scheme units included in `units`.
    pub free_units: i64,
    /// The unit price charged.
    pub unit_price: Money,
    /// The line total.
    pub total: Money,
}

/// One payment portion shown on a split-tender receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptTender {
    /// The payment-mode label, such as `Cash`.
    pub label: String,
    /// Amount paid with this mode.
    pub amount: Money,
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
    /// Split tenders. When more than one is present, each is printed;
    /// zero or one keeps the single payment-mode line.
    pub tenders: Vec<ReceiptTender>,
    /// The taxable value.
    pub taxable: Money,
    /// The central GST share.
    pub cgst: Money,
    /// The state GST share.
    pub sgst: Money,
    /// The integrated GST share.
    pub igst: Money,
    /// The whole-rupee adjustment.
    pub round_off: Money,
    /// The loyalty redemption deducted after tax.
    pub loyalty_discount: Money,
    /// Points redeemed on this bill.
    pub loyalty_points_redeemed: i64,
    /// Points earned on this bill.
    pub loyalty_points_earned: i64,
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
#[expect(
    clippy::too_many_lines,
    reason = "receipt sections are emitted in the order the paper must show them"
)]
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
    if receipt.tenders.len() > 1 {
        for tender in &receipt.tenders {
            push_wrapped(
                &mut out,
                &amount_line(&format!("{}  ", tender.label), tender.amount, width),
                width,
            );
        }
    } else {
        push_wrapped(
            &mut out,
            &format!("Payment  {}", receipt.payment_mode),
            width,
        );
    }
    separator(&mut out, width);

    for line in &receipt.lines {
        push_wrapped(&mut out, &line.name, width);
        let paid_units = line.units.saturating_sub(line.free_units);
        if paid_units > 0 {
            let gross = paid_units
                .checked_mul(line.unit_price.paise())
                .filter(|amount| *amount >= line.total.paise());
            let printed_amount = gross.map_or(line.total, Money::from_paise);
            push_wrapped(
                &mut out,
                &format!(
                    "  {} x {} = {}",
                    paid_units, line.unit_price, printed_amount
                ),
                width,
            );
            if let Some(discount) = gross
                .and_then(|amount| amount.checked_sub(line.total.paise()))
                .filter(|amount| *amount > 0)
            {
                push_wrapped(
                    &mut out,
                    &format!("  Discount {}", Money::from_paise(discount)),
                    width,
                );
                push_wrapped(&mut out, &format!("  Net {}", line.total), width);
            }
        }
        if line.free_units > 0 {
            push_wrapped(
                &mut out,
                &format!("  +{} free with this line", line.free_units),
                width,
            );
        }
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
        if receipt.igst.paise() > 0 {
            push_wrapped(
                &mut out,
                &amount_line("IGST     ", receipt.igst, width),
                width,
            );
        }
    }
    push_wrapped(
        &mut out,
        &amount_line("Round off", receipt.round_off, width),
        width,
    );
    if receipt.loyalty_discount.paise() > 0 {
        push_wrapped(
            &mut out,
            &amount_line(
                "Loyalty  ",
                Money::from_paise(-receipt.loyalty_discount.paise()),
                width,
            ),
            width,
        );
    }
    if receipt.loyalty_points_redeemed > 0 || receipt.loyalty_points_earned > 0 {
        push_wrapped(
            &mut out,
            &format!(
                "Points   -{} redeemed  +{} earned",
                receipt.loyalty_points_redeemed, receipt.loyalty_points_earned
            ),
            width,
        );
    }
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

/// Encodes a receipt as ESC/POS bytes for a thermal printer.
///
/// The text layout is exactly [`render_receipt_with_options`], with unsupported
/// glyphs transliterated to ASCII because common thermal printers do not carry a
/// Tamil or rupee font. The `TOTAL` line is bold and, when enabled, the ticket is
/// cut and the cash drawer kicked.
#[must_use]
pub fn render_receipt_escpos(receipt: &Receipt, settings: &PrintSettings) -> Vec<u8> {
    let settings = if settings.validate().is_ok() {
        settings
    } else {
        &PrintSettings::default()
    };
    encode_receipt_escpos_text(&render_receipt_with_options(receipt, settings), settings)
}

/// Encodes already rendered receipt text as ESC/POS commands.
#[must_use]
pub fn encode_receipt_escpos_text(text: &str, settings: &PrintSettings) -> Vec<u8> {
    const ESC: u8 = 0x1B;
    const GS: u8 = 0x1D;
    let mut out = Vec::with_capacity(text.len() + 64);
    // Initialize and select PC437, the most widely available thermal code page.
    out.extend_from_slice(&[ESC, b'@']);
    out.extend_from_slice(&[ESC, b't', 0]);
    for line in text.lines() {
        if line.starts_with("TOTAL") {
            out.extend_from_slice(&[ESC, b'E', 1]);
            push_escpos_line(&mut out, line);
            out.extend_from_slice(&[ESC, b'E', 0]);
        } else {
            push_escpos_line(&mut out, line);
        }
    }
    // Feed clear of the print head before optional hardware actions.
    out.extend_from_slice(&[ESC, b'd', 3]);
    if settings.open_cash_drawer {
        out.extend_from_slice(&[ESC, b'p', 0, 25, 250]);
    }
    if settings.cut_paper {
        out.extend_from_slice(&[GS, b'V', 1]);
    }
    out
}

fn push_escpos_line(out: &mut Vec<u8>, line: &str) {
    for ch in line.chars() {
        match ch {
            '₹' => out.extend_from_slice(b"Rs."),
            '—' | '–' => out.push(b'-'),
            '·' => out.push(b'.'),
            '…' => out.extend_from_slice(b"..."),
            '\t' => out.push(b' '),
            ch if ch.is_ascii() && !ch.is_ascii_control() => out.push(ch as u8),
            _ => out.push(b'?'),
        }
    }
    out.push(b'\n');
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

/// Renders an A4/A3 invoice document with optional shop logo.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one self-contained HTML invoice template is clearer than partial string assembly"
)]
pub fn render_invoice_html(receipt: &Receipt, settings: &PrintSettings) -> String {
    let page = match settings.media {
        PrintMedia::A3 => "A3",
        _ => "A4",
    };
    let pharmacy_name = non_empty(Some(settings.pharmacy_name.as_str()))
        .unwrap_or_else(|| receipt.pharmacy_name.trim());
    let address =
        non_empty(Some(settings.address.as_str())).unwrap_or_else(|| receipt.address.trim());
    let gstin = if settings.show_gstin {
        settings.gstin.as_deref().or(receipt.gstin.as_deref())
    } else {
        None
    };
    let mut logo = String::new();
    if let Some(path) = non_empty(Some(settings.logo_path.as_str())) {
        let path = path.replace('\\', "/");
        let src = if path.starts_with("file:") {
            path
        } else if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        };
        let _ = write!(
            logo,
            r#"<img class="logo" src="{}" alt="Shop logo">"#,
            html_escape(&src)
        );
    }
    let mut rows = String::new();
    for line in &receipt.lines {
        let detail_cells = if settings.show_batch_expiry {
            format!(
                "<td>{}</td><td>{}</td>",
                html_escape(&line.batch_number),
                html_escape(&line.expiry)
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            rows,
            "<tr><td>{}</td>{detail_cells}<td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
            html_escape(&line.name),
            line.units,
            line.unit_price,
            line.total
        );
    }
    let detail_headers = if settings.show_batch_expiry {
        "<th>Batch</th><th>Expiry</th>"
    } else {
        ""
    };
    let mut gst = String::new();
    if settings.show_gst_breakup {
        let _ = write!(
            gst,
            "<div class=\"summary\"><span>Taxable {}</span><span>CGST {}</span><span>SGST {}</span><span>IGST {}</span><span class=\"grand\">Total {}</span></div>",
            receipt.taxable, receipt.cgst, receipt.sgst, receipt.igst, receipt.total
        );
    } else {
        let _ = write!(
            gst,
            "<div class=\"summary\"><span class=\"grand\">Total {}</span></div>",
            receipt.total
        );
    }
    let customer = if settings.show_patient {
        receipt.customer.as_deref().unwrap_or("Walk-in")
    } else {
        "Walk-in"
    };
    let doctor = if settings.show_doctor {
        receipt.doctor.as_deref()
    } else {
        None
    };
    let mut meta = format!(
        "<div><strong>Invoice</strong> {}</div><div><strong>Date</strong> {}</div><div><strong>Customer</strong> {}</div><div><strong>Payment</strong> {}</div>",
        html_escape(&receipt.invoice_number),
        html_escape(&receipt.date),
        html_escape(customer),
        html_escape(&receipt.payment_mode)
    );
    if let Some(doctor) = doctor {
        let _ = write!(
            meta,
            "<div><strong>Doctor</strong> {}</div>",
            html_escape(doctor)
        );
    }
    if receipt.tenders.len() > 1 {
        for tender in &receipt.tenders {
            let _ = write!(
                meta,
                "<div><strong>{}</strong> {}</div>",
                html_escape(&tender.label),
                tender.amount
            );
        }
    }
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title><style>\
         @page {{ size: {page}; margin: 12mm; }}\
         * {{ box-sizing: border-box; }}\
         body {{ font-family: Arial, sans-serif; color: #111; margin: 0; }}\
         .sheet {{ max-width: 100%; }}\
         header {{ display: flex; gap: 18px; align-items: center; border-bottom: 2px solid #1f6f5c; padding-bottom: 12px; }}\
         .logo {{ max-height: 84px; max-width: 180px; object-fit: contain; }}\
         h1 {{ font-size: 22px; margin: 0 0 4px; }}\
         .muted {{ color: #555; font-size: 12px; }}\
         .meta {{ display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px 24px; margin: 16px 0; font-size: 13px; }}\
         table {{ width: 100%; border-collapse: collapse; font-size: 12px; }}\
         th {{ background: #eef5f2; text-align: left; padding: 7px 6px; border-bottom: 1px solid #bbb; }}\
         td {{ padding: 6px; border-bottom: 1px solid #ddd; }}\
         .num {{ text-align: right; white-space: nowrap; }}\
         .summary {{ margin-top: 14px; display: flex; justify-content: flex-end; gap: 18px; flex-wrap: wrap; font-size: 13px; }}\
         .grand {{ font-weight: 700; font-size: 15px; }}\
         footer {{ margin-top: 24px; padding-top: 10px; border-top: 1px solid #ccc; font-size: 11px; color: #444; white-space: pre-wrap; }}\
         </style></head><body><div class=\"sheet\"><header>{logo}<div><h1>{name}</h1><div class=\"muted\">{address}</div>{gstin_line}</div></header>\
         <div class=\"meta\">{meta}</div>\
         <table><thead><tr><th>Medicine</th>{detail_headers}<th class=\"num\">Qty</th><th class=\"num\">Rate</th><th class=\"num\">Amount</th></tr></thead><tbody>{rows}</tbody></table>\
         {gst}<footer>{footer}</footer></div></body></html>",
        title = html_escape(&format!("Invoice {}", receipt.invoice_number)),
        logo = logo,
        name = html_escape(pharmacy_name),
        address = html_escape(address),
        gstin_line = gstin
            .filter(|value| !value.trim().is_empty())
            .map(|value| format!("<div class=\"muted\">GSTIN {}</div>", html_escape(value)))
            .unwrap_or_default(),
        meta = meta,
        detail_headers = detail_headers,
        rows = rows,
        gst = gst,
        footer = html_escape(&settings.footer_terms)
    )
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use crate::Money;

    use super::{
        PrescriptionSheet, PrintMedia, PrintOutput, PrintSettings, PrintSettingsError, Receipt,
        ReceiptLine, ReceiptTender, RegisterEntry, encode_receipt_escpos_text, render_invoice_html,
        render_prescription_sheet, render_receipt, render_receipt_escpos,
        render_receipt_with_options,
    };

    fn receipt() -> Receipt {
        Receipt {
            tenders: Vec::new(),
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
            igst: Money::ZERO,
            round_off: Money::ZERO,
            loyalty_discount: Money::ZERO,
            loyalty_points_redeemed: 0,
            loyalty_points_earned: 0,
            total: Money::from_paise(60_000),
            lines: vec![ReceiptLine {
                name: "Paracetamol 500".to_owned(),
                batch_number: "B-001".to_owned(),
                expiry: "2999-12-31".to_owned(),
                units: 3,
                free_units: 0,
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
    fn a_split_receipt_prints_each_tender_instead_of_the_single_payment_line() {
        let single = render_receipt(&receipt());
        assert!(single.contains("Payment  UPI"), "{single}");
        let mut receipt = receipt();
        receipt.tenders = vec![
            ReceiptTender {
                label: "Cash".to_owned(),
                amount: Money::from_paise(25_000),
            },
            ReceiptTender {
                label: "UPI".to_owned(),
                amount: Money::from_paise(35_000),
            },
        ];
        let text = render_receipt(&receipt);
        assert!(text.contains("Cash"), "{text}");
        assert!(text.contains("250.00"), "{text}");
        assert!(text.contains("UPI"), "{text}");
        assert!(text.contains("350.00"), "{text}");
        assert!(!text.contains("Payment  UPI"), "{text}");
    }

    #[test]
    fn a_discounted_receipt_prints_gross_discount_and_net_without_false_multiplication() {
        let mut receipt = receipt();
        receipt.lines[0].total = Money::from_paise(54_000);
        let text = render_receipt(&receipt);
        assert!(text.contains("3 x 200.00 = 600.00"));
        assert!(text.contains("Discount 60.00"));
        assert!(text.contains("Net 540.00"));
        assert!(!text.contains("3 x 200.00 = 540.00"));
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
    fn a3_invoice_html_carries_logo_paper_size_and_escaped_identity() {
        let settings = PrintSettings {
            media: PrintMedia::A3,
            logo_path: "C:\\Shop\\logo.png".to_owned(),
            pharmacy_name: "Dzy <Pharmacy>".to_owned(),
            ..PrintSettings::default()
        };
        let html = render_invoice_html(&receipt(), &settings);
        assert!(html.contains("@page { size: A3;"));
        assert!(html.contains("file:///C:/Shop/logo.png"));
        assert!(html.contains("Dzy &lt;Pharmacy&gt;"));
        assert!(html.contains("B1P1/26-27/0001"));
        assert!(html.contains("Paracetamol 500"));
    }

    #[test]
    fn invoice_html_honors_batch_visibility() {
        let settings = PrintSettings {
            media: PrintMedia::A4,
            show_batch_expiry: false,
            ..PrintSettings::default()
        };
        let html = render_invoice_html(&receipt(), &settings);
        assert!(!html.contains("<th>Batch</th>"));
        assert!(!html.contains("B-001"));
        assert!(html.contains("Paracetamol 500"));
    }

    #[test]
    fn old_saved_settings_default_new_media_fields() {
        let settings: PrintSettings =
            serde_json::from_str(r#"{"paper_width_chars":42,"copies":1}"#).unwrap();
        assert_eq!(settings.media, PrintMedia::Thermal);
        assert!(settings.logo_path.is_empty());
        assert!(settings.validate().is_ok());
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
        settings.label_width_mm = 10;
        assert_eq!(
            settings.validate(),
            Err(super::PrintSettingsError::InvalidLabelSize)
        );
        settings.label_width_mm = 50;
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
    fn a_receipt_reconciles_loyalty_redemption_and_points() {
        let mut receipt = receipt();
        receipt.loyalty_discount = Money::from_paise(300);
        receipt.loyalty_points_redeemed = 3;
        receipt.loyalty_points_earned = 5;
        receipt.total = Money::from_paise(59_700);
        let text = render_receipt(&receipt);

        assert!(text.contains("Loyalty"));
        assert!(text.contains("₹-3.00"));
        assert!(text.contains("Points   -3 redeemed  +5 earned"));
        assert!(text.contains("₹597.00"));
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

    #[test]
    fn escpos_output_initializes_bolds_totals_and_cuts() {
        let bytes = render_receipt_escpos(&receipt(), &PrintSettings::default());
        let text = String::from_utf8_lossy(&bytes);

        assert!(bytes.starts_with(&[0x1B, b'@']));
        assert!(text.contains("Dzy Pharmacy"));
        // ₹ becomes Rs. because common thermal printers have no rupee glyph.
        assert!(text.contains("Rs.600.00"));
        assert!(!text.contains('₹'));
        // Bold-on, TOTAL, bold-off.
        assert!(text.contains("\u{1b}E\u{1}TOTAL"));
        // Partial cut at the end.
        assert!(bytes.ends_with(&[0x1D, b'V', 1]));
    }

    #[test]
    fn escpos_hardware_actions_are_opt_in() {
        let settings = PrintSettings {
            cut_paper: false,
            open_cash_drawer: true,
            ..PrintSettings::default()
        };
        let bytes = encode_receipt_escpos_text("TOTAL    Rs.1.00\n", &settings);
        let drawer = [0x1B, b'p', 0, 25, 250];

        assert!(bytes.windows(drawer.len()).any(|window| window == drawer));
        assert!(!bytes.ends_with(&[0x1D, b'V', 1]));
    }

    #[test]
    fn print_output_codes_round_trip() {
        for output in [
            PrintOutput::TextFile,
            PrintOutput::WindowsPrinter,
            PrintOutput::NetworkPrinter,
        ] {
            assert_eq!(PrintOutput::from_code(output.code()), Some(output));
        }
        assert_eq!(PrintOutput::from_code("unknown"), None);
    }

    #[test]
    fn network_output_requires_host_and_port() {
        let mut settings = PrintSettings {
            output: PrintOutput::NetworkPrinter,
            network_host: "  ".to_owned(),
            ..PrintSettings::default()
        };
        assert_eq!(
            settings.validate(),
            Err(PrintSettingsError::MissingPrinterHost)
        );
        settings.network_host = "192.168.1.50".to_owned();
        settings.network_port = 0;
        assert_eq!(
            settings.validate(),
            Err(PrintSettingsError::InvalidPrinterPort)
        );
        settings.network_port = 9100;
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn stored_settings_without_printer_fields_keep_old_defaults() {
        let settings: PrintSettings = serde_json::from_str(
            r#"{"paper_width_chars":58,"copies":2,"auto_print":true,"footer_terms":"Old terms"}"#,
        )
        .unwrap();

        assert_eq!(settings.output, PrintOutput::TextFile);
        assert_eq!(settings.network_port, 9100);
        assert!(settings.cut_paper);
        assert!(!settings.open_cash_drawer);
        assert_eq!(settings.footer_terms, "Old terms");
    }
}
