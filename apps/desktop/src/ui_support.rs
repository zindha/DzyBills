//! Local presentation glue. No remote/cloud behavior lives here.

/// Formats persisted paise without floating point or invented precision.
pub(super) fn dashboard_money(amount: Money) -> String {
    format!("₹{amount}")
}

/// Displays dispensing units directly; no strip or box conversion is inferred.
pub(super) fn dashboard_units(units: i64) -> String {
    units.to_string()
}

/// Adds the two GST shares in a wider integer before formatting.
pub(super) fn dashboard_gst(cgst: Money, sgst: Money) -> String {
    let paise = i128::from(cgst.paise()) + i128::from(sgst.paise());
    let sign = if paise < 0 { "-" } else { "" };
    let absolute = paise.abs();
    format!("₹{sign}{}.{:02}", absolute / 100, absolute % 100)
}

/// Keeps all four real tender totals, including zero values, in a stable order.
pub(super) fn dashboard_payment_rows(
    split: &dzybills_domain::PaymentSplit,
) -> Vec<(&'static str, String)> {
    [
        ("Cash", split.cash),
        ("UPI", split.upi),
        ("Card", split.card),
        ("Credit", split.credit),
    ]
    .into_iter()
    .map(|(label, amount)| (label, dashboard_money(amount)))
    .collect()
}

/// Preserves the authoritative ranking and caps the presentation at five rows.
pub(super) fn dashboard_top_five(
    rows: &[dzybills_domain::DashboardMedicine],
) -> Vec<(String, String, String)> {
    rows.iter()
        .take(5)
        .map(|row| {
            (
                row.name.clone(),
                dashboard_units(row.units),
                dashboard_money(row.amount),
            )
        })
        .collect()
}

/// Builds Medicine `Choice` labels that stay unique when masters collide.
///
/// Duplicate name/strength labels gain the manufacturer; remaining collisions
/// gain an occurrence suffix so a selected label maps back to one record.
pub(super) fn medicine_choice_labels(records: &[crate::MedicineRecord]) -> Vec<String> {
    let base = |record: &crate::MedicineRecord| match record.strength.as_deref() {
        Some(strength) => format!("{} ({strength})", record.name),
        None => record.name.clone(),
    };
    let mut base_counts = std::collections::HashMap::<String, usize>::new();
    for record in records {
        *base_counts.entry(base(record)).or_default() += 1;
    }
    let mut result_counts = std::collections::HashMap::<String, usize>::new();
    records
        .iter()
        .map(|record| {
            let base = base(record);
            let mut label = if base_counts.get(&base).copied().unwrap_or(0) > 1 {
                record
                    .manufacturer
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map_or_else(
                        || base.clone(),
                        |manufacturer| format!("{base} · {manufacturer}"),
                    )
            } else {
                base
            };
            let count = result_counts.entry(label.clone()).or_default();
            *count += 1;
            if *count > 1 {
                label = format!("{label} · #{}", *count);
            }
            label
        })
        .collect()
}

/// Parses form inputs and validates the same limits as persisted settings.
///
/// # Errors
/// Returns a field-specific message for unsupported width, copies or text lengths.
pub(super) fn parse_print_settings(
    mut settings: dzybills_domain::PrintSettings,
    width: &str,
    copies: &str,
) -> Result<dzybills_domain::PrintSettings, String> {
    settings.paper_width_chars = width.trim().parse::<u16>().map_err(|_| {
        "Paper width must be 32/42/58 for thermal or 80/132 for dot matrix.".to_owned()
    })?;
    settings.copies = copies
        .trim()
        .parse::<u8>()
        .map_err(|_| "Copies must be a whole number from 1 to 3.".to_owned())?;
    settings.pharmacy_name = settings.pharmacy_name.trim().to_owned();
    settings.address = settings.address.trim().to_owned();
    settings.gstin = settings.gstin.as_deref().and_then(crate::optional_text);
    settings.footer_terms = settings.footer_terms.trim().to_owned();
    settings.printer_name = settings.printer_name.trim().to_owned();
    settings.network_host = settings.network_host.trim().to_owned();
    settings.validate().map_err(|error| error.to_string())?;
    Ok(settings)
}

/// An explicitly labelled synthetic receipt; no stored customer data enters preview.
pub(super) fn sample_receipt() -> dzybills_domain::Receipt {
    dzybills_domain::Receipt {
        tenders: Vec::new(),
        pharmacy_name: "Sample pharmacy".into(),
        address: "Sample address · receipt demonstration".into(),
        gstin: Some("SAMPLE GSTIN".into()),
        invoice_number: "SAMPLE / NOT A SALE".into(),
        date: "Sample date".into(),
        customer: Some("Sample patient".into()),
        doctor: Some("Sample prescriber".into()),
        payment_mode: "Cash (sample)".into(),
        taxable: Money::from_paise(2678),
        cgst: Money::from_paise(161),
        sgst: Money::from_paise(161),
        igst: Money::ZERO,
        round_off: Money::ZERO,
        loyalty_discount: Money::ZERO,
        loyalty_points_redeemed: 0,
        loyalty_points_earned: 0,
        total: Money::from_paise(3000),
        lines: vec![dzybills_domain::ReceiptLine {
            name: "Sample medicine with a longer name for width preview".into(),
            batch_number: "SAMPLE-LOT".into(),
            expiry: "Sample MM/YY".into(),
            units: 3,
            free_units: 0,
            unit_price: Money::from_paise(1000),
            total: Money::from_paise(3000),
        }],
    }
}

/// Describes text-file delivery without claiming printer jobs or physical copies.
pub(super) fn receipt_output_message(path: &str, copies: u8, automatic: bool) -> String {
    let action = if automatic {
        "automatically opened"
    } else {
        "opened"
    };
    format!(
        "Receipt saved to {path} and {action} in Notepad. {copies} copies requested; choose copies in the print dialog. No printer job submitted."
    )
}

/// Describes a stored stock audit round from its counted batches and notes.
/// Blank notes are not treated as content, and no missing value is estimated.
pub(super) fn stock_audit_detail(line_count: i64, notes: Option<&str>) -> String {
    let batches = if line_count == 1 {
        "1 batch".to_owned()
    } else {
        format!("{line_count} batches")
    };
    match notes.map(str::trim).filter(|notes| !notes.is_empty()) {
        Some(notes) => format!("{batches} · {notes}"),
        None => batches,
    }
}

/// Joins the stored audit entity type and id for the detail panel.
pub(super) fn audit_entity_label(entity_type: &str, entity_id: &str) -> String {
    format!("{entity_type} · {entity_id}")
}

#[cfg(test)]
mod dashboard_print_tests {
    use super::*;
    use dzybills_domain::{DashboardMedicine, PaymentSplit, PrintOutput, PrintSettings};

    #[test]
    fn printer_form_fields_round_trip_and_require_a_network_target() {
        let settings = parse_print_settings(
            PrintSettings {
                output: PrintOutput::NetworkPrinter,
                printer_name: "  ".to_owned(),
                network_host: "  192.168.1.50 ".to_owned(),
                network_port: 9100,
                cut_paper: false,
                open_cash_drawer: true,
                ..PrintSettings::default()
            },
            "42",
            "2",
        )
        .unwrap();
        assert_eq!(settings.network_host, "192.168.1.50");
        assert_eq!(settings.printer_name, "");
        assert!(!settings.cut_paper && settings.open_cash_drawer);

        let missing_host = PrintSettings {
            output: PrintOutput::NetworkPrinter,
            ..PrintSettings::default()
        };
        assert!(parse_print_settings(missing_host, "42", "1").is_err());

        let zero_port = PrintSettings {
            output: PrintOutput::NetworkPrinter,
            network_host: "192.168.1.50".to_owned(),
            network_port: 0,
            ..PrintSettings::default()
        };
        assert!(parse_print_settings(zero_port, "42", "1").is_err());
    }

    #[test]
    fn text_output_reports_requested_copies_without_claiming_a_printer_job() {
        let message = receipt_output_message("receipt.txt", 3, true);
        assert!(
            message.contains("3 copies requested")
                && message.contains("choose copies in the print dialog")
        );
        assert!(
            message.contains("No printer job submitted")
                && message.contains("automatically opened")
        );
        assert!(!receipt_output_message("receipt.txt", 1, false).contains("automatically"));
    }

    #[test]
    fn dashboard_money_keeps_paise_and_units_are_never_pack_estimates() {
        assert_eq!(dashboard_money(Money::from_paise(123_456)), "₹1234.56");
        assert_eq!(dashboard_money(Money::ZERO), "₹0.00");
        assert_eq!(dashboard_units(1234), "1234");
        assert_eq!(dashboard_units(0), "0");
        assert_eq!(
            dashboard_gst(Money::from_paise(101), Money::from_paise(102)),
            "₹2.03"
        );
    }

    #[test]
    fn payment_rows_preserve_real_zeroes_and_fixed_tender_order() {
        assert_eq!(
            dashboard_payment_rows(&PaymentSplit {
                cash: Money::from_paise(1201),
                upi: Money::from_paise(100),
                card: Money::ZERO,
                credit: Money::from_paise(250),
            }),
            vec![
                ("Cash", "₹12.01".into()),
                ("UPI", "₹1.00".into()),
                ("Card", "₹0.00".into()),
                ("Credit", "₹2.50".into())
            ]
        );
    }

    #[test]
    fn top_five_preserves_storage_order_names_units_and_paise() {
        let rows = (0..7)
            .map(|index| DashboardMedicine {
                name: format!("Medicine {index}"),
                units: 10 - index,
                amount: Money::from_paise(1001 - index),
            })
            .collect::<Vec<_>>();
        let rendered = dashboard_top_five(&rows);
        assert_eq!(rendered.len(), 5);
        assert_eq!(
            rendered[0],
            ("Medicine 0".into(), "10".into(), "₹10.01".into())
        );
        assert_eq!(
            rendered[4],
            ("Medicine 4".into(), "6".into(), "₹9.97".into())
        );
        assert!(dashboard_top_five(&[]).is_empty());
    }

    #[test]
    fn settings_form_parses_trimmed_numbers_and_optional_identity() {
        let settings = parse_print_settings(
            PrintSettings {
                pharmacy_name: "  Counter pharmacy  ".into(),
                address: " Address ".into(),
                gstin: Some("   ".into()),
                footer_terms: " Terms\nSecond line ".into(),
                show_gstin: false,
                show_patient: false,
                auto_print: true,
                ..PrintSettings::default()
            },
            " 58 ",
            " 3 ",
        )
        .unwrap();
        assert_eq!(settings.pharmacy_name, "Counter pharmacy");
        assert_eq!(settings.address, "Address");
        assert_eq!(settings.gstin, None);
        assert_eq!(settings.footer_terms, "Terms\nSecond line");
        assert_eq!((settings.paper_width_chars, settings.copies), (58, 3));
        assert!(!settings.show_gstin && !settings.show_patient && settings.auto_print);
    }

    #[test]
    fn settings_width_and_copies_reject_unknown_fractional_and_out_of_range_values() {
        for width in ["", "0", "31", "33", "80", "42.0", "-32", "65536"] {
            assert!(
                parse_print_settings(PrintSettings::default(), width, "1").is_err(),
                "{width}"
            );
        }
        for copies in ["", "0", "4", "-1", "1.5", "256"] {
            assert!(
                parse_print_settings(PrintSettings::default(), "42", copies).is_err(),
                "{copies}"
            );
        }
        for width in ["32", "42", "58"] {
            for copies in ["1", "2", "3"] {
                assert!(parse_print_settings(PrintSettings::default(), width, copies).is_ok());
            }
        }
    }

    #[test]
    fn settings_text_limits_are_checked_before_save_including_unicode() {
        let settings = PrintSettings {
            pharmacy_name: "அ".repeat(120),
            ..PrintSettings::default()
        };
        assert!(parse_print_settings(settings.clone(), "42", "1").is_ok());
        assert!(
            parse_print_settings(
                PrintSettings {
                    pharmacy_name: "அ".repeat(121),
                    ..settings
                },
                "42",
                "1"
            )
            .is_err()
        );
        for settings in [
            PrintSettings {
                address: "x".repeat(241),
                ..PrintSettings::default()
            },
            PrintSettings {
                gstin: Some("x".repeat(16)),
                ..PrintSettings::default()
            },
            PrintSettings {
                footer_terms: "x".repeat(501),
                ..PrintSettings::default()
            },
        ] {
            assert!(parse_print_settings(settings, "42", "1").is_err());
        }
    }

    #[test]
    fn sample_preview_reflows_and_visibility_changes_the_actual_receipt() {
        let receipt = sample_receipt();
        assert!(receipt.invoice_number.contains("SAMPLE"));
        assert!(receipt.customer.as_deref().unwrap().contains("Sample"));
        let wide = dzybills_domain::render_receipt_with_options(
            &receipt,
            &PrintSettings {
                paper_width_chars: 58,
                ..PrintSettings::default()
            },
        );
        let narrow = dzybills_domain::render_receipt_with_options(
            &receipt,
            &PrintSettings {
                paper_width_chars: 32,
                ..PrintSettings::default()
            },
        );
        assert_ne!(wide, narrow);
        assert!(narrow.lines().all(|line| line.chars().count() <= 32));
        assert!(
            wide.contains("Customer")
                && wide.contains("Doctor")
                && wide.contains("Batch")
                && wide.contains("CGST")
        );
        let hidden = dzybills_domain::render_receipt_with_options(
            &receipt,
            &PrintSettings {
                show_patient: false,
                show_doctor: false,
                show_batch_expiry: false,
                show_gstin: false,
                show_gst_breakup: false,
                footer_terms: "Sample terms".into(),
                ..PrintSettings::default()
            },
        );
        for label in ["Customer", "Doctor", "Batch", "GSTIN", "CGST", "SGST"] {
            assert!(!hidden.contains(label), "{label}");
        }
        assert!(hidden.contains("Sample terms"));
    }
}

/// Parses an exact percentage into the billing domain's basis points.
pub(super) fn billing_discount_bp(text: &str) -> Result<u16, String> {
    // The existing integer decimal parser scales by exactly 100, as basis points
    // require. Never convert a percentage through binary floating point.
    Money::parse_rupees(text)
        .ok()
        .filter(|amount| amount.paise() <= 10_000)
        .and_then(|amount| u16::try_from(amount.paise()).ok())
        .ok_or_else(|| {
            "Discount must be 0–100%, with at most two decimal places (e.g. 10.5).".to_owned()
        })
}

pub(super) fn billing_discount_label(basis_points: u16) -> String {
    Money::from_paise(i64::from(basis_points))
        .to_string()
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

pub(super) fn billing_mixed_label(value: Option<&str>) -> String {
    match value {
        None => "Mixed".to_owned(),
        Some(value) if value.trim().is_empty() => "-".to_owned(),
        Some(value) => value.to_owned(),
    }
}

pub(super) fn billing_money_label(value: Option<Money>) -> String {
    value.map_or_else(|| "Mixed".to_owned(), |amount| amount.to_string())
}

pub(super) fn billing_expiry_label(value: Option<&str>) -> String {
    value.map_or_else(
        || "Mixed".to_owned(),
        |date| {
            BusinessDate::parse(date)
                .map_or_else(|_| "-".to_owned(), BusinessDate::format_expiry_mm_yy)
        },
    )
}

pub(super) fn billing_schedule_label(code: &str) -> &'static str {
    match code {
        "general" => "Gen",
        "h" => "Sch H",
        "h1" => "Sch H1",
        "x" => "Sch X",
        _ => "-",
    }
}

/// Exact barcode takes priority; one name result needs no suggestion selection.
pub(super) fn billing_search_choice(
    query: &str,
    results: &[MedicineRecord],
    selected: Option<usize>,
) -> Option<usize> {
    results
        .iter()
        .position(|medicine| {
            medicine
                .barcodes
                .iter()
                .any(|barcode| barcode == query.trim())
        })
        .or_else(|| {
            if results.len() == 1 {
                Some(0)
            } else {
                selected.filter(|index| *index < results.len())
            }
        })
}

#[cfg(test)]
mod billing_tests {
    use super::*;

    #[test]
    fn percentages_preserve_hundredths_without_float_rounding() {
        for (input, expected) in [
            ("0", 0),
            ("10", 1000),
            ("10.5", 1050),
            ("0.01", 1),
            ("99.99", 9999),
            ("100.00", 10000),
            (" 10.50 ", 1050),
        ] {
            assert_eq!(billing_discount_bp(input).unwrap(), expected, "{input}");
        }
        assert_eq!(billing_discount_label(1050), "10.5");
        assert_eq!(billing_discount_label(10000), "100");
        assert_eq!(billing_discount_label(0), "0");
    }

    #[test]
    fn percentages_reject_out_of_range_and_inexact_inputs() {
        for input in [
            "",
            "-1",
            "100.01",
            "101",
            "10.001",
            "NaN",
            "1e1",
            ".5",
            "10.",
            "10%",
            "99999999999999999999999",
        ] {
            assert!(billing_discount_bp(input).is_err(), "{input}");
        }
    }

    #[test]
    fn expiry_formats_iso_without_inventing_a_mixed_batch_month() {
        assert_eq!(billing_expiry_label(Some("2028-02-29")), "02/28");
        assert_eq!(billing_expiry_label(Some("2999-12-31")), "12/99");
        assert_eq!(billing_expiry_label(None), "Mixed");
        assert_eq!(billing_expiry_label(Some("")), "-");
        assert_eq!(billing_expiry_label(Some("2027-02-29")), "-");
    }

    #[test]
    fn quote_labels_distinguish_mixed_missing_and_zero() {
        assert_eq!(billing_mixed_label(Some("LOT-12")), "LOT-12");
        assert_eq!(billing_mixed_label(None), "Mixed");
        assert_eq!(billing_mixed_label(Some("")), "-");
        assert_eq!(billing_money_label(None), "Mixed");
        assert_eq!(billing_money_label(Some(Money::ZERO)), "0.00");
        assert_eq!(billing_money_label(Some(Money::from_paise(1050))), "10.50");
    }

    #[test]
    fn billing_schedule_abbreviations_preserve_restricted_classes() {
        for (code, label) in [
            ("general", "Gen"),
            ("h", "Sch H"),
            ("h1", "Sch H1"),
            ("x", "Sch X"),
            ("unknown", "-"),
        ] {
            assert_eq!(billing_schedule_label(code), label);
        }
    }

    #[test]
    fn medicine_choice_labels_disambiguate_duplicate_masters() {
        let mut first = medicine("Paracetamol", "111111");
        first.manufacturer = Some("A Labs".to_owned());
        let mut second = first.clone();
        second.id = "second".to_owned();
        second.barcodes.clear();
        second.manufacturer = Some("B Labs".to_owned());
        let labels = super::medicine_choice_labels(&[first.clone(), second.clone()]);
        assert_eq!(labels[0], "Paracetamol · A Labs");
        assert_eq!(labels[1], "Paracetamol · B Labs");

        let third = MedicineRecord {
            id: "third".to_owned(),
            ..second
        };
        let labels = super::medicine_choice_labels(&[first, third.clone(), third]);
        assert_eq!(labels[0], "Paracetamol · A Labs");
        assert_eq!(labels[1], "Paracetamol · B Labs");
        assert_eq!(labels[2], "Paracetamol · B Labs · #2");
    }

    fn medicine(name: &str, barcode: &str) -> MedicineRecord {
        MedicineRecord {
            id: name.into(),
            name: name.into(),
            generic_name: None,
            manufacturer: None,
            strength: None,
            dosage_form: "Tablet".into(),
            schedule_code: "general".into(),
            hsn_code: "30049099".into(),
            gst_rate_percent: 12,
            units_per_strip: 10,
            strips_per_box: 10,
            reorder_level_units: 0,
            rack: None,
            bin: None,
            ptr_per_unit: None,
            barcodes: vec![barcode.into()],
            units_on_hand: 10,
            nearest_expiry: None,
            nearest_mrp: None,
        }
    }

    #[test]
    fn a_single_name_result_adds_and_empty_results_never_select() {
        assert_eq!(billing_search_choice("Para", &[], Some(0)), None);
        let results = [medicine("Paracetamol", "00123")];
        assert_eq!(billing_search_choice("Para", &results, None), Some(0));
    }

    #[test]
    fn exact_barcode_wins_and_multiple_names_require_a_valid_selection() {
        let results = [medicine("Para 500", "00123"), medicine("Para 650", "00456")];
        assert_eq!(billing_search_choice("00456", &results, Some(0)), Some(1));
        assert_eq!(billing_search_choice("Para", &results, None), None);
        assert_eq!(billing_search_choice("Para", &results, Some(1)), Some(1));
        assert_eq!(billing_search_choice("Para", &results, Some(2)), None);
        assert_eq!(billing_search_choice("123", &results, None), None);
    }
}

pub(super) fn parse_expiry_input(text: &str) -> Result<BusinessDate, String> {
    BusinessDate::parse_expiry(text).map_err(|_| {
        "Expiry (MM/YY) must be a valid month/year, e.g. 02/27. MM/YYYY, YYYY-MM and YYYY-MM-DD are also accepted (years 1900–2999).".to_owned()
    })
}

pub(super) fn expiry_label(text: &str) -> String {
    BusinessDate::parse_expiry(text)
        .map_or_else(|_| text.to_owned(), BusinessDate::format_expiry_mm_yy)
}

// Pure mobile presentation helpers. Lifecycle and queue ownership live in main.rs.
pub(super) fn mobile_invoice_default(hint: Option<&str>) -> String {
    let value = hint.unwrap_or_default().trim();
    if value.len() <= 200
        && value.bytes().any(|byte| byte.is_ascii_digit())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-/._".contains(&byte))
    {
        value.to_owned()
    } else {
        String::new()
    }
}

/// Editable local copy; original OCR suggestions are never rewritten in storage.
#[derive(Debug, Clone, Default)]
pub(super) struct MobileReviewLine {
    pub medicine_id: Option<String>,
    pub name: String,
    pub classification: String,
    pub raw_text: String,
    pub confidence: f64,
    pub source_needs_review: bool,
    pub quantity: String,
    pub cost: String,
    pub mrp: String,
    pub batch: String,
    pub expiry: String,
    pub reviewed: bool,
}

impl MobileReviewLine {
    pub fn from_evidence(line: &dzybills_storage::MobileBillDraftLine) -> Self {
        Self {
            medicine_id: line.medicine_id.clone(),
            name: line.name.clone(),
            raw_text: line.raw_text.clone(),
            confidence: line.confidence,
            source_needs_review: line.needs_review,
            quantity: line.qty.map(|value| value.to_string()).unwrap_or_default(),
            cost: line
                .unit_cost_paise
                .map(|value| Money::from_paise(value).to_string())
                .unwrap_or_default(),
            mrp: line
                .mrp_paise
                .map(|value| Money::from_paise(value).to_string())
                .unwrap_or_default(),
            batch: line.batch_number.clone().unwrap_or_default(),
            expiry: line
                .expiry_date
                .as_deref()
                .and_then(|date| BusinessDate::parse_expiry(date).ok())
                .map(BusinessDate::to_iso)
                .unwrap_or_default(),
            ..Self::default()
        }
    }

    pub fn set_expiry_input(&mut self, text: &str) {
        // Editing another field must not extend an existing exact-day expiry
        // just because the form shows only its month and year.
        if text.trim() != expiry_label(&self.expiry) {
            self.expiry = BusinessDate::parse_expiry(text)
                .map_or_else(|_| text.to_owned(), BusinessDate::to_iso);
        }
    }

    pub fn draft(&self) -> Result<PurchaseBillLineDraft, String> {
        let medicine = self
            .medicine_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or("Map this line to an active branch medicine.")?;
        purchase_line(
            medicine,
            &self.quantity,
            &self.batch,
            &self.expiry,
            &self.cost,
            &self.mrp,
            "0",
            false,
        )
    }

    pub fn issues(&self) -> String {
        let mut missing = Vec::new();
        if self
            .medicine_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
        {
            missing.push("medicine");
        }
        if self.quantity.trim().is_empty() {
            missing.push("quantity");
        }
        if self.cost.trim().is_empty() {
            missing.push("cost");
        }
        if self.mrp.trim().is_empty() {
            missing.push("MRP");
        }
        if self.batch.trim().is_empty() {
            missing.push("batch");
        }
        if self.expiry.trim().is_empty() {
            missing.push("expiry");
        }
        if !missing.is_empty() {
            return format!("Required: {}.", missing.join(", "));
        }
        self.draft().map_or_else(|error| error, |_| if self.reviewed { "Reviewed".to_owned() } else { "Confirm this line after comparing the evidence, master classification and dispensing units.".to_owned() })
    }
}

pub(super) fn mobile_review_total(
    lines: &[MobileReviewLine],
    require_review: bool,
) -> Result<Money, String> {
    if lines.is_empty() {
        return Err("Keep at least one medicine line.".to_owned());
    }
    let drafts = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            if require_review && !line.reviewed {
                return Err(format!("Confirm line {} as reviewed.", index + 1));
            }
            line.draft()
                .map_err(|error| format!("Line {}: {error}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    purchase_total(&drafts)
}

pub(super) fn mobile_review_error(error: &StorageError) -> String {
    match error {
        StorageError::DuplicatePurchaseInvoice => "This supplier invoice is already posted. No additional stock was received; the upload remains needs_review. Verify Purchasing history for the same supplier and exact invoice number. Correct a mistaken supplier/number, or discard this duplicate evidence with a reason. Do not change the invoice number merely to bypass the duplicate check.".to_owned(),
        _ => format!("{} The upload was not marked posted; review the form and retry only after checking purchase history if the result is uncertain.", purchase_error(error)),
    }
}

pub(super) fn mobile_posted_message(invoice: &str, bill_id: &str, acknowledged: bool) -> String {
    let posted = format!(
        "Purchase bill posted · supplier invoice {invoice} · bill ID {bill_id}. Stock received."
    );
    if acknowledged {
        format!("{posted} Upload marked posted.")
    } else {
        format!(
            "{posted} Attention: upload status is stale. Do not post again. Verify this supplier/invoice in Purchasing > Purchase bill history, then use Retry status only. After restarting, verify history and discard duplicate evidence with a reason; never receive it twice."
        )
    }
}

pub(super) fn mobile_discard_reason(reason: &str) -> Result<String, String> {
    let reason = reason.trim();
    if reason.is_empty() || reason.len() > 500 || reason.contains(char::is_control) {
        return Err(
            "Enter a discard reason of 1–500 bytes without line breaks or control characters."
                .to_owned(),
        );
    }
    Ok(reason.to_owned())
}

/// Checks the bridge's fixed generated path shape; canonical containment is checked by the worker.
pub(super) fn mobile_evidence_path_matches(
    root: &std::path::Path,
    upload_id: &str,
    page_no: i64,
    path: &std::path::Path,
) -> bool {
    upload_id.len() == 36
        && upload_id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
            }
        })
        && (1..=5).contains(&page_no)
        && root.is_absolute()
        && path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        && path == root.join(upload_id).join(format!("page-{page_no}.jpg"))
}

#[cfg(test)]
mod mobile_review_tests {
    use super::*;

    #[test]
    fn invoice_hint_defaults_reject_ocr_labels_controls_and_urls() {
        assert_eq!(mobile_invoice_default(Some(" INV/2026-41 ")), "INV/2026-41");
        for hint in ["Invoice", "unknown", "https://supplier/123", "INV\n12", ""] {
            assert_eq!(mobile_invoice_default(Some(hint)), "", "{hint:?}");
        }
        assert_eq!(mobile_invoice_default(None), "");
    }

    fn complete() -> MobileReviewLine {
        MobileReviewLine {
            medicine_id: Some("med-1".into()),
            quantity: "3".into(),
            cost: "1.25".into(),
            mrp: "2.10".into(),
            batch: "LOT/1".into(),
            expiry: "2027-02-28".into(),
            reviewed: true,
            ..MobileReviewLine::default()
        }
    }

    #[test]
    fn incomplete_evidence_keeps_unknowns_blank_and_blocks_post() {
        let line = MobileReviewLine::default();
        for field in ["medicine", "quantity", "cost", "MRP", "batch", "expiry"] {
            assert!(line.issues().contains(field));
        }
        assert!(mobile_review_total(&[line], true).is_err());
    }

    #[test]
    fn every_required_receipt_field_individually_blocks_a_reviewed_line() {
        let mut variants = vec![complete(); 6];
        variants[0].medicine_id = None;
        variants[1].quantity.clear();
        variants[2].cost.clear();
        variants[3].mrp.clear();
        variants[4].batch.clear();
        variants[5].expiry.clear();
        for line in variants {
            assert!(mobile_review_total(&[line], true).is_err());
        }
    }

    #[test]
    fn review_quantity_is_positive_whole_and_bounded_by_integer_storage() {
        for quantity in ["", "0", "-1", "1.5", "packs 2", "9223372036854775808"] {
            let mut line = complete();
            line.quantity = quantity.into();
            assert!(line.draft().is_err(), "{quantity}");
        }
        assert_eq!(complete().draft().unwrap().units, 3);
    }

    #[test]
    fn review_prices_require_explicit_cost_allow_zero_and_preserve_paise() {
        let mut line = complete();
        assert_eq!(line.draft().unwrap().unit_cost.paise(), 125);
        for cost in ["", "-1", "1.001", "NaN", "1e3"] {
            line.cost = cost.into();
            assert!(line.draft().is_err(), "{cost}");
        }
        line.cost = "0".into();
        assert_eq!(line.draft().unwrap().unit_cost, Money::ZERO);
        for mrp in ["", "0", "-1", "2.001"] {
            line.mrp = mrp.into();
            assert!(line.draft().is_err(), "{mrp}");
        }
    }

    #[test]
    fn review_expiry_accepts_pack_months_and_real_calendar_days_and_requires_batch() {
        let mut line = complete();
        for expiry in ["", "00/27", "13/2027", "2027-02-29", "2027-13-01"] {
            line.expiry = expiry.into();
            assert!(line.draft().is_err(), "{expiry}");
        }
        for (expiry, expected) in [
            ("02/27", "2027-02-28"),
            ("02/2027", "2027-02-28"),
            ("2027-02", "2027-02-28"),
            ("2028-02-29", "2028-02-29"),
            ("2027-02-14", "2027-02-14"),
        ] {
            line.expiry = expiry.into();
            assert_eq!(line.draft().unwrap().expiry.to_iso(), expected, "{expiry}");
        }
        line.batch.clear();
        assert!(line.draft().is_err());
    }

    #[test]
    fn all_lines_require_explicit_review_even_when_ocr_is_complete() {
        let mut line = complete();
        line.reviewed = false;
        assert_eq!(
            mobile_review_total(&[line.clone()], false).unwrap().paise(),
            375
        );
        assert!(mobile_review_total(&[line], true).is_err());
    }

    #[test]
    fn review_total_preserves_repeated_lines_and_checks_multiply_and_sum_overflow() {
        assert_eq!(
            mobile_review_total(&[complete(), complete()], true)
                .unwrap()
                .paise(),
            750
        );
        let mut line = complete();
        line.quantity = i64::MAX.to_string();
        assert!(mobile_review_total(&[line.clone()], false).is_err());
        line.quantity = "1".into();
        line.cost = Money::from_paise(i64::MAX).to_string();
        assert!(mobile_review_total(&[line.clone(), line], false).is_err());
        assert!(mobile_review_total(&[], true).is_err());
    }

    #[test]
    fn draft_defaults_never_invent_invoice_date_quantity_prices_or_batch() {
        let mut evidence = dzybills_storage::MobileBillDraftLine {
            id: "line".into(),
            line_no: 1,
            raw_text: "Uncertain product".into(),
            medicine_id: None,
            name: "Uncertain product".into(),
            qty: None,
            free_units: None,
            discount_bp: None,
            pack_units: None,
            qty_basis: None,
            gst_rate_percent: None,
            tax_basis: None,
            unit_cost_paise: Some(0),
            mrp_paise: None,
            batch_number: None,
            expiry_date: Some("02/20??".into()),
            confidence: 0.2,
            needs_review: true,
        };
        let line = MobileReviewLine::from_evidence(&evidence);
        assert_eq!(line.raw_text, evidence.raw_text);
        assert_eq!(line.cost, "0.00");
        assert!(
            line.quantity.is_empty()
                && line.mrp.is_empty()
                && line.expiry.is_empty()
                && line.batch.is_empty()
        );
        assert!(!line.reviewed && line.medicine_id.is_none());
        for (input, expected) in [
            ("02/27", "2027-02-28"),
            ("02/2027", "2027-02-28"),
            ("2027-02", "2027-02-28"),
            ("2027-02-14", "2027-02-14"),
        ] {
            evidence.expiry_date = Some(input.into());
            let line = MobileReviewLine::from_evidence(&evidence);
            assert_eq!(line.expiry, expected);
            assert_eq!(evidence.expiry_date.as_deref(), Some(input));
            assert!(!line.reviewed);
        }
    }

    #[test]
    fn mobile_expiry_display_and_unrelated_edits_preserve_an_existing_exact_day() {
        let mut line = complete();
        line.expiry = "2027-02-14".into();
        assert_eq!(expiry_label(&line.expiry), "02/27");
        line.quantity = "4".into();
        line.set_expiry_input("02/27");
        assert_eq!(line.draft().unwrap().expiry.to_iso(), "2027-02-14");
        line.set_expiry_input("04/27");
        assert_eq!(line.expiry, "2027-04-30");
        assert_eq!(line.draft().unwrap().expiry.to_iso(), "2027-04-30");
        line.set_expiry_input("13/27");
        assert!(line.issues().contains("MM/YY"));
        line.set_expiry_input("");
        assert!(line.issues().contains("expiry"));
    }

    #[test]
    fn duplicate_and_prepost_errors_do_not_claim_the_upload_posted() {
        let duplicate = mobile_review_error(&StorageError::DuplicatePurchaseInvoice);
        assert!(
            duplicate.contains("No additional stock") && duplicate.contains("remains needs_review")
        );
        for error in [
            StorageError::Forbidden,
            StorageError::SupplierNotFound,
            StorageError::MedicineNotFound,
        ] {
            assert!(mobile_review_error(&error).contains("not marked posted"));
        }
    }

    #[test]
    fn stale_acknowledgement_message_identifies_actual_bill_and_prevents_repost() {
        let message = mobile_posted_message("INV/42", "bill-123", false);
        for text in [
            "INV/42",
            "bill-123",
            "Do not post again",
            "Purchasing",
            "Retry status only",
        ] {
            assert!(message.contains(text));
        }
        assert!(mobile_posted_message("INV/42", "bill-123", true).contains("Upload marked posted"));
    }

    #[test]
    fn discard_requires_a_bounded_reason_without_controls() {
        for reason in ["", "  ", "bad\nreason", &"x".repeat(501)] {
            assert!(mobile_discard_reason(reason).is_err());
        }
        assert_eq!(
            mobile_discard_reason(" Duplicate capture ").unwrap(),
            "Duplicate capture"
        );
    }

    #[test]
    fn evidence_paths_must_use_the_exact_generated_upload_and_page() {
        let root = std::env::temp_dir().join("mobile").join("bills");
        let id = "1b23cd45-6789-4abc-8def-0123456789ab";
        assert!(mobile_evidence_path_matches(
            &root,
            id,
            1,
            &root.join(id).join("page-1.jpg")
        ));
        assert!(!mobile_evidence_path_matches(
            &root,
            "../unsafe",
            1,
            &root.join("page-1.jpg")
        ));
        assert!(!mobile_evidence_path_matches(
            &root,
            id,
            6,
            &root.join(id).join("page-6.jpg")
        ));
        assert!(!mobile_evidence_path_matches(
            &root,
            id,
            1,
            &root.join(id).join("../page-1.jpg")
        ));
        assert!(!mobile_evidence_path_matches(
            &root,
            id,
            1,
            &root.join(id).join("private.txt")
        ));
        assert!(!mobile_evidence_path_matches(
            &root,
            id,
            1,
            std::path::Path::new("page-1.jpg")
        ));
        assert!(!mobile_evidence_path_matches(
            &root,
            id,
            1,
            std::path::Path::new(r"\\remote\share\page-1.jpg")
        ));
    }
}

pub(super) fn normalize_lan_url(input: &str, port: u16) -> Result<String, String> {
    lan_endpoint(input, port).map(|endpoint| format!("https://{endpoint}"))
}

pub(super) fn lan_endpoint(input: &str, port: u16) -> Result<std::net::SocketAddrV4, String> {
    let invalid = || {
        "Use this desktop's private LAN IPv4 address, optionally https://<IPv4>:<port>, without a path, credentials, query or fragment. The port must match the listener.".to_owned()
    };
    if port == 0 {
        return Err(invalid());
    }
    let input = input.trim();
    let authority = input.strip_prefix("https://").unwrap_or(input);
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, advertised_port) = if let Some((host, value)) = authority.split_once(':') {
        (host, value.parse::<u16>().map_err(|_| invalid())?)
    } else {
        (authority, port)
    };
    let address = host.parse::<std::net::Ipv4Addr>().map_err(|_| invalid())?;
    if !address.is_private() || advertised_port != port {
        return Err(invalid());
    }
    Ok(std::net::SocketAddrV4::new(address, port))
}

pub(super) fn mobile_expiry_label(expires_at: i64, now: i64) -> String {
    let remaining = expires_at.saturating_sub(now);
    if remaining <= 0 {
        "Expired · create a new pairing code".to_owned()
    } else {
        format!("Expires in {}:{:02}", remaining / 60, remaining % 60)
    }
}

pub(super) fn mobile_pairing_payload(
    pairing: &dzybills_bridge::PairingToken,
    base_url: &str,
) -> Result<String, String> {
    pairing
        .qr_payload(base_url)
        .map_err(|error| error.to_string())
}

pub(super) fn mobile_timestamp(timestamp: Option<i64>) -> String {
    match timestamp {
        None => "Never".to_owned(),
        Some(value) => chrono::DateTime::from_timestamp(value, 0).map_or_else(
            || "Unknown time".to_owned(),
            |time| time.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        ),
    }
}

pub(super) fn mobile_cart_detail(row: &dzybills_storage::MobileCartAddition) -> String {
    format!(
        "{} · {} units · Device {} · {}",
        row.barcode,
        row.qty,
        row.device_id,
        mobile_timestamp(Some(row.created_at))
    )
}

pub(super) fn mobile_qr_modules(payload: &str) -> Result<(i32, Vec<(i32, i32)>), String> {
    let code = qrcode::QrCode::new(payload.as_bytes())
        .map_err(|error| format!("Could not encode pairing QR: {error}"))?;
    let width = code.width();
    let size = i32::try_from(width + 8).map_err(|error| error.to_string())?;
    let mut dark = Vec::new();
    for row in 0..width {
        for column in 0..width {
            if code[(column, row)] == qrcode::Color::Dark {
                dark.push((
                    i32::try_from(column + 4).map_err(|error| error.to_string())?,
                    i32::try_from(row + 4).map_err(|error| error.to_string())?,
                ));
            }
        }
    }
    Ok((size, dark))
}

#[cfg(test)]
mod mobile_tests {
    use super::*;

    #[test]
    fn lan_url_normalizes_private_ipv4_and_matches_the_listener_port() {
        for value in [" 192.168.1.12 ", "https://192.168.1.12:7345/"] {
            assert_eq!(
                normalize_lan_url(value, 7345).unwrap(),
                "https://192.168.1.12:7345"
            );
        }
        assert_eq!(
            normalize_lan_url("10.2.0.8:8000", 8000).unwrap(),
            "https://10.2.0.8:8000"
        );
        assert_eq!(
            normalize_lan_url("172.16.0.9", 7345).unwrap(),
            "https://172.16.0.9:7345"
        );
    }

    #[test]
    fn lan_url_rejects_public_local_or_ambiguous_destinations() {
        for value in [
            "",
            "localhost",
            "127.0.0.1",
            "0.0.0.0",
            "8.8.8.8",
            "169.254.1.2",
            "172.32.0.1",
            "192.168.1.12:8000",
            "http://192.168.1.12",
            "https://user@192.168.1.12",
            "192.168.1.12/path",
            "192.168.1.12?x=1",
            "192.168.1.12#x",
            "[::1]",
            "192.168.1.12//",
        ] {
            assert!(normalize_lan_url(value, 7345).is_err(), "accepted {value}");
        }
        assert!(normalize_lan_url("192.168.1.12", 0).is_err());
    }

    #[test]
    fn pairing_display_preserves_the_bridge_contract_and_url_encoding() {
        let pairing = dzybills_bridge::PairingToken {
            tls_pin: "A".repeat(43),
            token: "one+time/token".to_owned(),
            expires_at: 500,
        };
        assert_eq!(
            mobile_pairing_payload(&pairing, "https://192.168.1.12:7345").unwrap(),
            format!(
                "dzybills://pair?v=2&url=https%3A%2F%2F192.168.1.12%3A7345&token=one%2Btime%2Ftoken.{}",
                pairing.tls_pin
            )
        );
        assert!(mobile_pairing_payload(&pairing, "http://192.168.1.12:7345").is_err());
    }

    #[test]
    fn pairing_countdown_expires_at_the_boundary_without_underflow() {
        assert_eq!(mobile_expiry_label(1000, 701), "Expires in 4:59");
        assert_eq!(mobile_expiry_label(1000, 999), "Expires in 0:01");
        assert!(mobile_expiry_label(1000, 1000).starts_with("Expired"));
        assert!(mobile_expiry_label(i64::MIN, i64::MAX).starts_with("Expired"));
    }

    #[test]
    fn mobile_times_are_explicit_utc_and_missing_times_are_not_invented() {
        assert_eq!(mobile_timestamp(Some(0)), "1970-01-01 00:00:00 UTC");
        assert_eq!(mobile_timestamp(None), "Never");
        assert_eq!(mobile_timestamp(Some(i64::MAX)), "Unknown time");
    }

    #[test]
    fn cart_queue_keeps_leading_zero_barcode_units_device_and_time() {
        let row = dzybills_storage::MobileCartAddition {
            id: "queue-1".to_owned(),
            device_id: "phone-7".to_owned(),
            barcode: "00123456".to_owned(),
            medicine_id: "m-1".to_owned(),
            medicine_name: "Paracetamol".to_owned(),
            qty: 3,
            terminal_id: "t-1".to_owned(),
            created_at: 0,
        };
        assert_eq!(
            mobile_cart_detail(&row),
            "00123456 · 3 units · Device phone-7 · 1970-01-01 00:00:00 UTC"
        );
    }

    #[test]
    fn native_qr_has_a_four_module_quiet_zone_and_finder_pattern() {
        let (size, modules) = mobile_qr_modules("test").unwrap();
        assert_eq!(size, 29);
        assert!(
            modules
                .iter()
                .all(|(x, y)| *x >= 4 && *y >= 4 && *x < 25 && *y < 25)
        );
        assert!(modules.contains(&(4, 4)));
        assert!(!modules.contains(&(5, 5)));
        assert!(modules.contains(&(6, 6)));
    }
}

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::Duration,
};

use dzybills_domain::{
    BusinessDate, CashBalance, DrugSchedule, ImportedPurchaseLine, MedicineDraft, Money,
    PackConfiguration, PurchaseBillDraft, PurchaseBillLineDraft, PurchaseImport, UiLanguage,
    cash_balance, parse_purchase_records, parse_purchase_text,
};
use dzybills_storage::{
    CatalogMedicine, CatalogStatus, Database, MedicineRecord, PurchaseBillRecord, SeedReport,
    StorageError, SupplierRecord,
};
use slint::{ComponentHandle, ModelRc, VecModel};
use tokio::runtime::Runtime;

use crate::{CatalogRowView, MainWindow, PurchaseBillView, PurchaseReceiptView};

/// Keep this timer alive until the window closes; it performs no DB/network work.
pub(super) fn install(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
) -> slint::Timer {
    match runtime.block_on(database.ui_language()) {
        Ok(language) => window.set_tamil(language == UiLanguage::Tamil),
        Err(error) => {
            window.set_error_message(format!("Could not load UI language: {error}").into())
        }
    }
    let weak = window.as_weak();
    let db = Arc::clone(database);
    let rt = Arc::clone(runtime);
    window.on_set_language(move |tamil| {
        let Some(window) = weak.upgrade() else { return };
        let language = if tamil {
            UiLanguage::Tamil
        } else {
            UiLanguage::English
        };
        match rt.block_on(db.set_ui_language(language)) {
            Ok(()) => window.set_tamil(tamil),
            Err(_) => window.set_error_message("Could not save language. Please try again.".into()),
        }
    });

    let weak = window.as_weak();
    window.on_calculate_change(move |text| {
        let Some(window) = weak.upgrade() else { return };
        update_cash_change(&window, &text);
    });

    update_counter_clock(window);
    let weak = window.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(3),
        move || {
            if let Some(window) = weak.upgrade() {
                update_counter_clock(&window);
            }
        },
    );
    timer
}

fn update_counter_clock(window: &MainWindow) {
    let india_time = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        + chrono::Duration::minutes(330);
    window.set_clock_label(
        india_time
            .format("%d %b %Y  %H:%M:%S IST")
            .to_string()
            .into(),
    );
}

fn update_cash_change(window: &MainWindow, text: &str) {
    if text.trim().is_empty() {
        window.set_cash_change("Enter cash received to calculate change.".into());
        window.set_cash_warning(false);
        return;
    }
    let total_text = window.get_bill_total();
    let result = Money::parse_rupees(total_text.trim_start_matches('₹'))
        .and_then(|total| cash_balance(total, text));
    let (label, warning) = match result {
        Ok(CashBalance::Change(amount)) => (format!("Change due · ₹{amount}"), false),
        Ok(CashBalance::Shortfall(amount)) => (format!("Still due · ₹{amount}"), true),
        Err(_) => ("Enter cash as rupees, e.g. 200.00".to_owned(), true),
    };
    window.set_cash_change(label.into());
    window.set_cash_warning(warning);
}

// Purchase entry helpers keep validation and reference defaults independent of Slint.
fn purchase_gst_rate(text: &str) -> Option<u8> {
    match text.trim() {
        "0" => Some(0),
        "5" => Some(5),
        "12" => Some(12),
        "18" => Some(18),
        _ => None,
    }
}

fn purchase_preview(units: &str, cost: &str, rate: &str) -> Option<Money> {
    let units = crate::parse_count(units, "Quantity").ok()?;
    let cost = Money::parse_rupees(cost.trim()).ok()?;
    if units <= 0 || cost.is_negative() {
        return None;
    }
    let subtotal = i128::from(units.checked_mul(cost.paise())?);
    let tax = (subtotal * i128::from(purchase_gst_rate(rate)?) + 50) / 100;
    i64::try_from(subtotal + tax).ok().map(Money::from_paise)
}

fn purchase_line(
    medicine_id: &str,
    units: &str,
    batch: &str,
    expiry: &str,
    cost: &str,
    mrp: &str,
    gst_rate: &str,
    inter_state: bool,
) -> Result<PurchaseBillLineDraft, String> {
    if cost.trim().is_empty() {
        return Err("Landed unit cost is required; enter 0 for free stock.".to_owned());
    }
    let gst_rate_percent = purchase_gst_rate(gst_rate)
        .ok_or_else(|| "Purchase GST rate must be 0, 5, 12, or 18.".to_owned())?;
    let line = PurchaseBillLineDraft {
        medicine_id: medicine_id.to_owned(),
        units: crate::parse_count(units, "Quantity")?,
        free_units: 0,
        batch_number: batch.trim().to_owned(),
        expiry: parse_expiry_input(expiry)?,
        unit_cost: Money::parse_rupees(cost.trim()).map_err(|error| error.to_string())?,
        mrp: Money::parse_rupees(mrp.trim()).map_err(|error| error.to_string())?,
        gst_rate_percent,
        inter_state,
    };
    line.line_total().map_err(|error| error.to_string())?;
    Ok(line)
}

fn purchase_total(lines: &[PurchaseBillLineDraft]) -> Result<Money, String> {
    if lines.len() > 1000 {
        return Err("A purchase bill supports at most 1000 lines.".to_owned());
    }
    lines.iter().try_fold(Money::ZERO, |total, line| {
        let amount = line
            .line_total()
            .map_err(|error| error.to_string())?
            .paise()
            .checked_add(line.tax().map_err(|error| error.to_string())?.paise())
            .ok_or_else(|| "Purchase bill total is too large.".to_owned())?;
        total
            .paise()
            .checked_add(amount)
            .map(Money::from_paise)
            .ok_or_else(|| "Purchase bill total is too large.".to_owned())
    })
}

fn catalog_defaults(row: &CatalogMedicine) -> MedicineDraft {
    MedicineDraft {
        name: row.name.clone(),
        generic_name: crate::optional_text(&row.composition),
        manufacturer: crate::optional_text(&row.manufacturer),
        strength: None,
        dosage_form: String::new(),
        schedule: DrugSchedule::General,
        hsn_code: "3004".to_owned(),
        gst_rate_percent: 12,
        pack: PackConfiguration {
            units_per_strip: 1,
            strips_per_box: 1,
        },
        reorder_level_units: 0,
        barcode: None,
    }
}

fn purchase_error(error: &StorageError) -> String {
    match error {
        StorageError::DuplicatePurchaseInvoice => "This supplier invoice is already posted. Check the supplier and invoice number; no additional stock was received.".to_owned(),
        StorageError::Forbidden => "Your role does not allow purchasing.".to_owned(),
        StorageError::SupplierNotFound => "Choose a supplier in the active branch.".to_owned(),
        StorageError::MedicineNotFound => "A medicine is no longer active in this branch. Review the bill lines.".to_owned(),
        _ => error.to_string(),
    }
}

#[derive(Clone)]
struct PurchaseLineState {
    name: String,
    draft: PurchaseBillLineDraft,
}

#[derive(Default)]
struct PurchaseState {
    epoch: u64,
    query_revision: u64,
    search_running: bool,
    search_queued: bool,
    history_refresh_queued: bool,
    catalogue: Vec<CatalogMedicine>,
    pending: Option<CatalogMedicine>,
    selected: Option<(String, String)>,
    lines: Vec<PurchaseLineState>,
}

#[derive(Clone, Copy)]
enum PurchaseJob {
    Status,
    Seed,
    Search(u64),
    Resolve,
    Create,
    Post,
    History,
    Inventory,
    Import,
}

enum PurchaseReply {
    Status(CatalogStatus),
    Progress(SeedReport),
    Search(Vec<CatalogMedicine>),
    Medicines(Vec<MedicineRecord>),
    Created(String, String),
    Posted(PurchaseBillRecord),
    History(Vec<PurchaseBillRecord>),
    Imported(PurchaseImportOutcome),
}

struct PurchaseMessage {
    epoch: u64,
    job: PurchaseJob,
    result: Result<PurchaseReply, String>,
}

#[derive(Clone)]
struct PurchaseEmitter {
    window: slint::Weak<MainWindow>,
    sender: mpsc::Sender<PurchaseMessage>,
    epoch: u64,
    job: PurchaseJob,
}

impl PurchaseEmitter {
    fn emit(&self, result: Result<PurchaseReply, String>) {
        if self
            .sender
            .send(PurchaseMessage {
                epoch: self.epoch,
                job: self.job,
                result,
            })
            .is_ok()
            && self
                .window
                .upgrade_in_event_loop(|window| window.invoke_drain_purchase_worker())
                .is_err()
        {
            eprintln!("purchase worker finished after the desktop closed");
        }
    }
}

/// Joins owned database workers at shutdown; finished threads are reaped before reuse.
pub(super) struct PurchasingUiWorker {
    threads: Rc<RefCell<Vec<JoinHandle<()>>>>,
    debounce: Rc<slint::Timer>,
}

impl Drop for PurchasingUiWorker {
    fn drop(&mut self) {
        self.debounce.stop();
        for thread in self.threads.borrow_mut().drain(..) {
            if thread.join().is_err() {
                eprintln!("purchase worker failed during shutdown");
            }
        }
    }
}

#[derive(Clone)]
struct PurchasingUi {
    window: slint::Weak<MainWindow>,
    database: Arc<Database>,
    runtime: Arc<Runtime>,
    session_user: Rc<RefCell<Option<String>>>,
    medicines: Rc<RefCell<Vec<MedicineRecord>>>,
    suppliers: Rc<RefCell<Vec<SupplierRecord>>>,
    state: Rc<RefCell<PurchaseState>>,
    // Reference data is process-wide; branch/form resets must not restart its worker.
    catalog_started: Rc<Cell<bool>>,
    sender: mpsc::Sender<PurchaseMessage>,
    threads: Rc<RefCell<Vec<JoinHandle<()>>>>,
    debounce: Rc<slint::Timer>,
}

/// Installs Purchasing and the session-start catalogue worker; no import runs on the UI thread.
pub(super) fn install_purchasing(
    window: &MainWindow,
    database: &Arc<Database>,
    runtime: &Arc<Runtime>,
    session_user: &Rc<RefCell<Option<String>>>,
    medicines: &Rc<RefCell<Vec<MedicineRecord>>>,
    suppliers: &Rc<RefCell<Vec<SupplierRecord>>>,
) -> PurchasingUiWorker {
    let (sender, receiver) = mpsc::channel();
    let ui = PurchasingUi {
        window: window.as_weak(),
        database: Arc::clone(database),
        runtime: Arc::clone(runtime),
        session_user: Rc::clone(session_user),
        medicines: Rc::clone(medicines),
        suppliers: Rc::clone(suppliers),
        state: Rc::new(RefCell::new(PurchaseState::default())),
        catalog_started: Rc::new(Cell::new(false)),
        sender,
        threads: Rc::new(RefCell::new(Vec::new())),
        debounce: Rc::new(slint::Timer::default()),
    };
    let callback = ui.clone();
    window.on_drain_purchase_worker(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        for message in receiver.try_iter() {
            callback.handle(&window, message);
        }
    });
    let callback = ui.clone();
    window.on_open_purchasing(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none() {
            return;
        }
        window.invoke_refresh_purchase_history();
    });
    let callback = ui.clone();
    window.on_prepare_catalog(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !window.get_authenticated()
            || callback.session_user.borrow().is_none()
            || callback.catalog_started.replace(true)
        {
            return;
        }
        callback.check_catalog(&window);
    });
    let callback = ui.clone();
    window.on_check_catalog(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_some() {
            callback.check_catalog(&window);
        }
    });
    let callback = ui.clone();
    window.on_load_catalog(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none()
            || window.get_catalog_seeding()
            || window.get_catalog_checking()
            || window.get_catalog_ready()
        {
            return;
        }
        callback.seed_catalog(&window);
    });
    let callback = ui.clone();
    window.on_search_catalog(move |_| {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none() || window.get_purchase_busy() {
            return;
        }
        {
            let mut state = callback.state.borrow_mut();
            state.query_revision = state.query_revision.wrapping_add(1);
            state.catalogue.clear();
            state.search_queued = false;
        }
        window.set_catalog_results(ModelRc::default());
        callback.debounce.stop();
        if window.get_catalog_query().trim().is_empty() {
            window.set_catalog_searching(false);
            window
                .set_catalog_search_message("Search by name, composition or manufacturer.".into());
            return;
        }
        window.set_catalog_searching(true);
        let weak = callback.window.clone();
        callback.debounce.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(300),
            move || {
                if let Some(window) = weak.upgrade() {
                    window.invoke_run_catalog_search();
                }
            },
        );
    });
    let callback = ui.clone();
    window.on_run_catalog_search(move || callback.search());
    let callback = ui.clone();
    window.on_select_catalog(move |index| callback.select(index));
    let callback = ui.clone();
    window.on_use_purchase_medicine(move |index| {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none()
            || window.get_purchase_busy()
            || !window.get_purchase_create()
        {
            return;
        }
        let record = usize::try_from(index)
            .ok()
            .and_then(|index| callback.medicines.borrow().get(index).cloned());
        if let Some(record) = record {
            callback.attach(&window, &record);
        }
    });
    let callback = ui.clone();
    window.on_confirm_purchase_medicine(move || callback.create_medicine());
    let callback = ui.clone();
    window.on_cancel_purchase_selection(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if !window.get_purchase_busy() {
            callback.cancel_selection(&window);
        }
    });
    window.on_preview_purchase_line(|units, cost, rate| {
        purchase_preview(&units, &cost, &rate)
            .map_or_else(|| "—".to_owned(), crate::money_text)
            .into()
    });
    let callback = ui.clone();
    window.on_add_purchase_line(move || callback.add_line());
    let callback = ui.clone();
    window.on_remove_purchase_line(move |index| {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none() || window.get_purchase_busy() {
            return;
        }
        if let Ok(index) = usize::try_from(index) {
            let mut state = callback.state.borrow_mut();
            if index < state.lines.len() {
                state.lines.remove(index);
            }
        }
        callback.apply_lines(&window);
        window.set_purchase_success("".into());
    });
    let callback = ui.clone();
    window.on_post_purchase_bill(move || callback.post());
    let callback = ui.clone();
    window.on_import_purchase_file(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none() || window.get_purchase_busy() {
            return;
        }
        callback.import_file(&window);
    });
    let callback = ui.clone();
    window.on_clear_purchase_bill(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_some() && !window.get_purchase_busy() {
            callback.clear_form(&window);
        }
    });
    let callback = ui.clone();
    window.on_refresh_purchase_history(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        if callback.actor(&window).is_none() {
            return;
        }
        if window.get_purchase_history_loading() {
            callback.state.borrow_mut().history_refresh_queued = true;
            return;
        }
        window.set_purchase_history_loading(true);
        window.set_purchase_history_error("".into());
        callback.spawn(PurchaseJob::History, |db, rt, _| {
            rt.block_on(db.purchase_bills(50))
                .map(PurchaseReply::History)
                .map_err(|error| error.to_string())
        });
    });
    let callback = ui.clone();
    window.on_reset_purchasing(move || {
        let Some(window) = callback.window.upgrade() else {
            return;
        };
        {
            let mut state = callback.state.borrow_mut();
            let epoch = state.epoch.wrapping_add(1);
            *state = PurchaseState {
                epoch,
                ..PurchaseState::default()
            };
        }
        callback.clear_form(&window);
        window.set_purchase_bills(ModelRc::default());
        window.set_purchase_history_loaded(false);
        window.set_purchase_history_loading(false);
        window.set_purchase_history_error("".into());
        window.set_purchase_history_expanded(-1);
    });
    PurchasingUiWorker {
        threads: ui.threads,
        debounce: ui.debounce,
    }
}

impl PurchasingUi {
    fn check_catalog(&self, window: &MainWindow) {
        if window.get_catalog_checking()
            || window.get_catalog_seeding()
            || window.get_catalog_ready()
        {
            return;
        }
        window.set_catalog_checking(true);
        window.set_catalog_error("".into());
        self.spawn(PurchaseJob::Status, |db, rt, _| {
            rt.block_on(db.catalog_status())
                .map(PurchaseReply::Status)
                .map_err(|error| error.to_string())
        });
    }

    fn seed_catalog(&self, window: &MainWindow) {
        if !window.get_authenticated()
            || self.session_user.borrow().is_none()
            || window.get_catalog_seeding()
            || window.get_catalog_checking()
            || window.get_catalog_ready()
        {
            return;
        }
        window.set_catalog_seeding(true);
        window.set_catalog_error("".into());
        window.set_catalog_progress("Working · starting catalogue import…".into());
        self.spawn(PurchaseJob::Seed, |db, rt, emitter| {
            let progress = emitter.clone();
            rt.block_on(db.seed_medicine_catalog_with_progress(move |report| {
                progress.emit(Ok(PurchaseReply::Progress(report)))
            }))
            .map_err(|error| error.to_string())?;
            rt.block_on(db.catalog_status())
                .map(PurchaseReply::Status)
                .map_err(|error| error.to_string())
        });
    }

    fn actor(&self, window: &MainWindow) -> Option<String> {
        if !window.get_authenticated() || !window.get_can_purchase() {
            window.set_purchase_error("Your role does not allow purchasing.".into());
            return None;
        }
        let actor = self.session_user.borrow().clone();
        if actor.is_none() {
            window.set_purchase_error("Sign in before purchasing.".into());
        }
        actor
    }

    fn spawn(
        &self,
        job: PurchaseJob,
        work: impl FnOnce(&Database, &Runtime, &PurchaseEmitter) -> Result<PurchaseReply, String>
        + Send
        + 'static,
    ) {
        let emitter = PurchaseEmitter {
            window: self.window.clone(),
            sender: self.sender.clone(),
            epoch: self.state.borrow().epoch,
            job,
        };
        let fallback = emitter.clone();
        let db = Arc::clone(&self.database);
        let rt = Arc::clone(&self.runtime);
        // Only join threads which are already finished, never block an event callback.
        let mut threads = self.threads.borrow_mut();
        let mut index = 0;
        while index < threads.len() {
            if threads[index].is_finished() {
                if threads.swap_remove(index).join().is_err() {
                    eprintln!("purchase worker failed");
                }
            } else {
                index += 1;
            }
        }
        match std::thread::Builder::new()
            .name("dzybills-purchasing".to_owned())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    work(&db, &rt, &emitter)
                }))
                .unwrap_or_else(|_| {
                    Err("Purchase worker failed. Review history before retrying a post.".to_owned())
                });
                emitter.emit(result);
            }) {
            Ok(thread) => threads.push(thread),
            Err(error) => fallback.emit(Err(format!("Could not start purchase worker: {error}"))),
        }
    }

    fn search(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(actor) = self.actor(&window) else {
            return;
        };
        let query = window.get_catalog_query().trim().to_owned();
        if query.is_empty()
            || !window.get_catalog_ready()
            || window.get_purchase_selected()
            || window.get_purchase_create()
        {
            return;
        }
        let revision = {
            let mut state = self.state.borrow_mut();
            if state.search_running {
                state.search_queued = true;
                return;
            }
            state.search_running = true;
            state.search_queued = false;
            state.query_revision
        };
        window.set_catalog_searching(true);
        self.spawn(PurchaseJob::Search(revision), move |db, rt, _| {
            rt.block_on(db.search_medicine_catalog(&query, 25, Some(&actor)))
                .map(PurchaseReply::Search)
                .map_err(|error| error.to_string())
        });
    }

    fn select(&self, index: i32) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.actor(&window).is_none()
            || window.get_purchase_busy()
            || window.get_purchase_create()
            || window.get_purchase_selected()
        {
            return;
        }
        let row = usize::try_from(index)
            .ok()
            .and_then(|index| self.state.borrow().catalogue.get(index).cloned());
        let Some(row) = row else { return };
        self.debounce.stop();
        self.cancel_selection(&window);
        let defaults = catalog_defaults(&row);
        window.set_purchase_create_name(defaults.name.into());
        window.set_purchase_create_composition(defaults.generic_name.unwrap_or_default().into());
        window.set_purchase_create_manufacturer(defaults.manufacturer.unwrap_or_default().into());
        window.set_purchase_create_pack(row.pack.clone().into());
        window.set_purchase_create_form("".into());
        window.set_purchase_create_gst(defaults.gst_rate_percent.to_string().into());
        window.set_purchase_create_hsn(defaults.hsn_code.into());
        window.set_purchase_create_schedule(0);
        window.set_purchase_create_units(defaults.pack.units_per_strip.to_string().into());
        window.set_purchase_create_strips(defaults.pack.strips_per_box.to_string().into());
        window.set_purchase_create_confirmed(false);
        window.set_purchase_mrp(Money::from_paise(row.mrp_paise).to_string().into());
        self.state.borrow_mut().pending = Some(row);
        window.set_purchase_error("".into());
        window.set_purchase_success("".into());
        window.set_purchase_busy(true);
        self.spawn(PurchaseJob::Resolve, |db, rt, _| {
            rt.block_on(db.medicines())
                .map(PurchaseReply::Medicines)
                .map_err(|error| error.to_string())
        });
    }

    fn attach(&self, window: &MainWindow, record: &MedicineRecord) {
        self.state.borrow_mut().selected = Some((record.id.clone(), record.name.clone()));
        window.set_purchase_selected_name(record.name.clone().into());
        window.set_purchase_selected_detail(format!("Branch master · GST {}% · HSN {} · {} · {} units/strip × {} strips/box. Confirm this is the selected product.", record.gst_rate_percent, record.hsn_code, crate::schedule_label(&record.schedule_code), record.units_per_strip, record.strips_per_box).into());
        window.set_purchase_create(false);
        window.set_purchase_selected(true);
        window.set_purchase_error("".into());
    }

    fn create_medicine(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.actor(&window).is_none()
            || window.get_purchase_busy()
            || !window.get_purchase_create()
        {
            return;
        }
        if !window.get_purchase_create_confirmed() {
            window.set_purchase_error(
                "Confirm GST, HSN, drug schedule and dispensing-unit conversion first.".into(),
            );
            return;
        }
        let attempt = (|| -> Result<MedicineDraft, String> {
            let draft = MedicineDraft {
                name: window.get_purchase_create_name().to_string(),
                generic_name: crate::optional_text(&window.get_purchase_create_composition()),
                manufacturer: crate::optional_text(&window.get_purchase_create_manufacturer()),
                strength: None,
                dosage_form: window.get_purchase_create_form().to_string(),
                schedule: crate::schedule_from_index(window.get_purchase_create_schedule()),
                hsn_code: window.get_purchase_create_hsn().to_string(),
                gst_rate_percent: crate::parse_gst_percent(&window.get_purchase_create_gst())?,
                pack: PackConfiguration {
                    units_per_strip: crate::parse_count(
                        &window.get_purchase_create_units(),
                        "Units per strip",
                    )?,
                    strips_per_box: crate::parse_count(
                        &window.get_purchase_create_strips(),
                        "Strips per box",
                    )?,
                },
                reorder_level_units: 0,
                barcode: None,
            };
            draft.validate().map_err(|error| error.to_string())?;
            Ok(draft)
        })();
        let draft = match attempt {
            Ok(draft) => draft,
            Err(error) => {
                window.set_purchase_error(error.into());
                return;
            }
        };
        window.set_purchase_busy(true);
        window.set_purchase_error("".into());
        self.spawn(PurchaseJob::Create, move |db, rt, _| {
            rt.block_on(db.create_medicine(&draft))
                .map(|id| PurchaseReply::Created(id, draft.name.trim().to_owned()))
                .map_err(|error| error.to_string())
        });
    }

    fn cancel_selection(&self, window: &MainWindow) {
        {
            let mut state = self.state.borrow_mut();
            state.selected = None;
            state.pending = None;
        }
        window.set_purchase_selected(false);
        window.set_purchase_create(false);
        window.set_purchase_create_confirmed(false);
        window.set_purchase_selected_name("".into());
        window.set_purchase_selected_detail("".into());
        window.set_purchase_units("".into());
        window.set_purchase_batch("".into());
        window.set_purchase_expiry("".into());
        window.set_purchase_cost("".into());
        window.set_purchase_mrp("".into());
        window.set_purchase_error("".into());
    }

    fn add_line(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.actor(&window).is_none() || window.get_purchase_busy() {
            return;
        }
        let Some((id, name)) = self.state.borrow().selected.clone() else {
            return;
        };
        let attempt = purchase_line(
            &id,
            &window.get_purchase_units(),
            &window.get_purchase_batch(),
            &window.get_purchase_expiry(),
            &window.get_purchase_cost(),
            &window.get_purchase_mrp(),
            &window.get_purchase_tax_rate(),
            window.get_purchase_tax_mode() == 1,
        );
        let draft = match attempt {
            Ok(draft) => draft,
            Err(error) => {
                window.set_purchase_error(error.into());
                return;
            }
        };
        let mut candidate = self.state.borrow().lines.clone();
        candidate.push(PurchaseLineState { name, draft });
        let lines = candidate
            .iter()
            .map(|line| line.draft.clone())
            .collect::<Vec<_>>();
        if let Err(error) = purchase_total(&lines) {
            window.set_purchase_error(error.into());
            return;
        }
        self.state.borrow_mut().lines = candidate;
        self.apply_lines(&window);
        self.cancel_selection(&window);
        window.set_purchase_success("".into());
        window.set_catalog_query("".into());
        window.invoke_search_catalog("".into());
    }

    fn apply_lines(&self, window: &MainWindow) {
        let state = self.state.borrow();
        let views = state
            .lines
            .iter()
            .map(|line| receipt_view(&line.name, &line.draft))
            .collect::<Vec<_>>();
        let lines = state
            .lines
            .iter()
            .map(|line| line.draft.clone())
            .collect::<Vec<_>>();
        match purchase_total(&lines) {
            Ok(total) => window.set_purchase_total(crate::money_text(total).into()),
            Err(error) => {
                window.set_purchase_total("—".into());
                window.set_purchase_error(error.into());
            }
        }
        window.set_purchase_lines(ModelRc::new(VecModel::from(views)));
    }

    fn clear_form(&self, window: &MainWindow) {
        self.debounce.stop();
        {
            let mut state = self.state.borrow_mut();
            state.lines.clear();
            state.catalogue.clear();
            state.query_revision = state.query_revision.wrapping_add(1);
            state.search_queued = false;
        }
        self.cancel_selection(window);
        self.apply_lines(window);
        window.set_purchase_supplier(-1);
        window.set_purchase_invoice("".into());
        window.set_purchase_date("".into());
        window.set_purchase_notes("".into());
        window.set_purchase_import_report("".into());
        window.set_purchase_success("".into());
        window.set_catalog_query("".into());
        window.set_catalog_results(ModelRc::default());
        window.set_catalog_searching(false);
        window.set_catalog_search_message("Search by name, composition or manufacturer.".into());
    }

    fn post(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(actor) = self.actor(&window) else {
            return;
        };
        if window.get_purchase_busy() {
            return;
        }
        if window.get_purchase_create() || window.get_purchase_selected() {
            window.set_purchase_error("Add or cancel the current medicine line first.".into());
            return;
        }
        let attempt = (|| -> Result<PurchaseBillDraft, String> {
            let supplier = usize::try_from(window.get_purchase_supplier())
                .ok()
                .and_then(|index| self.suppliers.borrow().get(index).cloned())
                .ok_or("Choose a supplier first.")?;
            let draft = PurchaseBillDraft {
                supplier_id: supplier.id,
                invoice_number: window.get_purchase_invoice().to_string(),
                invoice_date: BusinessDate::parse(window.get_purchase_date().trim())
                    .map_err(|error| error.to_string())?,
                notes: crate::optional_text(&window.get_purchase_notes()),
                lines: self
                    .state
                    .borrow()
                    .lines
                    .iter()
                    .map(|line| line.draft.clone())
                    .collect(),
            };
            draft.validate().map_err(|error| error.to_string())?;
            Ok(draft)
        })();
        let draft = match attempt {
            Ok(draft) => draft,
            Err(error) => {
                window.set_purchase_error(error.into());
                return;
            }
        };
        window.set_purchase_busy(true);
        window.set_purchase_error("".into());
        window.set_purchase_success("".into());
        self.spawn(PurchaseJob::Post, move |db, rt, _| {
            rt.block_on(db.post_purchase_bill(&draft, Some(&actor)))
                .map(PurchaseReply::Posted)
                .map_err(|error| purchase_error(&error))
        });
    }

    fn refresh_inventory(&self) {
        self.spawn(PurchaseJob::Inventory, |db, rt, _| {
            rt.block_on(db.medicines())
                .map(PurchaseReply::Medicines)
                .map_err(|error| error.to_string())
        });
    }

    fn import_file(&self, window: &MainWindow) {
        let mut path = window.get_purchase_import_path().trim().to_owned();
        if path.is_empty() {
            let template = match purchase_import_template_path() {
                Ok(path) => path,
                Err(message) => {
                    window.set_purchase_error(message.into());
                    return;
                }
            };
            if !template.exists() {
                const TEMPLATE: &str = "name,qty,rate,mrp,batch,expiry,gst_rate,free_qty,qty_basis,manufacturer,barcode\nDolo 650,100,15.50,25.00,AB1234,02/27,12,10,strips,Micro Labs,8901234567890\n";
                if let Some(parent) = template.parent() {
                    if let Err(error) = std::fs::create_dir_all(parent) {
                        window.set_purchase_error(
                            format!("Could not create the import folder: {error}").into(),
                        );
                        return;
                    }
                }
                if let Err(error) = std::fs::write(&template, TEMPLATE) {
                    window.set_purchase_error(
                        format!("Could not write the template: {error}").into(),
                    );
                    return;
                }
                window.set_purchase_import_path(template.display().to_string().into());
                window.set_purchase_import_report(
                    format!(
                        "Template created at {}. Fill in your supplier's bill, then choose Import bill file again.",
                        template.display()
                    )
                    .into(),
                );
                return;
            }
            path = template.display().to_string();
            window.set_purchase_import_path(path.clone().into());
        }
        window.set_purchase_busy(true);
        window.set_purchase_error("".into());
        window.set_purchase_import_report("".into());
        window.set_purchase_success("".into());
        self.spawn(PurchaseJob::Import, move |db, rt, _| {
            let import = load_purchase_import_file(&path)?;
            let medicines = rt
                .block_on(db.medicines())
                .map_err(|error| error.to_string())?;
            Ok(PurchaseReply::Imported(build_import_outcome(
                &import, &medicines,
            )))
        });
    }

    fn handle(&self, window: &MainWindow, message: PurchaseMessage) {
        let global = matches!(message.job, PurchaseJob::Status | PurchaseJob::Seed);
        if !global && message.epoch != self.state.borrow().epoch {
            return;
        }
        if let PurchaseJob::Search(revision) = message.job {
            let queued = {
                let mut state = self.state.borrow_mut();
                state.search_running = false;
                state.search_queued
            };
            let current_revision = self.state.borrow().query_revision;
            if revision != current_revision {
                if queued {
                    window.invoke_run_catalog_search();
                }
                return;
            }
            window.set_catalog_searching(false);
        }
        match message.job {
            PurchaseJob::Status => window.set_catalog_checking(false),
            PurchaseJob::Seed if !matches!(&message.result, Ok(PurchaseReply::Progress(_))) => {
                window.set_catalog_seeding(false)
            }
            PurchaseJob::Resolve
            | PurchaseJob::Create
            | PurchaseJob::Post
            | PurchaseJob::Import => window.set_purchase_busy(false),
            PurchaseJob::History => window.set_purchase_history_loading(false),
            _ => {}
        }
        let refresh_history = if matches!(message.job, PurchaseJob::History) {
            std::mem::take(&mut self.state.borrow_mut().history_refresh_queued)
        } else {
            false
        };
        let reply = match message.result {
            Ok(reply) => reply,
            Err(error) => {
                match message.job {
                    PurchaseJob::Status | PurchaseJob::Seed => {
                        window.set_catalog_error(error.into());
                        window.set_catalog_progress(
                            "Import can be retried; committed batches are retained.".into(),
                        );
                    }
                    PurchaseJob::History => window.set_purchase_history_error(error.into()),
                    PurchaseJob::Search(_) => {
                        window.set_catalog_search_message(format!("Error · {error}").into())
                    }
                    PurchaseJob::Resolve => {
                        self.cancel_selection(window);
                        window.set_purchase_error(error.into());
                    }
                    _ => window.set_purchase_error(error.into()),
                }
                if refresh_history {
                    window.invoke_refresh_purchase_history();
                }
                return;
            }
        };
        match reply {
            PurchaseReply::Status(status) => {
                let ready = status.seeded && status.total > 0;
                window.set_catalog_ready(ready);
                window.set_catalog_error("".into());
                window.set_catalog_status_text(
                    if ready {
                        format!("Catalogue ready · {} medicines", status.total)
                    } else {
                        "Medicine catalogue not loaded — 244,579 medicines ready".to_owned()
                    }
                    .into(),
                );
                window.set_catalog_progress(
                    if ready {
                        String::new()
                    } else if status.total > 0 {
                        format!(
                            "{} rows retained from an incomplete load. Load catalogue to resume.",
                            status.total
                        )
                    } else {
                        "Load once on this computer. Reference data requires verification."
                            .to_owned()
                    }
                    .into(),
                );
                if !ready && matches!(message.job, PurchaseJob::Status) {
                    self.seed_catalog(window);
                }
                if ready
                    && matches!(message.job, PurchaseJob::Seed)
                    && !window.get_purchase_selected()
                    && !window.get_purchase_create()
                    && !window.get_catalog_query().trim().is_empty()
                {
                    window.invoke_search_catalog(window.get_catalog_query());
                }
            }
            PurchaseReply::Progress(report) => {
                let rows = report.inserted.saturating_add(report.skipped);
                window.set_catalog_progress(
                    format!(
                        "Working · {rows} rows · {} batches · {} added / {} skipped",
                        rows.div_ceil(1000),
                        report.inserted,
                        report.skipped
                    )
                    .into(),
                );
            }
            PurchaseReply::Search(rows) => {
                let views = rows
                    .iter()
                    .map(|row| CatalogRowView {
                        name: row.name.clone().into(),
                        pack: row.pack.clone().into(),
                        mrp: crate::money_text(Money::from_paise(row.mrp_paise)).into(),
                        composition: row.composition.clone().into(),
                        manufacturer: row.manufacturer.clone().into(),
                    })
                    .collect::<Vec<_>>();
                window.set_catalog_search_message(
                    if rows.is_empty() {
                        "No catalogue matches. Try another name, composition or manufacturer."
                            .to_owned()
                    } else {
                        format!(
                            "{} results · refine the search if needed. Unverified reference data.",
                            rows.len()
                        )
                    }
                    .into(),
                );
                self.state.borrow_mut().catalogue = rows;
                window.set_catalog_results(ModelRc::new(VecModel::from(views)));
            }
            PurchaseReply::Medicines(records) => {
                if matches!(message.job, PurchaseJob::Resolve) {
                    let selected = self
                        .state
                        .borrow()
                        .pending
                        .as_ref()
                        .and_then(|row| unique_catalog_match(row, &records))
                        .cloned();
                    if let Some(record) = selected {
                        self.attach(window, &record);
                    } else {
                        window.set_purchase_create(true);
                    }
                }
                crate::apply_inventory_records(window, &self.medicines, records);
            }
            PurchaseReply::Created(id, name) => {
                self.state.borrow_mut().selected = Some((id, name.clone()));
                window.set_purchase_create(false);
                window.set_purchase_selected(true);
                window.set_purchase_selected_name(name.into());
                window.set_purchase_selected_detail("New branch medicine created with your confirmed classification and conversion. Enter this invoice line below.".into());
                window.set_purchase_error("".into());
                self.refresh_inventory();
            }
            PurchaseReply::Posted(bill) => {
                self.clear_form(window);
                window.set_purchase_success(
                    format!(
                        "Purchase bill posted · invoice {} · {} · {}. Stock received.",
                        bill.invoice_number,
                        bill.supplier_name,
                        crate::money_text(bill.grand_total)
                    )
                    .into(),
                );
                window.invoke_refresh_purchase_history();
                self.refresh_inventory();
                window.invoke_refresh_home();
            }
            PurchaseReply::Imported(outcome) => {
                let added = outcome.added.len();
                let mut candidate = self.state.borrow().lines.clone();
                candidate.extend(outcome.added.iter().cloned());
                let drafts: Vec<_> = candidate.iter().map(|line| line.draft.clone()).collect();
                if candidate.len() > 1000 {
                    window.set_purchase_error(
                        "Import would exceed the 1000-line bill limit. Remove lines first.".into(),
                    );
                } else {
                    match purchase_total(&drafts) {
                        Ok(_) => {
                            self.state.borrow_mut().lines = candidate;
                            self.apply_lines(window);
                        }
                        Err(message) => window.set_purchase_error(message.into()),
                    }
                }
                let mut report = format!(
                    "{added} imported line(s) added to this bill. Review them, then Post purchase bill."
                );
                if !outcome.unmatched.is_empty() {
                    let shown: Vec<&str> = outcome
                        .unmatched
                        .iter()
                        .take(8)
                        .map(String::as_str)
                        .collect();
                    report.push_str(&format!(
                        " Not matched (enter manually): {}.",
                        shown.join(", ")
                    ));
                    if outcome.unmatched.len() > 8 {
                        report.push_str(&format!(" and {} more.", outcome.unmatched.len() - 8));
                    }
                }
                if !outcome.errors.is_empty() {
                    let shown: Vec<&str> =
                        outcome.errors.iter().take(8).map(String::as_str).collect();
                    report.push_str(&format!(" Row errors: {}.", shown.join("; ")));
                    if outcome.errors.len() > 8 {
                        report.push_str(&format!(" and {} more.", outcome.errors.len() - 8));
                    }
                }
                window.set_purchase_import_report(report.into());
            }
            PurchaseReply::History(bills) => {
                let views = bills.iter().map(purchase_bill_view).collect::<Vec<_>>();
                window.set_purchase_bills(ModelRc::new(VecModel::from(views)));
                window.set_purchase_history_loaded(true);
                window.set_purchase_history_expanded(-1);
            }
        }
        if refresh_history {
            window.invoke_refresh_purchase_history();
        }
    }
}

/// Lines matched from an imported purchase file, ready for operator review.
struct PurchaseImportOutcome {
    added: Vec<PurchaseLineState>,
    unmatched: Vec<String>,
    errors: Vec<String>,
}

fn purchase_import_template_path() -> Result<std::path::PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .ok_or_else(|| "Could not find a local application data directory.".to_owned())?;
    Ok(root
        .join("DzyBills")
        .join("import")
        .join("purchase-bill.csv"))
}

/// Loads a distributor purchase file (CSV/TSV text or XLSX/XLS/ODS workbook).
pub(super) fn load_purchase_import_file(path: &str) -> Result<PurchaseImport, String> {
    let path = std::path::Path::new(path);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_lowercase();
    match extension.as_str() {
        "csv" | "tsv" | "txt" => {
            let text = std::fs::read_to_string(path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
            parse_purchase_text(&text).map_err(|error| error.to_string())
        }
        "xlsx" | "xls" | "ods" => {
            let records = spreadsheet_records(path)?;
            parse_purchase_records(&records).map_err(|error| error.to_string())
        }
        _ => Err(format!(
            "File type '{extension}' is not supported. Use a CSV, TSV, XLSX or ODS purchase file."
        )),
    }
}

fn spreadsheet_records(path: &std::path::Path) -> Result<Vec<Vec<String>>, String> {
    use calamine::{Data, Reader, open_workbook_auto};

    fn cell_text(cell: &Data) -> String {
        match cell {
            Data::Empty => String::new(),
            Data::String(value) => value.trim().to_owned(),
            Data::Int(value) => value.to_string(),
            Data::Float(value) => {
                if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
                    (*value as i64).to_string()
                } else {
                    value.to_string()
                }
            }
            Data::Bool(value) => value.to_string(),
            Data::DateTime(value) => value.as_datetime().map_or_else(
                || value.as_f64().to_string(),
                |datetime| datetime.date().to_string(),
            ),
            Data::DateTimeIso(value) => value.split('T').next().unwrap_or_default().to_owned(),
            Data::DurationIso(value) => value.clone(),
            Data::Error(error) => format!("{error}"),
        }
    }

    let mut workbook = open_workbook_auto(path)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let sheet_name = workbook
        .sheet_names()
        .first()
        .cloned()
        .ok_or_else(|| "The spreadsheet has no sheets.".to_owned())?;
    let range = workbook
        .worksheet_range(&sheet_name)
        .map_err(|error| format!("Could not read sheet {sheet_name}: {error}"))?;
    Ok(range
        .rows()
        .map(|row| row.iter().map(cell_text).collect())
        .collect())
}

/// Finds the one branch medicine an imported line belongs to, if unambiguous.
fn match_imported_line<'a>(
    line: &ImportedPurchaseLine,
    medicines: &'a [MedicineRecord],
) -> Option<&'a MedicineRecord> {
    if let Some(barcode) = line
        .barcode
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if let Some(medicine) = medicines
            .iter()
            .find(|medicine| medicine.barcodes.iter().any(|code| code.trim() == barcode))
        {
            return Some(medicine);
        }
    }
    let mut matches = medicines.iter().filter(|medicine| {
        medicine.name.trim().eq_ignore_ascii_case(line.name.trim())
            && line.manufacturer.as_deref().is_none_or(|maker| {
                maker.trim().is_empty()
                    || medicine
                        .manufacturer
                        .as_deref()
                        .is_some_and(|known| known.trim().eq_ignore_ascii_case(maker.trim()))
            })
    });
    let first = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(first)
    }
}

fn imported_line_draft(
    line: &ImportedPurchaseLine,
    medicine: &MedicineRecord,
) -> Result<PurchaseBillLineDraft, String> {
    let units = line
        .basis
        .to_dispensing_units(
            line.quantity,
            medicine.units_per_strip,
            medicine.strips_per_box,
        )
        .ok_or_else(|| {
            "Imported quantity is too large to convert with the medicine pack.".to_owned()
        })?;
    let free_units = line
        .basis
        .to_dispensing_units(
            line.free_units,
            medicine.units_per_strip,
            medicine.strips_per_box,
        )
        .ok_or_else(|| {
            "Imported free quantity is too large to convert with the medicine pack.".to_owned()
        })?;
    let draft = PurchaseBillLineDraft {
        medicine_id: medicine.id.clone(),
        units,
        free_units,
        unit_cost: line.unit_cost,
        mrp: line.mrp,
        batch_number: line.batch_number.clone(),
        expiry: line.expiry,
        gst_rate_percent: line
            .gst_rate_percent
            .unwrap_or_else(|| u8::try_from(medicine.gst_rate_percent).unwrap_or(12)),
        inter_state: line.inter_state.unwrap_or(false),
    };
    draft.line_total().map_err(|error| error.to_string())?;
    Ok(draft)
}

fn build_import_outcome(
    import: &PurchaseImport,
    medicines: &[MedicineRecord],
) -> PurchaseImportOutcome {
    let mut outcome = PurchaseImportOutcome {
        added: Vec::new(),
        unmatched: Vec::new(),
        errors: import
            .errors
            .iter()
            .map(|error| format!("row {}: {}", error.row, error.message))
            .collect(),
    };
    for line in &import.lines {
        match match_imported_line(line, medicines) {
            Some(medicine) => match imported_line_draft(line, medicine) {
                Ok(draft) => outcome.added.push(PurchaseLineState {
                    name: medicine.name.clone(),
                    draft,
                }),
                Err(message) => outcome.errors.push(format!("{}: {message}", line.name)),
            },
            None => outcome.unmatched.push(line.name.clone()),
        }
    }
    outcome
}

fn unique_catalog_match<'a>(
    row: &CatalogMedicine,
    medicines: &'a [MedicineRecord],
) -> Option<&'a MedicineRecord> {
    let mut matches = medicines.iter().filter(|medicine| {
        medicine.name.trim().eq_ignore_ascii_case(row.name.trim())
            && medicine.manufacturer.as_deref().is_some_and(|name| {
                !name.trim().is_empty() && name.trim().eq_ignore_ascii_case(row.manufacturer.trim())
            })
    });
    let first = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(first)
    }
}

fn receipt_view(name: &str, line: &PurchaseBillLineDraft) -> PurchaseReceiptView {
    PurchaseReceiptView {
        name: name.into(),
        detail: format!(
            "{} units × {} · MRP {} · batch {} · expiry {}",
            line.units,
            crate::money_text(line.unit_cost),
            crate::money_text(line.mrp),
            line.batch_number,
            line.expiry.format_expiry_mm_yy()
        )
        .into(),
        total: line
            .line_total()
            .map_or_else(|_| "—".to_owned(), crate::money_text)
            .into(),
    }
}

fn purchase_bill_view(bill: &PurchaseBillRecord) -> PurchaseBillView {
    PurchaseBillView {
        supplier: bill.supplier_name.clone().into(),
        invoice: bill.invoice_number.clone().into(),
        date: bill.invoice_date.clone().into(),
        total: crate::money_text(bill.grand_total).into(),
        notes: bill.notes.clone().unwrap_or_default().into(),
        lines: ModelRc::new(VecModel::from(
            bill.lines
                .iter()
                .enumerate()
                .map(|(index, line)| PurchaseReceiptView {
                    name: format!("{}. {}", index + 1, line.medicine_name).into(),
                    detail: format!(
                        "{} units × {} · MRP {} · batch {} · expiry {}",
                        line.units,
                        crate::money_text(line.unit_cost),
                        crate::money_text(line.mrp),
                        line.batch_number,
                        expiry_label(&line.expiry)
                    )
                    .into(),
                    total: crate::money_text(line.line_total).into(),
                })
                .collect::<Vec<_>>(),
        )),
    }
}

#[cfg(test)]
mod purchase_tests {
    use super::*;
    use dzybills_domain::{DrugSchedule, PurchaseBillLineDraft};
    use dzybills_storage::{CatalogMedicine, StorageError};
    use slint::Model;

    #[test]
    fn purchase_preview_tracks_gst_edits_before_adding_a_line() {
        for rate in ["0", "5", "12", "18", " 12 "] {
            let draft =
                purchase_line("med", "15", "lot", "2029-12-31", "1", "2.28", rate, false).unwrap();
            assert_eq!(
                purchase_preview("15", "1", rate),
                purchase_total(&[draft]).ok()
            );
        }
        for rate in ["", "1", "abc", "100"] {
            assert_eq!(purchase_preview("15", "1", rate), None);
        }
    }

    fn row() -> CatalogMedicine {
        CatalogMedicine {
            id: 24,
            name: "Example 500 Tablet".to_owned(),
            mrp_paise: 12345,
            manufacturer: "Example Labs".to_owned(),
            pack: "10 tablets".to_owned(),
            composition: "Example salt 500 mg".to_owned(),
        }
    }

    fn line() -> PurchaseBillLineDraft {
        purchase_line(
            "med-1",
            " 3 ",
            " LOT/1 ",
            "2027-02-28",
            "1.25",
            "2.10",
            "0",
            false,
        )
        .unwrap()
    }

    fn master() -> MedicineRecord {
        MedicineRecord {
            id: "existing-master".to_owned(),
            name: "example 500 tablet".to_owned(),
            generic_name: None,
            manufacturer: Some("Example Labs".to_owned()),
            strength: None,
            dosage_form: "Tablet".to_owned(),
            schedule_code: "h".to_owned(),
            hsn_code: "3004".to_owned(),
            gst_rate_percent: 12,
            units_per_strip: 10,
            strips_per_box: 1,
            reorder_level_units: 0,
            rack: None,
            bin: None,
            ptr_per_unit: None,
            barcodes: Vec::new(),
            units_on_hand: 0,
            nearest_expiry: None,
            nearest_mrp: None,
        }
    }

    #[test]
    fn purchase_entry_parses_whole_units_dates_and_exact_paise() {
        let parsed = line();
        assert_eq!(parsed.units, 3);
        assert_eq!(parsed.batch_number, "LOT/1");
        assert_eq!(parsed.expiry.to_iso(), "2027-02-28");
        assert_eq!(parsed.unit_cost.paise(), 125);
        assert_eq!(parsed.mrp.paise(), 210);
        assert_eq!(parsed.line_total().unwrap().paise(), 375);
    }

    #[test]
    fn purchase_entry_converts_pack_expiry_to_iso_month_end() {
        for (input, expected) in [
            ("02/27", "2027-02-28"),
            ("02/2028", "2028-02-29"),
            ("2027-04", "2027-04-30"),
            ("2027-07-12", "2027-07-12"),
        ] {
            let line = purchase_line("med", "1", "LOT", input, "1", "2", "0", false).unwrap();
            assert_eq!(line.expiry.to_iso(), expected, "{input}");
        }
    }

    #[test]
    fn invalid_purchase_expiry_identifies_the_field_and_pack_format() {
        let error = purchase_line("med", "1", "LOT", "13/27", "1", "2", "0", false).unwrap_err();
        assert!(
            error.contains("Expiry") && error.contains("MM/YY"),
            "{error}"
        );
    }

    #[test]
    fn purchase_entry_rejects_invalid_quantity_and_calendar_dates() {
        for units in ["", "0", "-1", "1.5", "9223372036854775808"] {
            assert!(
                purchase_line("med", units, "LOT", "2028-02-29", "1", "2", "0", false).is_err()
            );
        }
        for date in ["", "2027-02-29", "2027-13-01", "2027-04-31"] {
            assert!(purchase_line("med", "1", "LOT", date, "1", "2", "0", false).is_err());
        }
        assert!(purchase_line("med", "1", "LOT", "2028-02-29", "1", "2", "0", false).is_ok());
    }

    #[test]
    fn purchase_entry_requires_cost_but_allows_explicit_zero_cost() {
        assert!(purchase_line("med", "1", "LOT", "2027-01-01", "", "2", "0", false).is_err());
        assert!(purchase_line("med", "1", "LOT", "2027-01-01", "-1", "2", "0", false).is_err());
        assert_eq!(
            purchase_line("med", "1", "LOT", "2027-01-01", "0", "2", "0", false)
                .unwrap()
                .unit_cost,
            Money::ZERO
        );
        assert!(purchase_line("med", "1", "LOT", "2027-01-01", "1", "0", "0", false).is_err());
    }

    #[test]
    fn purchase_preview_totals_repeated_medicine_lines_without_merging() {
        let first = line();
        let second = PurchaseBillLineDraft {
            units: 2,
            unit_cost: Money::from_paise(210),
            ..first.clone()
        };
        assert_eq!(purchase_total(&[first, second]).unwrap().paise(), 795);
        assert_eq!(purchase_total(&[]).unwrap(), Money::ZERO);
    }

    #[test]
    fn purchase_preview_rejects_line_and_bill_overflow() {
        let mut draft = line();
        draft.units = 2;
        draft.unit_cost = Money::from_paise(i64::MAX);
        assert!(purchase_total(&[draft.clone()]).is_err());
        draft.units = 1;
        assert!(purchase_total(&[draft.clone(), draft]).is_err());
    }

    #[test]
    fn catalogue_prefill_preserves_reference_without_inventing_pack_conversion() {
        let draft = catalog_defaults(&row());
        assert_eq!(draft.name, "Example 500 Tablet");
        assert_eq!(draft.generic_name.as_deref(), Some("Example salt 500 mg"));
        assert_eq!(draft.manufacturer.as_deref(), Some("Example Labs"));
        assert_eq!(draft.gst_rate_percent, 12);
        assert_eq!(draft.hsn_code, "3004");
        assert_eq!(draft.schedule, DrugSchedule::General);
        assert_eq!(draft.pack.units_per_strip, 1);
        assert_eq!(draft.pack.strips_per_box, 1);
        assert!(draft.dosage_form.is_empty());
        assert!(
            draft.validate().is_err(),
            "operator must supply dosage form and confirm defaults"
        );
        assert_eq!(Money::from_paise(row().mrp_paise).to_string(), "123.45");
    }

    #[test]
    fn duplicate_purchase_invoice_has_actionable_feedback() {
        let message = purchase_error(&StorageError::DuplicatePurchaseInvoice);
        assert!(message.contains("already posted"));
        assert!(message.contains("supplier"));
        assert!(message.contains("invoice"));
    }

    #[test]
    fn catalogue_resolution_requires_unique_name_and_manufacturer() {
        let existing = master();
        let masters = [existing.clone()];
        assert_eq!(
            unique_catalog_match(&row(), &masters).unwrap().id,
            "existing-master"
        );
        assert!(unique_catalog_match(&row(), &[existing.clone(), existing.clone()]).is_none());
        let other = MedicineRecord {
            manufacturer: Some("Other Labs".to_owned()),
            ..existing.clone()
        };
        assert!(unique_catalog_match(&row(), &[other]).is_none());
        let unknown = MedicineRecord {
            manufacturer: None,
            ..existing
        };
        assert!(unique_catalog_match(&row(), &[unknown]).is_none());
    }

    #[test]
    fn receipt_preview_shows_exact_cost_batch_and_expiry() {
        let view = receipt_view("Example", &line());
        assert_eq!(view.total.as_str(), "₹3.75");
        assert_eq!(
            view.detail.as_str(),
            "3 units × ₹1.25 · MRP ₹2.10 · batch LOT/1 · expiry 02/27"
        );
    }

    #[test]
    fn history_view_preserves_supplier_invoice_and_receipt_order() {
        let make_line =
            |name: &str, batch: &str, total: i64| dzybills_storage::PurchaseBillLineRecord {
                id: batch.to_owned(),
                medicine_id: "med".to_owned(),
                medicine_name: name.to_owned(),
                units: 1,
                free_units: 0,
                unit_cost: Money::from_paise(total),
                mrp: Money::from_paise(1000),
                batch_number: batch.to_owned(),
                expiry: "2027-12-31".to_owned(),
                line_total: Money::from_paise(total),
                gst_rate_percent: 0,
                inter_state: false,
                taxable: Money::from_paise(total),
                cgst: Money::ZERO,
                sgst: Money::ZERO,
                igst: Money::ZERO,
                created_at: 0,
            };
        let bill = PurchaseBillRecord {
            id: "bill".to_owned(),
            tenant_id: "tenant".to_owned(),
            branch_id: "branch".to_owned(),
            supplier_id: "supplier".to_owned(),
            supplier_name: "Example Supplier".to_owned(),
            invoice_number: "INV/42".to_owned(),
            invoice_date: "2026-11-29".to_owned(),
            notes: Some("Verify delivery".to_owned()),
            total: Money::from_paise(795),
            tax: Money::ZERO,
            grand_total: Money::from_paise(795),
            created_by_user_id: None,
            created_at: 0,
            updated_at: 0,
            lines: vec![
                make_line("Zed", "LOT-2", 375),
                make_line("Alpha", "LOT-1", 420),
            ],
        };
        let view = purchase_bill_view(&bill);
        assert_eq!(view.supplier.as_str(), "Example Supplier");
        assert_eq!(view.invoice.as_str(), "INV/42");
        assert_eq!(view.date.as_str(), "2026-11-29");
        assert_eq!(view.total.as_str(), "₹7.95");
        assert_eq!(view.lines.row_count(), 2);
        assert_eq!(view.lines.row_data(0).unwrap().name.as_str(), "1. Zed");
        assert_eq!(view.lines.row_data(1).unwrap().name.as_str(), "2. Alpha");
        assert!(
            view.lines
                .row_data(0)
                .unwrap()
                .detail
                .contains("expiry 12/27")
        );
        assert_eq!(bill.lines[0].expiry, "2027-12-31");
    }

    fn imported(name: &str) -> dzybills_domain::ImportedPurchaseLine {
        dzybills_domain::ImportedPurchaseLine {
            name: name.to_owned(),
            manufacturer: Some("Example Labs".to_owned()),
            barcode: None,
            quantity: 10,
            basis: dzybills_domain::QtyBasis::Strips,
            free_units: 1,
            unit_cost: Money::from_paise(150),
            mrp: Money::from_paise(210),
            batch_number: "IMP1".to_owned(),
            expiry: BusinessDate::parse("2027-02-28").unwrap(),
            gst_rate_percent: None,
            inter_state: None,
        }
    }

    #[test]
    fn imported_barcode_match_beats_ambiguous_name() {
        let mut with_barcode = master();
        with_barcode.barcodes = vec!["8901234567890".to_owned()];
        let mut second = master();
        second.id = "second-master".to_owned();
        let masters = [with_barcode, second];
        let mut line = imported("Example 500 Tablet");
        assert!(
            match_imported_line(&line, &masters).is_none(),
            "ambiguous name without a barcode must not match"
        );
        line.barcode = Some("8901234567890".to_owned());
        assert_eq!(
            match_imported_line(&line, &masters).unwrap().id,
            "existing-master"
        );
    }

    #[test]
    fn imported_unique_name_and_manufacturer_matches_case_insensitively() {
        let masters = [master()];
        let matched = match_imported_line(&imported("EXAMPLE 500 TABLET"), &masters).unwrap();
        assert_eq!(matched.id, "existing-master");
        let mut wrong_maker = imported("Example 500 Tablet");
        wrong_maker.manufacturer = Some("Other Labs".to_owned());
        assert!(match_imported_line(&wrong_maker, &masters).is_none());
    }

    #[test]
    fn imported_draft_converts_strips_and_falls_back_to_master_gst() {
        let existing = master();
        let draft = imported_line_draft(&imported("Example 500 Tablet"), &existing).unwrap();
        assert_eq!(draft.medicine_id, "existing-master");
        assert_eq!(draft.units, 100);
        assert_eq!(draft.free_units, 10);
        assert_eq!(draft.gst_rate_percent, 12);
        assert!(!draft.inter_state);
        assert_eq!(draft.batch_number, "IMP1");

        let mut boxed_master = master();
        boxed_master.strips_per_box = 5;
        let mut boxed = imported("Example 500 Tablet");
        boxed.basis = dzybills_domain::QtyBasis::Boxes;
        boxed.quantity = 2;
        boxed.free_units = 0;
        assert_eq!(
            imported_line_draft(&boxed, &boxed_master).unwrap().units,
            100
        );
    }

    #[test]
    fn import_outcome_separates_added_unmatched_and_row_errors() {
        let mut import = dzybills_domain::PurchaseImport::default();
        import.lines.push(imported("Example 500 Tablet"));
        import.lines.push(imported("Unknown Product"));
        import.errors.push(dzybills_domain::PurchaseImportRowError {
            row: 4,
            message: "mrp must be greater than zero".to_owned(),
        });
        let outcome = build_import_outcome(&import, &[master()]);
        assert_eq!(outcome.added.len(), 1);
        assert_eq!(outcome.added[0].name, "example 500 tablet");
        assert_eq!(outcome.unmatched, ["Unknown Product"]);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].contains("row 4"));
    }

    #[test]
    fn purchase_import_loader_reads_csv_and_xlsx_fixtures() {
        let directory = tempfile::tempdir().unwrap();
        let csv_path = directory.path().join("bill.csv");
        std::fs::write(
            &csv_path,
            "name,qty,rate,mrp,batch,expiry\nDolo 650,10,15.50,25.00,AB1,02/27\n",
        )
        .unwrap();
        let csv = load_purchase_import_file(csv_path.to_str().unwrap()).unwrap();
        assert_eq!(csv.lines.len(), 1);
        assert_eq!(csv.lines[0].name, "Dolo 650");

        let xlsx_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/purchase-bill.xlsx"
        );
        let xlsx = load_purchase_import_file(xlsx_path).unwrap();
        assert_eq!(xlsx.lines.len(), 1, "{:?}", xlsx.errors);
        assert_eq!(xlsx.lines[0].name, "Dolo 650");
        assert_eq!(xlsx.lines[0].quantity, 100);
        assert_eq!(xlsx.lines[0].unit_cost, Money::from_paise(1550));
        assert_eq!(xlsx.lines[0].gst_rate_percent, Some(12));

        let bad_path = directory.path().join("bill.pdf");
        std::fs::write(&bad_path, "not a pdf").unwrap();
        let error = load_purchase_import_file(bad_path.to_str().unwrap()).unwrap_err();
        assert!(error.contains("not supported"), "{error}");
    }
}

#[cfg(test)]
mod admin_presentation_tests {
    use super::*;

    #[test]
    fn stock_audit_detail_uses_singular_for_one_batch_and_keeps_stored_notes() {
        assert_eq!(stock_audit_detail(1, None), "1 batch");
        assert_eq!(
            stock_audit_detail(3, Some("Shelf recount")),
            "3 batches · Shelf recount"
        );
    }

    #[test]
    fn stock_audit_detail_ignores_blank_notes_and_keeps_zero_batches() {
        assert_eq!(stock_audit_detail(0, Some("   ")), "0 batches");
        assert_eq!(stock_audit_detail(2, Some("  ")), "2 batches");
    }

    #[test]
    fn audit_entity_label_joins_the_stored_type_and_id_verbatim() {
        assert_eq!(
            audit_entity_label("invoice", "b0c4a1e2-3f45-6789-abcd-ef0123456789"),
            "invoice · b0c4a1e2-3f45-6789-abcd-ef0123456789"
        );
        assert_eq!(audit_entity_label("branch", "MAIN"), "branch · MAIN");
    }
}
