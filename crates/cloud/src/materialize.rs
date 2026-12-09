use dzybills_domain::{
    BusinessDate, Money, PaymentMode, PurchaseBillDraft, PurchaseBillLineDraft, SyncEvent,
    invoice_totals, tax_inclusive_line_with_discount, tax_inclusive_line_with_place,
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
        let line = PurchaseBillLineDraft {
            medicine_id: bill_text(item, "medicine_id")?.to_owned(),
            units: integer(item, "units")?,
            unit_cost: Money::from_paise(integer(item, "unit_cost_paise")?),
            mrp: Money::from_paise(integer(item, "mrp_paise")?),
            batch_number: bill_text(item, "batch_number")?.to_owned(),
            expiry: BusinessDate::parse(bill_text(item, "expiry")?)
                .map_err(|_| invalid("expiry"))?,
            gst_rate_percent: 0,
            inter_state: false,
        };
        let total = line
            .line_total()
            .map_err(|error| invalid(&error.to_string()))?;
        if integer(item, "line_total_paise")? != total.paise() {
            return Err(invalid("purchase bill line total"));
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
    let mut totals = Vec::new();
    for line in lines(value)? {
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
        let total = line_totals(line)?;
        match_amounts(
            line,
            total.taxable.paise(),
            total.cgst.paise(),
            total.sgst.paise(),
            total.igst.paise(),
            total.total.paise(),
        )?;
        totals.push(total);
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

fn line_totals(value: &Value) -> Result<dzybills_domain::LineTotals, CloudError> {
    let rate = u8::try_from(integer(value, "gst_rate_percent")?)
        .map_err(|_| invalid("gst_rate_percent"))?;
    let units = positive(value, "units")?;
    let free_units = optional_nonnegative(value, "free_units")?;
    let paid_units = units
        .checked_sub(free_units)
        .filter(|units| *units >= 0)
        .ok_or_else(|| invalid("free units exceed line units"))?;
    let discount_bp = u16::try_from(optional_nonnegative(value, "discount_bp")?)
        .map_err(|_| invalid("discount_bp"))?;
    if discount_bp > 10_000 {
        return Err(invalid("discount_bp"));
    }
    if paid_units == 0 {
        // A buy-get allocation can leave a later batch with only free units.
        return Ok(dzybills_domain::LineTotals {
            gross: Money::ZERO,
            discount: Money::ZERO,
            taxable: Money::ZERO,
            cgst: Money::ZERO,
            sgst: Money::ZERO,
            igst: Money::ZERO,
            total: Money::ZERO,
        });
    }
    tax_inclusive_line_with_discount(
        paid_units,
        Money::from_paise(nonnegative(value, "unit_price_paise")?),
        rate,
        discount_bp,
    )
    .map_err(|_| invalid("line amounts or GST rate"))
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
    let statement = match event.entity_type.as_str() {
        "invoice" => INVOICE,
        "customer_return" => CUSTOMER_RETURN,
        "supplier_return" => SUPPLIER_RETURN,
        "stock_audit" => STOCK_AUDIT,
        // The immutable cloud_events snapshot is sufficient for purchase bill
        // push/pull. Purchase reporting projections are outside this workflow.
        "purchase_bill" => return Ok(()),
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
    if event.entity_type == "invoice" {
        sqlx::query(INVOICE_ITEMS)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .bind(&event.payload_json)
            .execute(&mut **transaction)
            .await?;
        sqlx::query("INSERT INTO cloud_payments (tenant_id, invoice_id, payment_mode, amount_paise, created_at)
            SELECT tenant_id, id, payment_mode, total_paise, created_at FROM cloud_invoices WHERE tenant_id = ? AND id = ?")
            .bind(&event.tenant_id).bind(&event.entity_id).execute(&mut **transaction).await?;
        sqlx::query("UPDATE cloud_invoices SET event_id = ? WHERE tenant_id = ? AND id = ?")
            .bind(&event.event_id)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .execute(&mut **transaction)
            .await?;
    } else if event.entity_type == "stock_audit" {
        sqlx::query(STOCK_ADJUSTMENTS)
            .bind(&event.tenant_id)
            .bind(&event.entity_id)
            .bind(&event.payload_json)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(())
}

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
