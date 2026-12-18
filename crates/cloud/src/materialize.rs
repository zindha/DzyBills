use dzybills_domain::{
    BusinessDate, CustomerDraft, CustomerKind, DoctorDraft, DrugSchedule, LineTotals,
    MedicineDraft, Money, PackConfiguration, PaymentMode, PurchaseBillDraft, PurchaseBillLineDraft,
    SupplierDraft, SyncEvent, invoice_totals, tax_inclusive_line_with_discount,
    tax_inclusive_line_with_place, validate_medicine_location,
};
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

use crate::{CloudError, invalid};

pub(crate) fn validate(event: &SyncEvent) -> Result<(), CloudError> {
    event
        .validate()
        .map_err(|error| invalid(&error.to_string()))?;
    for text in [
        &event.event_id,
        &event.tenant_id,
        &event.branch_id,
        &event.entity_id,
    ] {
        if text.len() > 200 {
            return Err(invalid("identity exceeds 200 bytes"));
        }
    }
    let value: Value =
        serde_json::from_str(&event.payload_json).map_err(|_| invalid("payload JSON"))?;
    if integer(&value, "created_at")? != event.created_at || event.created_at < 0 {
        return Err(invalid("created_at must match envelope"));
    }
    match (event.entity_type.as_str(), event.operation.as_str()) {
        ("invoice", "create") => validate_invoice(&value),
        ("customer_return", "create") => validate_customer_return(&value),
        ("supplier_return", "update") => {
            for key in ["medicine_id", "batch_id", "batch_number"] {
                text(&value, key)?;
            }
            positive(&value, "units")?;
            nonnegative(&value, "units_on_hand")?;
            Ok(())
        }
        ("stock_audit", "create") => validate_audit(&value),
        ("purchase_bill", "create") => validate_purchase_bill(&value),
        ("medicine", "create" | "update") => validate_medicine(&value),
        ("customer", "create" | "update") => validate_customer(&value),
        ("supplier", "create") => validate_supplier(&value),
        ("doctor", "create" | "update") => validate_doctor(&value),
        ("batch", "create" | "update") => validate_batch(&value),
        ("stock_receipt", "create") => validate_stock_receipt(&value),
        ("customer_payment" | "customer_opening_balance", "create") => {
            validate_customer_payment(&value)
        }
        ("supplier_payment", "create") => validate_supplier_payment(&value),
        ("doctor_payout", "create") => validate_doctor_payout(&value),
        ("expense", "create") => validate_expense(&value),
        ("expense", "delete") => validate_expense_delete(&value),
        ("cash_reconciliation", "create" | "update") => validate_cash_reconciliation(&value),
        ("promise_order", "create" | "update") => validate_promise_order(&value),
        ("stock_transfer", "create") => validate_transfer_create(&value),
        ("stock_transfer", "update") => validate_transfer_update(&value),
        _ => Err(invalid("unsupported finalized entity or operation")),
    }
}

fn validate_purchase_bill(value: &Value) -> Result<(), CloudError> {
    if value["finalized"] != true {
        return Err(invalid("purchase bill must be finalized"));
    }
    bill_text(value, "supplier_name")?;
    let mut draft_lines = Vec::new();
    for item in lines(value)? {
        text(item, "id")?;
        text(item, "batch_id")?;
        bill_text(item, "medicine_name")?;
        nonnegative(item, "units_on_hand")?;
        let gst_rate_percent = u8::try_from(integer(item, "gst_rate")?)
            .map_err(|_| invalid("purchase bill GST rate"))?;
        if !matches!(gst_rate_percent, 0 | 5 | 12 | 18) {
            return Err(invalid("purchase bill GST rate"));
        }
        let inter_state = match item.get("inter_state") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(Value::Number(value)) => value.as_i64().is_some_and(|value| value != 0),
            _ => return Err(invalid("purchase bill inter_state")),
        };
        let line = PurchaseBillLineDraft {
            medicine_id: bill_text(item, "medicine_id")?.to_owned(),
            units: integer(item, "units")?,
            free_units: optional_nonnegative(item, "free_units")?,
            unit_cost: Money::from_paise(integer(item, "unit_cost_paise")?),
            mrp: Money::from_paise(integer(item, "mrp_paise")?),
            batch_number: bill_text(item, "batch_number")?.to_owned(),
            expiry: BusinessDate::parse(bill_text(item, "expiry")?)
                .map_err(|_| invalid("expiry"))?,
            gst_rate_percent,
            inter_state,
        };
        let total = line
            .line_total()
            .map_err(|error| invalid(&error.to_string()))?;
        if integer(item, "line_total_paise")? != total.paise() {
            return Err(invalid("purchase bill line total"));
        }
        // Verify the captured ITC split rather than trusting the device.
        let (taxable, cgst, sgst, igst) = line
            .tax_breakdown()
            .map_err(|error| invalid(&error.to_string()))?;
        for (key, expected) in [
            ("taxable_paise", taxable),
            ("cgst_paise", cgst),
            ("sgst_paise", sgst),
            ("igst_paise", igst),
        ] {
            if integer(item, key)? != expected.paise() {
                return Err(invalid("purchase bill tax split"));
            }
        }
        draft_lines.push(line);
    }
    let notes = match &value["notes"] {
        Value::Null => None,
        Value::String(notes) => Some(notes.clone()),
        _ => return Err(invalid("purchase bill notes")),
    };
    let draft = PurchaseBillDraft {
        supplier_id: bill_text(value, "supplier_id")?.to_owned(),
        invoice_number: bill_text(value, "invoice_number")?.to_owned(),
        invoice_date: BusinessDate::parse(bill_text(value, "invoice_date")?)
            .map_err(|_| invalid("invoice_date"))?,
        notes,
        lines: draft_lines,
    };
    // Replay may occur long after a valid receipt: never compare expiry to the
    // cloud's current day or reject stock that expired while the device was offline.
    let total = draft.total().map_err(|error| invalid(&error.to_string()))?;
    if integer(value, "total_paise")? != total.paise() {
        return Err(invalid("purchase bill total"));
    }
    let tax = draft
        .tax_total()
        .map_err(|error| invalid(&error.to_string()))?;
    if integer(value, "tax_paise")? != tax.paise() {
        return Err(invalid("purchase bill tax"));
    }
    let grand_total = draft
        .grand_total()
        .map_err(|error| invalid(&error.to_string()))?;
    if integer(value, "grand_total_paise")? != grand_total.paise() {
        return Err(invalid("purchase bill grand total"));
    }
    Ok(())
}

fn bill_text<'a>(value: &'a Value, key: &str) -> Result<&'a str, CloudError> {
    value[key]
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.trim().chars().count() <= 200)
        .ok_or_else(|| invalid(key))
}

fn validate_invoice(value: &Value) -> Result<(), CloudError> {
    text(value, "invoice_number")?;
    let mode = text(value, "payment_mode")?;
    if PaymentMode::from_code(mode).is_none_or(|parsed| parsed.code() != mode) {
        return Err(invalid("payment_mode"));
    }
    if let Some(supply_type) = value.get("supply_type").filter(|value| !value.is_null())
        && !matches!(
            supply_type.as_str(),
            Some(
                "regular"
                    | "export_with_igst"
                    | "export_under_lut"
                    | "sez_with_igst"
                    | "sez_under_lut"
            )
        )
    {
        return Err(invalid("supply_type"));
    }
    let line_values = lines(value)?;
    let mut inputs = Vec::with_capacity(line_values.len());
    for line in line_values {
        for key in [
            "medicine_id",
            "batch_id",
            "medicine_name",
            "hsn_code",
            "batch_number",
        ] {
            text(line, key)?;
        }
        BusinessDate::parse(text(line, "expiry")?).map_err(|_| invalid("expiry"))?;
        nonnegative(line, "cost_per_unit_paise")?;
        let units = positive(line, "units")?;
        let free_units = optional_nonnegative(line, "free_units")?;
        let paid_units = units
            .checked_sub(free_units)
            .filter(|units| *units >= 0)
            .ok_or_else(|| invalid("free units exceed line units"))?;
        let discount_bp = u16::try_from(optional_nonnegative(line, "discount_bp")?)
            .map_err(|_| invalid("discount_bp"))?;
        if discount_bp > 10_000 {
            return Err(invalid("discount_bp"));
        }
        let gst_rate_percent = u8::try_from(integer(line, "gst_rate_percent")?)
            .map_err(|_| invalid("gst_rate_percent"))?;
        let inter_state = optional_nonnegative(line, "igst_paise")? > 0;
        inputs.push(InvoiceLineInput {
            value: line,
            medicine_id: text(line, "medicine_id")?,
            paid_units,
            unit_price_paise: nonnegative(line, "unit_price_paise")?,
            discount_bp,
            gst_rate_percent,
            inter_state,
        });
    }
    let totals = invoice_line_totals(&inputs)?;
    for (input, total) in inputs.iter().zip(&totals) {
        match_amounts(
            input.value,
            total.taxable.paise(),
            total.cgst.paise(),
            total.sgst.paise(),
            total.igst.paise(),
            total.total.paise(),
        )?;
    }
    let totals = invoice_totals(&totals).map_err(|_| invalid("invoice totals"))?;
    for (field, expected) in [
        ("taxable_paise", totals.taxable.paise()),
        ("cgst_paise", totals.cgst.paise()),
        ("sgst_paise", totals.sgst.paise()),
    ] {
        if integer(value, field)? != expected {
            return Err(invalid(field));
        }
    }
    if optional_nonnegative(value, "igst_paise")? != totals.igst.paise() {
        return Err(invalid("igst_paise"));
    }
    if integer(value, "round_off_paise")? != totals.round_off.paise() {
        return Err(invalid("round_off_paise"));
    }
    let loyalty_discount = optional_nonnegative(value, "loyalty_discount_paise")?;
    let redeemed = optional_nonnegative(value, "loyalty_points_redeemed")?;
    let earned = optional_nonnegative(value, "loyalty_points_earned")?;
    let _ = earned;
    if loyalty_discount > totals.grand_total.paise()
        || redeemed
            .checked_mul(100)
            .is_none_or(|value| value != loyalty_discount)
    {
        return Err(invalid("loyalty redemption"));
    }
    let payable = totals.grand_total.paise() - loyalty_discount;
    if integer(value, "total_paise")? != payable {
        return Err(invalid("total_paise"));
    }
    validate_tenders(value, mode, payable)
}

fn validate_tenders(value: &Value, mode: &str, payable: i64) -> Result<(), CloudError> {
    let Some(tenders) = value.get("tenders") else {
        return Ok(());
    };
    let tenders = tenders.as_array().ok_or_else(|| invalid("tenders"))?;
    if payable > 0 && tenders.is_empty() {
        return Err(invalid("tenders"));
    }
    let mut modes = std::collections::HashSet::new();
    let mut tender_total: i64 = 0;
    for (index, tender) in tenders.iter().enumerate() {
        let tender_mode = text(tender, "mode")?;
        let parsed = PaymentMode::from_code(tender_mode)
            .filter(|parsed| parsed.code() == tender_mode)
            .ok_or_else(|| invalid("tender mode"))?;
        if index == 0 && parsed.code() != mode {
            return Err(invalid("first tender must be the payment mode"));
        }
        if !modes.insert(parsed) {
            return Err(invalid("duplicate tender mode"));
        }
        tender_total = tender_total
            .checked_add(positive(tender, "amount_paise")?)
            .ok_or_else(|| invalid("tender total overflow"))?;
    }
    if tender_total != payable {
        return Err(invalid("tender total does not match payable"));
    }
    Ok(())
}

fn validate_customer_return(value: &Value) -> Result<(), CloudError> {
    for key in [
        "invoice_id",
        "invoice_number",
        "credit_note_number",
        "invoice_line_id",
        "medicine_id",
        "batch_id",
    ] {
        text(value, key)?;
    }
    let rate = u8::try_from(integer(value, "gst_rate_percent")?)
        .map_err(|_| invalid("gst_rate_percent"))?;
    let line_total = match value.get("line_total_paise") {
        None | Some(Value::Null) => {
            let taxable = nonnegative(value, "taxable_paise")?;
            let cgst = nonnegative(value, "cgst_paise")?;
            let sgst = nonnegative(value, "sgst_paise")?;
            taxable
                .checked_add(cgst)
                .and_then(|sum| sum.checked_add(sgst))
                .ok_or_else(|| invalid("return line total"))?
        }
        _ => nonnegative(value, "line_total_paise")?,
    };
    let inter_state = optional_nonnegative(value, "igst_paise")? > 0;
    let split =
        tax_inclusive_line_with_place(1, Money::from_paise(line_total), rate, 0, inter_state)
            .map_err(|_| invalid("return totals"))?;
    for (field, expected) in [
        ("taxable_paise", split.taxable.paise()),
        ("cgst_paise", split.cgst.paise()),
        ("sgst_paise", split.sgst.paise()),
    ] {
        if integer(value, field)? != expected {
            return Err(invalid(field));
        }
    }
    if optional_nonnegative(value, "igst_paise")? != split.igst.paise() {
        return Err(invalid("igst_paise"));
    }
    let round_off = integer(value, "round_off_paise")?;
    if integer(value, "total_paise")? != line_total + round_off {
        return Err(invalid("return total"));
    }
    Ok(())
}

struct InvoiceLineInput<'a> {
    value: &'a Value,
    medicine_id: &'a str,
    paid_units: i64,
    unit_price_paise: i64,
    discount_bp: u16,
    gst_rate_percent: u8,
    inter_state: bool,
}

#[derive(PartialEq, Eq)]
struct InvoiceGroupKey<'a> {
    medicine_id: &'a str,
    discount_bp: u16,
    gst_rate_percent: u8,
    inter_state: bool,
}

fn invoice_line_totals(inputs: &[InvoiceLineInput<'_>]) -> Result<Vec<LineTotals>, CloudError> {
    let mut groups: Vec<(InvoiceGroupKey<'_>, Vec<usize>)> = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        let key = InvoiceGroupKey {
            medicine_id: input.medicine_id,
            discount_bp: input.discount_bp,
            gst_rate_percent: input.gst_rate_percent,
            inter_state: input.inter_state,
        };
        if let Some((_, indices)) = groups.iter_mut().find(|(group, _)| *group == key) {
            indices.push(index);
        } else {
            groups.push((key, vec![index]));
        }
    }

    let mut totals: Vec<Option<LineTotals>> = vec![None; inputs.len()];
    for (_, indices) in groups {
        let mut cumulative_gross = 0_i64;
        let mut previous_discount = 0_i64;
        for index in indices {
            let input = &inputs[index];
            let gross = input
                .paid_units
                .checked_mul(input.unit_price_paise)
                .ok_or_else(|| invalid("line gross"))?;
            cumulative_gross = cumulative_gross
                .checked_add(gross)
                .ok_or_else(|| invalid("line gross"))?;
            // Match the local FEFO line: round the discount once on the
            // cumulative medicine gross, then allocate paise by difference.
            let cumulative = tax_inclusive_line_with_discount(
                1,
                Money::from_paise(cumulative_gross),
                0,
                input.discount_bp,
            )
            .map_err(|_| invalid("discount"))?;
            let discount = cumulative
                .discount
                .paise()
                .checked_sub(previous_discount)
                .ok_or_else(|| invalid("discount"))?;
            previous_discount = cumulative.discount.paise();
            let net = gross
                .checked_sub(discount)
                .ok_or_else(|| invalid("line net"))?;
            let mut split = tax_inclusive_line_with_place(
                1,
                Money::from_paise(net),
                input.gst_rate_percent,
                0,
                input.inter_state,
            )
            .map_err(|_| invalid("line amounts or GST rate"))?;
            split.gross = Money::from_paise(gross);
            split.discount = Money::from_paise(discount);
            totals[index] = Some(split);
        }
    }

    totals
        .into_iter()
        .map(|total| total.ok_or_else(|| invalid("line totals")))
        .collect()
}

fn optional_nonnegative(value: &Value, key: &str) -> Result<i64, CloudError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(number)) => number
            .as_i64()
            .filter(|number| *number >= 0)
            .ok_or_else(|| invalid(key)),
        _ => Err(invalid(key)),
    }
}

fn optional_text<'a>(value: &'a Value, key: &str) -> Result<Option<&'a str>, CloudError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        _ => Err(invalid(key)),
    }
}

fn validate_medicine(value: &Value) -> Result<(), CloudError> {
    let schedule_code = text(value, "schedule")?;
    let draft = MedicineDraft {
        name: text(value, "name")?.to_owned(),
        generic_name: optional_text(value, "generic_name")?.map(str::to_owned),
        manufacturer: optional_text(value, "manufacturer")?.map(str::to_owned),
        strength: optional_text(value, "strength")?.map(str::to_owned),
        dosage_form: text(value, "dosage_form")?.to_owned(),
        schedule: DrugSchedule::from_code(schedule_code).ok_or_else(|| invalid("schedule"))?,
        hsn_code: text(value, "hsn_code")?.to_owned(),
        gst_rate_percent: u8::try_from(integer(value, "gst_rate_percent")?)
            .map_err(|_| invalid("gst_rate_percent"))?,
        pack: PackConfiguration {
            units_per_strip: positive(value, "units_per_strip")?,
            strips_per_box: positive(value, "strips_per_box")?,
        },
        reorder_level_units: nonnegative(value, "reorder_level_units")?,
        barcode: None,
    };
    draft
        .validate()
        .map_err(|error| invalid(&error.to_string()))?;
    validate_medicine_location(optional_text(value, "rack")?, optional_text(value, "bin")?)
        .map_err(|error| invalid(&error.to_string()))?;
    if value
        .get("ptr_per_unit_paise")
        .is_some_and(|ptr| !ptr.is_null())
    {
        nonnegative(value, "ptr_per_unit_paise")?;
    }
    match value.get("barcodes") {
        None | Some(Value::Null) => {}
        Some(Value::Array(codes)) => {
            for code in codes {
                let code = code.as_str().ok_or_else(|| invalid("barcode"))?;
                let mut with_barcode = draft.clone();
                with_barcode.barcode = Some(code.to_owned());
                with_barcode
                    .validate()
                    .map_err(|error| invalid(&error.to_string()))?;
            }
        }
        _ => return Err(invalid("barcodes")),
    }
    Ok(())
}

fn optional_money(value: &Value, key: &str) -> Result<Option<Money>, CloudError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => Ok(Some(Money::from_paise(nonnegative(value, key)?))),
    }
}

fn bool_value(value: &Value, key: &str) -> Result<bool, CloudError> {
    match value.get(key) {
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(Value::Number(number)) => number
            .as_i64()
            .map(|value| value != 0)
            .ok_or_else(|| invalid(key)),
        _ => Err(invalid(key)),
    }
}

fn validate_customer(value: &Value) -> Result<(), CloudError> {
    let draft = CustomerDraft {
        name: text(value, "name")?.to_owned(),
        phone: optional_text(value, "phone")?
            .unwrap_or_default()
            .to_owned(),
        address: optional_text(value, "address")?.map(str::to_owned),
        gstin: optional_text(value, "gstin")?.map(str::to_owned),
        kind: CustomerKind::from_code(text(value, "account_type")?)
            .ok_or_else(|| invalid("account_type"))?,
        trade_discount_bp: u16::try_from(nonnegative(value, "trade_discount_bp")?)
            .map_err(|_| invalid("trade_discount_bp"))?,
        credit_limit: optional_money(value, "credit_limit_paise")?,
        minimum_order: optional_money(value, "minimum_order_paise")?,
        is_active: bool_value(value, "is_active")?,
    };
    draft
        .validate()
        .map_err(|error| invalid(&error.to_string()))
}

fn validate_supplier(value: &Value) -> Result<(), CloudError> {
    let draft = SupplierDraft {
        name: text(value, "name")?.to_owned(),
        phone: optional_text(value, "phone")?.map(str::to_owned),
        gstin: optional_text(value, "gstin")?.map(str::to_owned),
    };
    draft
        .validate()
        .map_err(|error| invalid(&error.to_string()))
}

fn validate_doctor(value: &Value) -> Result<(), CloudError> {
    let draft = DoctorDraft {
        name: text(value, "name")?.to_owned(),
        registration_number: optional_text(value, "registration_number")?
            .unwrap_or_default()
            .to_owned(),
        specialty: optional_text(value, "specialty")?
            .unwrap_or_default()
            .to_owned(),
        phone: optional_text(value, "phone")?
            .unwrap_or_default()
            .to_owned(),
        commission_bp: u16::try_from(nonnegative(value, "commission_bp")?)
            .map_err(|_| invalid("commission_bp"))?,
        is_active: bool_value(value, "is_active")?,
    };
    draft
        .validate()
        .map_err(|error| invalid(&error.to_string()))
}

fn validate_batch(value: &Value) -> Result<(), CloudError> {
    text(value, "batch_id")?;
    text(value, "medicine_id")?;
    text(value, "batch_number")?;
    BusinessDate::parse(text(value, "expiry")?).map_err(|_| invalid("expiry"))?;
    BusinessDate::parse(text(value, "received_on")?).map_err(|_| invalid("received_on"))?;
    nonnegative(value, "units_received")?;
    nonnegative(value, "unit_cost_paise")?;
    positive(value, "mrp_per_unit_paise")?;
    Ok(())
}

fn validate_stock_receipt(value: &Value) -> Result<(), CloudError> {
    text(value, "medicine_id")?;
    text(value, "batch_id")?;
    text(value, "batch_number")?;
    BusinessDate::parse(text(value, "expiry")?).map_err(|_| invalid("expiry"))?;
    BusinessDate::parse(text(value, "received_on")?).map_err(|_| invalid("received_on"))?;
    positive(value, "units")?;
    nonnegative(value, "unit_cost_paise")?;
    positive(value, "mrp_paise")?;
    nonnegative(value, "units_on_hand")?;
    Ok(())
}

fn validate_customer_payment(value: &Value) -> Result<(), CloudError> {
    text(value, "customer_id")?;
    positive(value, "amount_paise")?;
    optional_text(value, "note")?;
    Ok(())
}

fn validate_supplier_payment(value: &Value) -> Result<(), CloudError> {
    text(value, "supplier_id")?;
    positive(value, "amount_paise")?;
    payment_mode_code(value)?;
    BusinessDate::parse(text(value, "paid_on")?).map_err(|_| invalid("paid_on"))?;
    optional_text(value, "purchase_order_id")?;
    optional_text(value, "po_number")?;
    optional_text(value, "reference")?;
    optional_text(value, "notes")?;
    Ok(())
}

fn validate_doctor_payout(value: &Value) -> Result<(), CloudError> {
    text(value, "doctor_id")?;
    positive(value, "amount_paise")?;
    payment_mode_code(value)?;
    BusinessDate::parse(text(value, "paid_on")?).map_err(|_| invalid("paid_on"))?;
    optional_text(value, "reference")?;
    optional_text(value, "note")?;
    Ok(())
}

fn validate_expense(value: &Value) -> Result<(), CloudError> {
    BusinessDate::parse(text(value, "business_date")?).map_err(|_| invalid("business_date"))?;
    if ![
        "rent",
        "salary",
        "utilities",
        "transport",
        "supplies",
        "maintenance",
        "other",
    ]
    .contains(&text(value, "category")?)
    {
        return Err(invalid("category"));
    }
    positive(value, "amount_paise")?;
    payment_mode_code(value)?;
    optional_text(value, "note")?;
    Ok(())
}

fn validate_expense_delete(value: &Value) -> Result<(), CloudError> {
    BusinessDate::parse(text(value, "business_date")?).map_err(|_| invalid("business_date"))?;
    Ok(())
}

fn validate_cash_reconciliation(value: &Value) -> Result<(), CloudError> {
    BusinessDate::parse(text(value, "ledger_date")?).map_err(|_| invalid("ledger_date"))?;
    nonnegative(value, "opening_cash_paise")?;
    nonnegative(value, "counted_cash_paise")?;
    nonnegative(value, "cash_sales_paise")?;
    nonnegative(value, "cash_refunds_paise")?;
    nonnegative(value, "cash_expenses_paise")?;
    nonnegative(value, "cash_supplier_payments_paise")?;
    integer(value, "expected_cash_paise")?;
    integer(value, "variance_paise")?;
    nonnegative(value, "reconciled_at")?;
    optional_text(value, "note")?;
    Ok(())
}

fn validate_promise_order(value: &Value) -> Result<(), CloudError> {
    text(value, "medicine_name")?;
    let quantity = integer(value, "quantity")?;
    if !(1..=9999).contains(&quantity) {
        return Err(invalid("quantity"));
    }
    if !["open", "fulfilled", "cancelled"].contains(&text(value, "status")?) {
        return Err(invalid("status"));
    }
    optional_text(value, "medicine_id")?;
    optional_text(value, "customer_id")?;
    optional_text(value, "customer_name")?;
    optional_text(value, "customer_phone")?;
    optional_text(value, "substitute_medicine_id")?;
    optional_text(value, "notes")?;
    optional_text(value, "fulfilled_invoice_number")?;
    match &value["fulfilled_at"] {
        Value::Null => Ok(()),
        Value::Number(number) if number.as_i64().is_some_and(|v| v >= 0) => Ok(()),
        _ => Err(invalid("fulfilled_at")),
    }
}

fn validate_transfer_line(line: &Value, received: bool) -> Result<(), CloudError> {
    text(line, "id")?;
    text(line, "medicine_name")?;
    text(line, "dosage_form")?;
    if !["general", "h", "h1", "x"].contains(&text(line, "schedule")?) {
        return Err(invalid("schedule"));
    }
    text(line, "hsn_code")?;
    if ![0, 5, 12, 18].contains(&integer(line, "gst_rate")?) {
        return Err(invalid("gst_rate"));
    }
    positive(line, "units_per_strip")?;
    positive(line, "strips_per_box")?;
    nonnegative(line, "reorder_level_units")?;
    text(line, "batch_number")?;
    BusinessDate::parse(text(line, "expiry_date")?).map_err(|_| invalid("expiry_date"))?;
    nonnegative(line, "cost_per_unit_paise")?;
    nonnegative(line, "mrp_per_unit_paise")?;
    optional_text(line, "generic_name")?;
    optional_text(line, "manufacturer")?;
    optional_text(line, "strength")?;
    optional_text(line, "rack")?;
    optional_text(line, "bin")?;
    if received {
        positive(line, "received_units")?;
        text(line, "medicine_id")?;
        text(line, "batch_id")?;
        BusinessDate::parse(text(line, "received_on")?).map_err(|_| invalid("received_on"))?;
    } else {
        text(line, "source_medicine_id")?;
        text(line, "source_batch_id")?;
        positive(line, "units")?;
    }
    Ok(())
}

fn validate_transfer_create(value: &Value) -> Result<(), CloudError> {
    text(value, "transfer_number")?;
    text(value, "from_branch_id")?;
    text(value, "to_branch_id")?;
    if text(value, "status")? != "in_transit" {
        return Err(invalid("status"));
    }
    optional_text(value, "notes")?;
    for line in lines(value)? {
        validate_transfer_line(line, false)?;
    }
    Ok(())
}

fn validate_transfer_update(value: &Value) -> Result<(), CloudError> {
    text(value, "transfer_number")?;
    text(value, "from_branch_id")?;
    text(value, "to_branch_id")?;
    match text(value, "status")? {
        "cancelled" => {
            for line in lines(value)? {
                text(line, "id")?;
                nonnegative(line, "restore_units")?;
            }
            Ok(())
        }
        "in_transit" | "received" => {
            nonnegative(value, "received_at")?;
            for line in lines(value)? {
                validate_transfer_line(line, true)?;
            }
            Ok(())
        }
        _ => Err(invalid("status")),
    }
}

/// Supplier and doctor payouts settle outside the till, so their modes are
/// the cash/bank/upi set rather than the sale payment modes.
fn payment_mode_code(value: &Value) -> Result<(), CloudError> {
    if ["cash", "bank", "upi"].contains(&text(value, "mode")?) {
        Ok(())
    } else {
        Err(invalid("mode"))
    }
}

fn validate_audit(value: &Value) -> Result<(), CloudError> {
    BusinessDate::parse(text(value, "audit_date")?).map_err(|_| invalid("audit_date"))?;
    let mut total = 0_i64;
    let mut batches = std::collections::HashSet::new();
    for line in lines(value)? {
        text(line, "medicine_id")?;
        text(line, "batch_number")?;
        if !batches.insert(text(line, "batch_id")?) {
            return Err(invalid("duplicate audit batch"));
        }
        let variance = nonnegative(line, "counted_units")?
            .checked_sub(nonnegative(line, "system_units")?)
            .ok_or_else(|| invalid("audit variance"))?;
        if integer(line, "variance")? != variance {
            return Err(invalid("audit variance"));
        }
        total = total
            .checked_add(variance)
            .ok_or_else(|| invalid("audit total variance"))?;
    }
    if integer(value, "total_variance")? != total {
        return Err(invalid("audit total variance"));
    }
    Ok(())
}

fn match_amounts(
    value: &Value,
    taxable: i64,
    cgst: i64,
    sgst: i64,
    igst: i64,
    total: i64,
) -> Result<(), CloudError> {
    for (field, expected) in [
        ("taxable_paise", taxable),
        ("cgst_paise", cgst),
        ("sgst_paise", sgst),
        ("total_paise", total),
    ] {
        if integer(value, field)? != expected {
            return Err(invalid(field));
        }
    }
    if optional_nonnegative(value, "igst_paise")? != igst {
        return Err(invalid("igst_paise"));
    }
    Ok(())
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, CloudError> {
    value[key]
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.len() <= 500)
        .ok_or_else(|| invalid(key))
}

fn integer(value: &Value, key: &str) -> Result<i64, CloudError> {
    value[key].as_i64().ok_or_else(|| invalid(key))
}

fn nonnegative(value: &Value, key: &str) -> Result<i64, CloudError> {
    let number = integer(value, key)?;
    if number < 0 {
        return Err(invalid(key));
    }
    Ok(number)
}

fn positive(value: &Value, key: &str) -> Result<i64, CloudError> {
    let number = integer(value, key)?;
    if number <= 0 {
        return Err(invalid(key));
    }
    Ok(number)
}

fn lines(value: &Value) -> Result<&Vec<Value>, CloudError> {
    value["lines"]
        .as_array()
        .filter(|lines| !lines.is_empty() && lines.len() <= 1000)
        .ok_or_else(|| invalid("lines requires 1 to 1000 items"))
}

// Values are bound as JSON and projected by SQLite, after domain validation.
// The PostgreSQL DDL mirrors the resulting tables, not these SQLite statements.
pub(crate) async fn insert(
    transaction: &mut Transaction<'_, Sqlite>,
    event: &SyncEvent,
) -> Result<(), CloudError> {
    if event.entity_type == "expense" && event.operation == "delete" {
        sqlx::query(EXPENSE_DELETE)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
        return Ok(());
    }
    let statement = match event.entity_type.as_str() {
        "invoice" => INVOICE,
        "customer_return" => CUSTOMER_RETURN,
        "supplier_return" => SUPPLIER_RETURN,
        "stock_audit" => STOCK_AUDIT,
        "purchase_bill" => PURCHASE_BILL,
        "medicine" => MEDICINE,
        "customer" => CUSTOMER,
        "supplier" => SUPPLIER,
        "doctor" => DOCTOR,
        "batch" => BATCH,
        "customer_payment" => CUSTOMER_PAYMENT,
        "customer_opening_balance" => CUSTOMER_OPENING,
        "supplier_payment" => SUPPLIER_PAYMENT_ROW,
        "doctor_payout" => DOCTOR_PAYOUT_ROW,
        "expense" => EXPENSE_ROW,
        "cash_reconciliation" => CASH_RECONCILIATION,
        "promise_order" => PROMISE_ORDER,
        "stock_transfer" => STOCK_TRANSFER,
        // Stock receipts are envelope-only in the cloud (the batch master
        // carries the lot); pull delivers them for live stock-in apply.
        "stock_receipt" => return Ok(()),
        _ => return Err(invalid("unsupported entity")),
    };
    sqlx::query(statement)
        .bind(&event.tenant_id)
        .bind(&event.entity_id)
        .bind(&event.branch_id)
        .bind(&event.terminal_id)
        .bind(&event.payload_json)
        .execute(&mut **transaction)
        .await?;
    insert_side_effects(transaction, event).await
}

async fn insert_side_effects(
    transaction: &mut Transaction<'_, Sqlite>,
    event: &SyncEvent,
) -> Result<(), CloudError> {
    if event.entity_type == "invoice" {
        sqlx::query(INVOICE_ITEMS)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .bind(&event.payload_json)
            .execute(&mut **transaction)
            .await?;
        sqlx::query(INVOICE_TENDERS)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .bind(&event.payload_json)
            .execute(&mut **transaction)
            .await?;
        // Legacy payloads without tenders keep the single payment row;
        // split payloads are represented by cloud_invoice_tenders instead.
        sqlx::query("INSERT INTO cloud_payments (tenant_id, invoice_id, payment_mode, amount_paise, created_at)
            SELECT tenant_id, id, payment_mode, total_paise, created_at FROM cloud_invoices
            WHERE tenant_id = ? AND id = ? AND json_extract(?3, '$.tenders') IS NULL")
            .bind(&event.tenant_id).bind(&event.entity_id).bind(&event.payload_json).execute(&mut **transaction).await?;
        sqlx::query("UPDATE cloud_invoices SET event_id = ? WHERE tenant_id = ? AND id = ?")
            .bind(&event.event_id)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
    } else if event.entity_type == "purchase_bill" {
        sqlx::query(PURCHASE_BILL_LINES)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .bind(&event.payload_json)
            .execute(&mut **transaction)
            .await?;
        sqlx::query("UPDATE cloud_purchase_bills SET event_id = ? WHERE tenant_id = ? AND id = ?")
            .bind(&event.event_id)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
    } else if matches!(
        event.entity_type.as_str(),
        "medicine" | "customer" | "supplier" | "doctor" | "batch"
    ) {
        insert_master_side_effects(transaction, event).await?;
    } else if event.entity_type == "stock_audit" {
        sqlx::query(STOCK_ADJUSTMENTS)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .bind(&event.payload_json)
            .execute(&mut **transaction)
            .await?;
    } else if matches!(
        event.entity_type.as_str(),
        "customer_payment"
            | "customer_opening_balance"
            | "supplier_payment"
            | "doctor_payout"
            | "expense"
            | "promise_order"
    ) {
        let statement = match event.entity_type.as_str() {
            "customer_payment" | "customer_opening_balance" => CUSTOMER_PAYMENTS_EVENT_ID,
            "supplier_payment" => SUPPLIER_PAYMENTS_EVENT_ID,
            "expense" => EXPENSES_EVENT_ID,
            "promise_order" => PROMISE_ORDER_EVENT_ID,
            _ => DOCTOR_PAYOUTS_EVENT_ID,
        };
        sqlx::query(statement)
            .bind(&event.event_id)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
    } else if event.entity_type == "stock_transfer" {
        transfer_cloud_lines(transaction, event).await?;
    } else if event.entity_type == "cash_reconciliation" {
        sqlx::query(
            "UPDATE cloud_cash_reconciliations SET event_id = ?
             WHERE tenant_id = ? AND branch_id = ? AND ledger_date = json_extract(?4, '$.ledger_date')",
        )
        .bind(&event.event_id)
        .bind(&event.tenant_id)
        .bind(&event.branch_id)
        .bind(&event.payload_json)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

async fn transfer_cloud_lines(
    transaction: &mut Transaction<'_, Sqlite>,
    event: &SyncEvent,
) -> Result<(), CloudError> {
    let value: Value = serde_json::from_str(&event.payload_json).map_err(|_| invalid("payload"))?;
    sqlx::query(
        "UPDATE cloud_stock_transfers SET status = ?, event_id = ?
         WHERE tenant_id = ? AND id = ?",
    )
    .bind(value["status"].as_str().unwrap_or_default())
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.entity_id)
    .execute(&mut **transaction)
    .await?;
    let lines = value["lines"].as_array().cloned().unwrap_or_default();
    if event.operation == "create" {
        for line in &lines {
            sqlx::query(
                "INSERT OR IGNORE INTO cloud_stock_transfer_lines
                    (tenant_id, id, transfer_id, source_medicine_id, source_batch_id, medicine_name,
                     batch_number, expiry_date, units, received_units, cost_per_unit_paise, mrp_per_unit_paise)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?)",
            )
            .bind(&event.tenant_id)
            .bind(line["id"].as_str().unwrap_or_default())
            .bind(&event.entity_id)
            .bind(line["source_medicine_id"].as_str().unwrap_or_default())
            .bind(line["source_batch_id"].as_str().unwrap_or_default())
            .bind(line["medicine_name"].as_str().unwrap_or_default())
            .bind(line["batch_number"].as_str().unwrap_or_default())
            .bind(line["expiry_date"].as_str().unwrap_or_default())
            .bind(line["units"].as_i64().unwrap_or_default())
            .bind(line["cost_per_unit_paise"].as_i64().unwrap_or_default())
            .bind(line["mrp_per_unit_paise"].as_i64().unwrap_or_default())
            .execute(&mut **transaction)
            .await?;
        }
    } else if value["status"].as_str() != Some("cancelled") {
        for line in &lines {
            sqlx::query(
                "UPDATE cloud_stock_transfer_lines
                 SET received_units = received_units + ?
                 WHERE tenant_id = ? AND id = ?",
            )
            .bind(line["received_units"].as_i64().unwrap_or_default())
            .bind(&event.tenant_id)
            .bind(line["id"].as_str().unwrap_or_default())
            .execute(&mut **transaction)
            .await?;
        }
    }
    Ok(())
}

const STOCK_TRANSFER: &str = "INSERT OR IGNORE INTO cloud_stock_transfers
    (tenant_id, id, branch_id, terminal_id, event_id, transfer_number, from_branch_id, to_branch_id, status, notes, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.transfer_number'), json_extract(?5, '$.from_branch_id'),
     json_extract(?5, '$.to_branch_id'), json_extract(?5, '$.status'), json_extract(?5, '$.notes'),
     json_extract(?5, '$.created_at')";

const INVOICE: &str = "INSERT INTO cloud_invoices
    (tenant_id, id, branch_id, terminal_id, event_id, invoice_number, payment_mode, taxable_paise,
     cgst_paise, sgst_paise, igst_paise, round_off_paise, total_paise, loyalty_points_earned,
     loyalty_points_redeemed, loyalty_discount_paise, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.invoice_number'), json_extract(?5, '$.payment_mode'),
     json_extract(?5, '$.taxable_paise'), json_extract(?5, '$.cgst_paise'), json_extract(?5, '$.sgst_paise'),
     COALESCE(json_extract(?5, '$.igst_paise'), 0), json_extract(?5, '$.round_off_paise'), json_extract(?5, '$.total_paise'),
     COALESCE(json_extract(?5, '$.loyalty_points_earned'), 0),
     COALESCE(json_extract(?5, '$.loyalty_points_redeemed'), 0),
     COALESCE(json_extract(?5, '$.loyalty_discount_paise'), 0),
     json_extract(?5, '$.created_at')";

const CUSTOMER: &str = "INSERT INTO cloud_customers
    (tenant_id, id, branch_id, terminal_id, event_id, name, phone, address, gstin, account_type,
     trade_discount_bp, credit_limit_paise, minimum_order_paise, is_active, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.name'), COALESCE(json_extract(?5, '$.phone'), ''),
     json_extract(?5, '$.address'), json_extract(?5, '$.gstin'), json_extract(?5, '$.account_type'),
     json_extract(?5, '$.trade_discount_bp'), json_extract(?5, '$.credit_limit_paise'),
     json_extract(?5, '$.minimum_order_paise'),
     CASE WHEN json_extract(?5, '$.is_active') IN (1, true) THEN 1 ELSE 0 END,
     json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, id) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     name = excluded.name, phone = excluded.phone, address = excluded.address, gstin = excluded.gstin,
     account_type = excluded.account_type, trade_discount_bp = excluded.trade_discount_bp,
     credit_limit_paise = excluded.credit_limit_paise, minimum_order_paise = excluded.minimum_order_paise,
     is_active = excluded.is_active";

const SUPPLIER: &str = "INSERT INTO cloud_suppliers
    (tenant_id, id, branch_id, terminal_id, event_id, name, phone, gstin, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.name'), json_extract(?5, '$.phone'),
     json_extract(?5, '$.gstin'), json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, id) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     name = excluded.name, phone = excluded.phone, gstin = excluded.gstin";

const DOCTOR: &str = "INSERT INTO cloud_doctors
    (tenant_id, id, branch_id, terminal_id, event_id, name, registration_number, specialty, phone,
     commission_bp, is_active, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.name'),
     COALESCE(json_extract(?5, '$.registration_number'), ''), COALESCE(json_extract(?5, '$.specialty'), ''),
     COALESCE(json_extract(?5, '$.phone'), ''), json_extract(?5, '$.commission_bp'),
     CASE WHEN json_extract(?5, '$.is_active') IN (1, true) THEN 1 ELSE 0 END,
     json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, id) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     name = excluded.name, registration_number = excluded.registration_number,
     specialty = excluded.specialty, phone = excluded.phone, commission_bp = excluded.commission_bp,
     is_active = excluded.is_active";

async fn insert_master_side_effects(
    transaction: &mut Transaction<'_, Sqlite>,
    event: &SyncEvent,
) -> Result<(), CloudError> {
    if event.entity_type == "medicine" {
        sqlx::query("UPDATE cloud_medicines SET event_id = ? WHERE tenant_id = ? AND id = ?")
            .bind(&event.event_id)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
        sqlx::query("DELETE FROM cloud_medicine_barcodes WHERE tenant_id = ? AND medicine_id = ?")
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
        sqlx::query(
            "INSERT INTO cloud_medicine_barcodes (tenant_id, medicine_id, barcode)
             SELECT ?1, ?2, value FROM json_each(?3, '$.barcodes')",
        )
        .bind(&event.tenant_id)
        .bind(&event.entity_id)
        .bind(&event.payload_json)
        .execute(&mut **transaction)
        .await?;
        return Ok(());
    }
    if event.entity_type == "batch" {
        sqlx::query("UPDATE cloud_batches SET event_id = ? WHERE tenant_id = ? AND id = ?")
            .bind(&event.event_id)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
        return Ok(());
    }
    let table = match event.entity_type.as_str() {
        "customer" => "cloud_customers",
        "supplier" => "cloud_suppliers",
        _ => "cloud_doctors",
    };
    sqlx::query(&format!(
        "UPDATE {table} SET event_id = ? WHERE tenant_id = ? AND id = ?"
    ))
    .bind(&event.event_id)
    .bind(&event.tenant_id)
    .bind(&event.entity_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

const EXPENSE_ROW: &str = "INSERT INTO cloud_expenses
    (tenant_id, id, branch_id, terminal_id, event_id, business_date, category, amount_paise, mode, note, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.business_date'), json_extract(?5, '$.category'),
     json_extract(?5, '$.amount_paise'), json_extract(?5, '$.mode'), json_extract(?5, '$.note'),
     json_extract(?5, '$.created_at')";

const EXPENSE_DELETE: &str = "DELETE FROM cloud_expenses WHERE tenant_id = ? AND id = ?";

const EXPENSES_EVENT_ID: &str =
    "UPDATE cloud_expenses SET event_id = ? WHERE tenant_id = ? AND id = ?";

const CASH_RECONCILIATION: &str = "INSERT INTO cloud_cash_reconciliations
    (tenant_id, id, branch_id, terminal_id, event_id, ledger_date, opening_cash_paise, counted_cash_paise,
     note, cash_sales_paise, cash_refunds_paise, cash_expenses_paise, cash_supplier_payments_paise,
     expected_cash_paise, variance_paise, reconciled_at, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.ledger_date'), json_extract(?5, '$.opening_cash_paise'),
     json_extract(?5, '$.counted_cash_paise'), json_extract(?5, '$.note'), json_extract(?5, '$.cash_sales_paise'),
     json_extract(?5, '$.cash_refunds_paise'), json_extract(?5, '$.cash_expenses_paise'),
     json_extract(?5, '$.cash_supplier_payments_paise'), json_extract(?5, '$.expected_cash_paise'),
     json_extract(?5, '$.variance_paise'), json_extract(?5, '$.reconciled_at'), json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, branch_id, ledger_date) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     opening_cash_paise = excluded.opening_cash_paise, counted_cash_paise = excluded.counted_cash_paise,
     note = excluded.note, cash_sales_paise = excluded.cash_sales_paise,
     cash_refunds_paise = excluded.cash_refunds_paise, cash_expenses_paise = excluded.cash_expenses_paise,
     cash_supplier_payments_paise = excluded.cash_supplier_payments_paise,
     expected_cash_paise = excluded.expected_cash_paise, variance_paise = excluded.variance_paise,
     reconciled_at = excluded.reconciled_at, created_at = excluded.created_at";

const PROMISE_ORDER: &str = "INSERT INTO cloud_promise_orders
    (tenant_id, id, branch_id, terminal_id, event_id, medicine_id, medicine_name, quantity, customer_id,
     customer_name, customer_phone, substitute_medicine_id, status, notes, fulfilled_invoice_number,
     fulfilled_at, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.medicine_id'), json_extract(?5, '$.medicine_name'),
     json_extract(?5, '$.quantity'), json_extract(?5, '$.customer_id'), json_extract(?5, '$.customer_name'),
     json_extract(?5, '$.customer_phone'), json_extract(?5, '$.substitute_medicine_id'),
     json_extract(?5, '$.status'), json_extract(?5, '$.notes'),
     json_extract(?5, '$.fulfilled_invoice_number'), json_extract(?5, '$.fulfilled_at'),
     json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, id) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     medicine_id = excluded.medicine_id, medicine_name = excluded.medicine_name,
     quantity = excluded.quantity, customer_id = excluded.customer_id,
     customer_name = excluded.customer_name, customer_phone = excluded.customer_phone,
     substitute_medicine_id = excluded.substitute_medicine_id, status = excluded.status,
     notes = excluded.notes, fulfilled_invoice_number = excluded.fulfilled_invoice_number,
     fulfilled_at = excluded.fulfilled_at";

const PROMISE_ORDER_EVENT_ID: &str =
    "UPDATE cloud_promise_orders SET event_id = ? WHERE tenant_id = ? AND id = ?";

const CUSTOMER_PAYMENT: &str = "INSERT INTO cloud_customer_payments
    (tenant_id, id, branch_id, terminal_id, event_id, customer_id, kind, amount_paise, note, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.customer_id'), 'payment',
     json_extract(?5, '$.amount_paise'), json_extract(?5, '$.note'), json_extract(?5, '$.created_at')";

const CUSTOMER_OPENING: &str = "INSERT INTO cloud_customer_payments
    (tenant_id, id, branch_id, terminal_id, event_id, customer_id, kind, amount_paise, note, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.customer_id'), 'opening',
     json_extract(?5, '$.amount_paise'), json_extract(?5, '$.note'), json_extract(?5, '$.created_at')";

const SUPPLIER_PAYMENT_ROW: &str = "INSERT INTO cloud_supplier_payments
    (tenant_id, id, branch_id, terminal_id, event_id, supplier_id, purchase_order_id, po_number,
     amount_paise, mode, reference, paid_on, notes, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.supplier_id'), json_extract(?5, '$.purchase_order_id'),
     json_extract(?5, '$.po_number'), json_extract(?5, '$.amount_paise'), json_extract(?5, '$.mode'),
     json_extract(?5, '$.reference'), json_extract(?5, '$.paid_on'), json_extract(?5, '$.notes'),
     json_extract(?5, '$.created_at')";

const DOCTOR_PAYOUT_ROW: &str = "INSERT INTO cloud_doctor_payouts
    (tenant_id, id, branch_id, terminal_id, event_id, doctor_id, amount_paise, mode, reference, note,
     paid_on, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.doctor_id'), json_extract(?5, '$.amount_paise'),
     json_extract(?5, '$.mode'), json_extract(?5, '$.reference'), json_extract(?5, '$.note'),
     json_extract(?5, '$.paid_on'), json_extract(?5, '$.created_at')";

const CUSTOMER_PAYMENTS_EVENT_ID: &str =
    "UPDATE cloud_customer_payments SET event_id = ? WHERE tenant_id = ? AND id = ?";

const SUPPLIER_PAYMENTS_EVENT_ID: &str =
    "UPDATE cloud_supplier_payments SET event_id = ? WHERE tenant_id = ? AND id = ?";

const DOCTOR_PAYOUTS_EVENT_ID: &str =
    "UPDATE cloud_doctor_payouts SET event_id = ? WHERE tenant_id = ? AND id = ?";

const BATCH: &str = "INSERT INTO cloud_batches
    (tenant_id, id, branch_id, terminal_id, event_id, medicine_id, batch_number, expiry,
     received_on, units_received, unit_cost_paise, mrp_per_unit_paise, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.medicine_id'), json_extract(?5, '$.batch_number'),
     json_extract(?5, '$.expiry'), json_extract(?5, '$.received_on'), json_extract(?5, '$.units_received'),
     json_extract(?5, '$.unit_cost_paise'), json_extract(?5, '$.mrp_per_unit_paise'), json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, id) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     medicine_id = excluded.medicine_id, batch_number = excluded.batch_number, expiry = excluded.expiry,
     received_on = MIN(cloud_batches.received_on, excluded.received_on),
     units_received = excluded.units_received, unit_cost_paise = excluded.unit_cost_paise,
     mrp_per_unit_paise = excluded.mrp_per_unit_paise";

const MEDICINE: &str = "INSERT INTO cloud_medicines
    (tenant_id, id, branch_id, terminal_id, event_id, name, generic_name, manufacturer, strength,
     dosage_form, schedule, hsn_code, gst_rate_percent, units_per_strip, strips_per_box,
     reorder_level_units, rack, bin, ptr_per_unit_paise, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.name'), json_extract(?5, '$.generic_name'),
     json_extract(?5, '$.manufacturer'), json_extract(?5, '$.strength'), json_extract(?5, '$.dosage_form'),
     json_extract(?5, '$.schedule'), json_extract(?5, '$.hsn_code'), json_extract(?5, '$.gst_rate_percent'),
     json_extract(?5, '$.units_per_strip'), json_extract(?5, '$.strips_per_box'),
     json_extract(?5, '$.reorder_level_units'), json_extract(?5, '$.rack'), json_extract(?5, '$.bin'),
     json_extract(?5, '$.ptr_per_unit_paise'), json_extract(?5, '$.created_at')
    ON CONFLICT(tenant_id, id) DO UPDATE SET
     branch_id = excluded.branch_id, terminal_id = excluded.terminal_id, event_id = excluded.event_id,
     name = excluded.name, generic_name = excluded.generic_name, manufacturer = excluded.manufacturer,
     strength = excluded.strength, dosage_form = excluded.dosage_form, schedule = excluded.schedule,
     hsn_code = excluded.hsn_code, gst_rate_percent = excluded.gst_rate_percent,
     units_per_strip = excluded.units_per_strip, strips_per_box = excluded.strips_per_box,
     reorder_level_units = excluded.reorder_level_units, rack = excluded.rack, bin = excluded.bin,
     ptr_per_unit_paise = excluded.ptr_per_unit_paise";

const PURCHASE_BILL: &str = "INSERT INTO cloud_purchase_bills
    (tenant_id, id, branch_id, terminal_id, event_id, supplier_id, invoice_number, invoice_date,
     taxable_paise, tax_paise, grand_total_paise, created_at)
    SELECT ?1, ?2, ?3, ?4, '', json_extract(?5, '$.supplier_id'), json_extract(?5, '$.invoice_number'),
     json_extract(?5, '$.invoice_date'), json_extract(?5, '$.total_paise'), json_extract(?5, '$.tax_paise'),
     json_extract(?5, '$.grand_total_paise'), json_extract(?5, '$.created_at')";

const PURCHASE_BILL_LINES: &str = "INSERT INTO cloud_purchase_bill_lines
    (tenant_id, purchase_bill_id, line_index, medicine_id, batch_id, medicine_name, batch_number, expiry,
     units, free_units, unit_cost_paise, mrp_paise, gst_rate_percent, taxable_paise, cgst_paise,
     sgst_paise, igst_paise, total_paise)
    SELECT ?1, ?2, key, json_extract(value, '$.medicine_id'), json_extract(value, '$.batch_id'),
     json_extract(value, '$.medicine_name'), json_extract(value, '$.batch_number'), json_extract(value, '$.expiry'),
     json_extract(value, '$.units'), COALESCE(json_extract(value, '$.free_units'), 0),
     json_extract(value, '$.unit_cost_paise'), json_extract(value, '$.mrp_paise'), json_extract(value, '$.gst_rate'),
     json_extract(value, '$.taxable_paise'), json_extract(value, '$.cgst_paise'), json_extract(value, '$.sgst_paise'),
     json_extract(value, '$.igst_paise'), json_extract(value, '$.line_total_paise')
    FROM json_each(?3, '$.lines')";

const INVOICE_TENDERS: &str = "INSERT INTO cloud_invoice_tenders
    (tenant_id, invoice_id, position, mode, amount_paise)
    SELECT ?1, ?2, key, json_extract(value, '$.mode'), json_extract(value, '$.amount_paise')
    FROM json_each(?3, '$.tenders')";

const INVOICE_ITEMS: &str = "INSERT INTO cloud_invoice_items
    (tenant_id, invoice_id, line_index, medicine_id, batch_id, medicine_name, hsn_code, batch_number, expiry,
     units, free_units, unit_price_paise, gst_rate_percent, taxable_paise, cgst_paise, sgst_paise, igst_paise, total_paise, cost_per_unit_paise)
    SELECT ?1, ?2, key, json_extract(value, '$.medicine_id'), json_extract(value, '$.batch_id'),
     json_extract(value, '$.medicine_name'), json_extract(value, '$.hsn_code'), json_extract(value, '$.batch_number'),
     json_extract(value, '$.expiry'), json_extract(value, '$.units'),
     COALESCE(json_extract(value, '$.free_units'), 0),
     json_extract(value, '$.unit_price_paise'),
     json_extract(value, '$.gst_rate_percent'), json_extract(value, '$.taxable_paise'), json_extract(value, '$.cgst_paise'),
     json_extract(value, '$.sgst_paise'), COALESCE(json_extract(value, '$.igst_paise'), 0), json_extract(value, '$.total_paise'), json_extract(value, '$.cost_per_unit_paise')
    FROM json_each(?3, '$.lines')";

const CUSTOMER_RETURN: &str = "INSERT INTO cloud_customer_returns
    (tenant_id, id, branch_id, terminal_id, invoice_id, credit_note_number, invoice_line_id, medicine_id, batch_id,
     units, taxable_paise, cgst_paise, sgst_paise, igst_paise, round_off_paise, total_paise, payload_json, created_at)
    SELECT ?1, ?2, ?3, ?4, json_extract(?5, '$.invoice_id'), json_extract(?5, '$.credit_note_number'),
     json_extract(?5, '$.invoice_line_id'), json_extract(?5, '$.medicine_id'), json_extract(?5, '$.batch_id'),
     json_extract(?5, '$.units'), json_extract(?5, '$.taxable_paise'), json_extract(?5, '$.cgst_paise'),
     json_extract(?5, '$.sgst_paise'), COALESCE(json_extract(?5, '$.igst_paise'), 0), json_extract(?5, '$.round_off_paise'), json_extract(?5, '$.total_paise'),
     ?5, json_extract(?5, '$.created_at')";

const SUPPLIER_RETURN: &str = "INSERT INTO cloud_supplier_returns
    (tenant_id, id, branch_id, terminal_id, medicine_id, batch_id, batch_number, units, units_on_hand, payload_json, created_at)
    SELECT ?1, ?2, ?3, ?4, json_extract(?5, '$.medicine_id'), json_extract(?5, '$.batch_id'), json_extract(?5, '$.batch_number'),
     json_extract(?5, '$.units'), json_extract(?5, '$.units_on_hand'), ?5, json_extract(?5, '$.created_at')";

const STOCK_AUDIT: &str = "INSERT INTO cloud_stock_audits
    (tenant_id, id, branch_id, terminal_id, audit_date, notes, total_variance, created_at)
    SELECT ?1, ?2, ?3, ?4, json_extract(?5, '$.audit_date'), json_extract(?5, '$.notes'),
     json_extract(?5, '$.total_variance'), json_extract(?5, '$.created_at')";

const STOCK_ADJUSTMENTS: &str = "INSERT INTO cloud_stock_adjustments
    (tenant_id, audit_id, line_index, medicine_id, batch_id, batch_number, system_units, counted_units, variance)
    SELECT ?1, ?2, key, json_extract(value, '$.medicine_id'), json_extract(value, '$.batch_id'),
     json_extract(value, '$.batch_number'), json_extract(value, '$.system_units'), json_extract(value, '$.counted_units'),
     json_extract(value, '$.variance') FROM json_each(?3, '$.lines')";
