//! Phone-initiated customer returns with device-scoped idempotency.

use dzybills_domain::Permission;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::{BridgeError, State, invalid, now};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReturnRequest {
    client_return_id: String,
    invoice_number: String,
    invoice_line_id: String,
    units: i64,
    #[serde(default)]
    reason: Option<String>,
}

pub(crate) async fn lookup(state: &State, query: &str) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let invoice_number = single_query(query, "invoice_number")?;
    let detail = state
        .database
        .invoice_by_number(&invoice_number)
        .await?
        .ok_or_else(|| invalid("completed invoice not found in this branch"))?;
    Ok(json!({
        "invoice_number": detail.invoice.invoice_number,
        "customer_name": detail.invoice.customer_name,
        "lines": detail.lines.iter().map(|line| json!({
            "invoice_line_id": line.id,
            "medicine_name": line.medicine_name,
            "batch_number": line.batch_number,
            "expiry": line.expiry,
            "sold_units": line.sold_units,
            "returned_units": line.returned_units,
            "returnable_units": line.returnable_units,
            "unit_price_paise": line.unit_price.paise(),
            "line_total_paise": line.total.paise(),
            "gst_rate_percent": line.gst_rate_percent,
        })).collect::<Vec<_>>(),
    }))
}

pub(crate) async fn create(
    state: &State,
    device: &str,
    request: ReturnRequest,
) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let return_id = return_id(&request.client_return_id)?;
    if request.invoice_number.trim().is_empty() || request.invoice_number.len() > 100 {
        return Err(invalid("invoice_number is required"));
    }
    if request.invoice_line_id.trim().is_empty() || request.invoice_line_id.len() > 200 {
        return Err(invalid("invoice_line_id is required"));
    }
    if !(1..=9999).contains(&request.units) {
        return Err(invalid("units must be between 1 and 9999"));
    }
    if request
        .reason
        .as_deref()
        .is_some_and(|reason| reason.chars().count() > 200 || reason.contains(char::is_control))
    {
        return Err(invalid("reason must be at most 200 printable characters"));
    }
    let hash = request_hash(&request)?;
    let now = now()?;
    match reserve(state, device, return_id, &hash, now).await? {
        Reserved::Posted(value) => return Ok(value),
        Reserved::Fresh => {}
    }
    let result = state
        .database
        .create_sales_return(
            &request.invoice_number,
            &request.invoice_line_id,
            request.units,
            request.reason.as_deref(),
            Some(&state.actor),
        )
        .await;
    let returned = match result {
        Ok(returned) => returned,
        Err(error) => {
            release(state, device, return_id).await?;
            return Err(map_return_error(error));
        }
    };
    let value = json!({
        "ok": true,
        "client_return_id": return_id,
        "invoice_number": returned.invoice_number,
        "credit_note_number": returned.credit_note_number,
        "medicine_name": returned.medicine_name,
        "units": returned.units,
        "taxable_paise": returned.taxable.paise(),
        "cgst_paise": returned.cgst.paise(),
        "sgst_paise": returned.sgst.paise(),
        "igst_paise": returned.igst.paise(),
        "round_off_paise": returned.round_off.paise(),
        "total_paise": returned.total.paise(),
    });
    let response_json = serde_json::to_string(&value)
        .map_err(|_| BridgeError::Validation("return response could not be stored".to_owned()))?;
    complete(
        state,
        device,
        return_id,
        &returned.credit_note_number,
        &response_json,
        now,
    )
    .await?;
    Ok(value)
}

enum Reserved {
    Fresh,
    Posted(Value),
}

async fn reserve(
    state: &State,
    device: &str,
    return_id: &str,
    hash: &str,
    now: i64,
) -> Result<Reserved, BridgeError> {
    let c = &state.scope;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO mobile_returns
            (tenant_id, branch_id, terminal_id, device_id, client_return_id,
             request_hash, status, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, 'pending', ?, ?)",
    )
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(return_id)
    .bind(hash)
    .bind(now)
    .bind(now)
    .execute(state.database.pool())
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Reserved::Fresh);
    }
    let row = sqlx::query(
        "SELECT request_hash, status, response_json FROM mobile_returns
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
           AND device_id = ? AND client_return_id = ?",
    )
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(return_id)
    .fetch_optional(state.database.pool())
    .await?
    .ok_or_else(|| BridgeError::Conflict("return reservation disappeared".to_owned()))?;
    let stored_hash: String = row.try_get("request_hash")?;
    if stored_hash != hash {
        return Err(BridgeError::Conflict(
            "client_return_id was already used for a different return".to_owned(),
        ));
    }
    let status: String = row.try_get("status")?;
    if status == "posted" {
        let response: String = row.try_get("response_json")?;
        return serde_json::from_str(&response)
            .map(Reserved::Posted)
            .map_err(|_| BridgeError::Conflict("stored return response is invalid".to_owned()));
    }
    Err(BridgeError::Conflict(
        "this client_return_id is still being processed; check credit notes before retrying"
            .to_owned(),
    ))
}

async fn complete(
    state: &State,
    device: &str,
    return_id: &str,
    credit_note: &str,
    response: &str,
    now: i64,
) -> Result<(), BridgeError> {
    let c = &state.scope;
    let updated = sqlx::query(
        "UPDATE mobile_returns
         SET status = 'posted', credit_note_number = ?, response_json = ?, updated_at = ?
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
           AND device_id = ? AND client_return_id = ? AND status = 'pending'",
    )
    .bind(credit_note)
    .bind(response)
    .bind(now)
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(return_id)
    .execute(state.database.pool())
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(BridgeError::Conflict(
            "return posted but its idempotency row could not be completed".to_owned(),
        ));
    }
    Ok(())
}

async fn release(state: &State, device: &str, return_id: &str) -> Result<(), BridgeError> {
    let c = &state.scope;
    sqlx::query(
        "DELETE FROM mobile_returns
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
           AND device_id = ? AND client_return_id = ? AND status = 'pending'",
    )
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(return_id)
    .execute(state.database.pool())
    .await?;
    Ok(())
}

fn return_id(value: &str) -> Result<&str, BridgeError> {
    let value = value.trim();
    if !(8..=128).contains(&value.len())
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(invalid(
            "client_return_id must be 8-128 letters, digits, hyphens, or underscores",
        ));
    }
    Ok(value)
}

fn request_hash(request: &ReturnRequest) -> Result<String, BridgeError> {
    let bytes = serde_json::to_vec(request)
        .map_err(|_| BridgeError::Validation("return request could not be hashed".to_owned()))?;
    let digest = Sha256::digest(&bytes);
    let mut hash = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut hash, "{byte:02x}").map_err(|_| {
            BridgeError::Validation("return request hash could not be formatted".to_owned())
        })?;
    }
    Ok(hash)
}

fn single_query(query: &str, key: &str) -> Result<String, BridgeError> {
    let bytes = query.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'%'
            && (bytes.get(index + 1).is_none_or(|b| !b.is_ascii_hexdigit())
                || bytes.get(index + 2).is_none_or(|b| !b.is_ascii_hexdigit()))
        {
            return Err(BridgeError::BadRequest);
        }
    }
    let values: Vec<_> = url::form_urlencoded::parse(bytes).collect();
    if values.len() != 1
        || values[0].0 != key
        || values[0].1.is_empty()
        || values[0].1.chars().count() > 100
        || values[0].1.contains(char::is_control)
        || values[0].1.contains('\u{fffd}')
    {
        return Err(BridgeError::BadRequest);
    }
    Ok(values[0].1.to_string())
}

fn map_return_error(error: dzybills_storage::StorageError) -> BridgeError {
    use dzybills_storage::StorageError;
    match error {
        StorageError::Forbidden => BridgeError::Unauthorized,
        StorageError::InvoiceLineNotFound => invalid("invoice line not found on that bill"),
        StorageError::Billing(_) | StorageError::Inventory(_) => invalid(&error.to_string()),
        other => BridgeError::Storage(other),
    }
}
