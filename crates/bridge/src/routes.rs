use std::net::IpAddr;

use dzybills_domain::{
    BusinessDate, InventoryError, Money, Permission, StockAuditDraft, StockAuditLineDraft,
    StockReceipt,
};
use dzybills_storage::StorageError;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    BridgeError, State, auth::PairRequest, bills::BillRequest, http::Request, invalid, now,
};

pub(crate) async fn route(
    state: &State,
    peer: IpAddr,
    request: &Request,
) -> Result<Value, BridgeError> {
    if request.method == "GET" && request.target == "/v1/health" {
        sqlx::query("SELECT 1")
            .execute(state.database.pool())
            .await?;
        return Ok(json!({"status":"ok","version":"1"}));
    }
    if request.method == "POST" && request.target == "/v1/pair" {
        state.pairing_attempts.lock().await.attempt(peer)?;
        return state.pair(decode::<PairRequest>(request)?).await;
    }
    let token = request
        .headers
        .get("authorization")
        .and_then(|h| h.split_once(' '))
        .filter(|(scheme, token)| {
            scheme.eq_ignore_ascii_case("bearer")
                && !token.is_empty()
                && !token.contains(char::is_whitespace)
        })
        .map(|(_, token)| token)
        .ok_or(BridgeError::Unauthorized)?;
    let device = state.authenticate(token).await?;
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((&request.target, ""));
    if query.is_empty() {
        if let Some(result) = held_bills_route(state, path, request).await {
            return result;
        }
    }
    match (request.method.as_str(), path) {
        ("GET", "/v1/medicines/search") => catalogue_search(state, query).await,
        ("GET", "/v1/medicines/branch-search") => branch_search(state, query).await,
        ("POST", "/v1/barcodes/register") if query.is_empty() => {
            register_barcode(state, decode(request)?).await
        }
        ("POST", "/v1/scan/batch") if query.is_empty() => scan_batch(state, decode(request)?).await,
        ("POST", "/v1/scan") if query.is_empty() => {
            let scan: Scan = decode(request)?;
            if !matches!(scan.mode.as_str(), "sale" | "stock") {
                return Err(invalid("mode must be sale or stock"));
            }
            let medicine = lookup(state, &scan.barcode).await?;
            Ok(match medicine {
                Some(m) => {
                    json!({"found":true,"medicine":m.view,"needs_batch":scan.mode=="stock"||m.units==0})
                }
                None => json!({"found":false,"needs_batch":false}),
            })
        }
        ("POST", "/v1/sales/scan") if query.is_empty() => {
            sale(state, &device, decode(request)?).await
        }
        ("POST", "/v1/sales/quote") if query.is_empty() => {
            crate::sales::quote(state, decode(request)?).await
        }
        ("POST", "/v1/sales") if query.is_empty() => {
            crate::sales::create(state, &device, decode(request)?).await
        }
        ("GET", "/v1/sales/lookup") => crate::mobile_returns::lookup(state, query).await,
        ("POST", "/v1/returns") if query.is_empty() => {
            crate::mobile_returns::create(state, &device, decode(request)?).await
        }
        ("GET", "/v1/customers/search") => {
            let query = crate::sales::customer_query(query)?;
            crate::sales::customers(state, &query).await
        }
        ("GET", "/v1/doctors/search") => {
            let query = crate::sales::doctor_query(query)?;
            crate::sales::doctors(state, &query).await
        }
        ("POST", "/v1/stock/scan") if query.is_empty() => stock(state, decode(request)?).await,
        ("POST", "/v1/stock/audit") if query.is_empty() => {
            stock_audit(state, decode(request)?).await
        }
        ("GET", path)
            if query.is_empty()
                && path.starts_with("/v1/medicines/")
                && path.ends_with("/batches") =>
        {
            medicine_batches(
                state,
                &path["/v1/medicines/".len()..path.len() - "/batches".len()],
            )
            .await
        }
        ("POST", "/v1/bills") if query.is_empty() => {
            state
                .upload_bill(&device, decode::<BillRequest>(request)?)
                .await
        }
        ("GET", path) if query.is_empty() && path.starts_with("/v1/bills/") => {
            state.bill_status(&device, &path[10..]).await
        }
        _ => Err(BridgeError::BadRequest),
    }
}

/// Held-bill endpoints, dispatched before the main match so `route` stays
/// under the line limit. The caller has already ensured no query string.
async fn held_bills_route(
    state: &State,
    path: &str,
    request: &Request,
) -> Option<Result<Value, BridgeError>> {
    match (request.method.as_str(), path) {
        ("GET", "/v1/held-bills") => Some(crate::held_bills::list(state).await),
        ("POST", "/v1/held-bills") => match decode(request) {
            Ok(body) => Some(crate::held_bills::save(state, body).await),
            Err(error) => Some(Err(error)),
        },
        ("DELETE", path) if path.starts_with("/v1/held-bills/") => {
            Some(crate::held_bills::delete(state, &path["/v1/held-bills/".len()..]).await)
        }
        _ => None,
    }
}

fn decode<T: DeserializeOwned>(request: &Request) -> Result<T, BridgeError> {
    serde_json::from_slice(&request.body).map_err(|_| BridgeError::BadRequest)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    barcode: String,
    mode: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sale {
    barcode: String,
    qty: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BarcodeRegister {
    barcode: String,
    medicine_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchScan {
    batch_number: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditRequest {
    lines: Vec<AuditLineRequest>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditLineRequest {
    medicine_id: String,
    batch_number: String,
    counted_units: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stock {
    barcode: String,
    qty: i64,
    batch_no: String,
    expiry: String,
    mrp_paise: i64,
    cost_paise: i64,
}

struct Medicine {
    id: String,
    name: String,
    view: Value,
    units: i64,
}

async fn lookup(state: &State, barcode: &str) -> Result<Option<Medicine>, BridgeError> {
    if !(6..=20).contains(&barcode.len()) || !barcode.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(invalid("barcode must contain 6 to 20 letters or digits"));
    }
    let c = &state.scope;
    let row=sqlx::query("SELECT m.id,m.name,m.generic_name,m.manufacturer,m.units_per_strip,m.strips_per_box, (SELECT b.mrp_per_unit_paise FROM batches b WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id AND b.units_on_hand > 0 AND b.expiry_date >= date('now','localtime') ORDER BY b.expiry_date,b.id LIMIT 1) AS mrp, (SELECT COALESCE(SUM(b.units_on_hand),0) FROM batches b WHERE b.medicine_id = m.id AND b.branch_id = m.branch_id AND b.expiry_date >= date('now','localtime')) AS units FROM medicines m JOIN medicine_barcodes bc ON bc.medicine_id = m.id AND bc.branch_id = m.branch_id WHERE m.tenant_id = ? AND m.branch_id = ? AND bc.barcode = ? AND m.is_active = 1")
        .bind(&c.tenant_id).bind(&c.branch_id).bind(barcode).fetch_optional(state.database.pool()).await?;
    row.map(|r| {
        let id:String=r.try_get("id")?;
        let name:String=r.try_get("name")?;
        let view=json!({"id":id,"name":name,"pack":format!("{} units/strip; {} strips/box",r.try_get::<i64,_>("units_per_strip")?,r.try_get::<i64,_>("strips_per_box")?),"mrp_paise":r.try_get::<Option<i64>,_>("mrp")?.unwrap_or(0),"composition":r.try_get::<Option<String>,_>("generic_name")?.unwrap_or_default(),"manufacturer":r.try_get::<Option<String>,_>("manufacturer")?.unwrap_or_default()});
        Ok(Medicine {id,name,view,units:r.try_get("units")?})
    }).transpose()
}

fn quantity(qty: i64) -> Result<(), BridgeError> {
    if (1..=9999).contains(&qty) {
        Ok(())
    } else {
        Err(invalid("qty must be between 1 and 9999 dispensing units"))
    }
}

async fn sale(state: &State, device: &str, scan: Sale) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    quantity(scan.qty)?;
    let m = lookup(state, &scan.barcode)
        .await?
        .ok_or_else(|| invalid("barcode has no active medicine in this branch"))?;
    if m.units < scan.qty {
        return Err(BridgeError::Conflict(
            "not enough unexpired stock; review batches on the desktop".to_owned(),
        ));
    }
    let c = &state.scope;
    sqlx::query("INSERT INTO mobile_cart_additions(id,tenant_id,branch_id,terminal_id,device_id,barcode,medicine_id,qty,created_at) VALUES(?,?,?,?,?,?,?,?,?)")
        .bind(Uuid::new_v4().to_string()).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(device).bind(&scan.barcode).bind(&m.id).bind(scan.qty).bind(now()?).execute(state.database.pool()).await?;
    Ok(
        json!({"ok":true,"line_name":m.name,"qty":scan.qty,"message":"Queued for the desktop sale cart; no sale has been posted"}),
    )
}

async fn stock(state: &State, scan: Stock) -> Result<Value, BridgeError> {
    state
        .authorize_actor(Some(Permission::ManageInventory))
        .await?;
    quantity(scan.qty)?;
    if scan.mrp_paise <= 0 || scan.cost_paise < 0 {
        return Err(invalid(
            "MRP must be positive and cost must be nonnegative integer paise",
        ));
    }
    let m = lookup(state, &scan.barcode)
        .await?
        .ok_or_else(|| invalid("barcode has no active medicine in this branch"))?;
    let expiry =
        BusinessDate::parse(&scan.expiry).map_err(|_| invalid("expiry must be YYYY-MM-DD"))?;
    if expiry.to_iso() != scan.expiry {
        return Err(invalid("expiry must be YYYY-MM-DD"));
    }
    let receipt = StockReceipt {
        batch_number: scan.batch_no,
        expiry,
        units: scan.qty,
        cost_per_unit: Money::from_paise(scan.cost_paise),
        mrp_per_unit: Money::from_paise(scan.mrp_paise),
    };
    let received = state
        .database
        .receive_stock(&m.id, &receipt, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(
        json!({"ok":true,"medicine_name":m.name,"message":format!("Received {} units into batch {}",scan.qty,received.batch_number),"batch_id":received.batch_id,"batch_number":received.batch_number,"units_received":scan.qty,"units_on_hand":received.units_on_hand}),
    )
}

async fn catalogue_search(state: &State, query: &str) -> Result<Value, BridgeError> {
    let query = search_query(query)?;
    let medicines = state
        .database
        .search_medicine_catalog(&query, 25, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(Value::Array(medicines.into_iter().map(|m|json!({"id":m.id.to_string(),"name":m.name,"pack":m.pack,"mrp_paise":m.mrp_paise,"composition":m.composition,"manufacturer":m.manufacturer})).collect()))
}

async fn branch_search(state: &State, query: &str) -> Result<Value, BridgeError> {
    let query = search_query(query)?;
    let medicines = state
        .database
        .search_medicines(&query, 8, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(Value::Array(
        medicines
            .into_iter()
            .map(|m| {
                json!({"id":m.id,"name":m.name,"pack":format!("{} units/strip; {} strips/box",m.units_per_strip,m.strips_per_box),"mrp_paise":m.nearest_mrp.map_or(0, Money::paise),"composition":m.generic_name.unwrap_or_default(),"manufacturer":m.manufacturer.unwrap_or_default()})
            })
            .collect(),
    ))
}

async fn register_barcode(state: &State, request: BarcodeRegister) -> Result<Value, BridgeError> {
    state
        .authorize_actor(Some(Permission::ManageInventory))
        .await?;
    if request.medicine_id.trim().is_empty() || request.medicine_id.chars().count() > 200 {
        return Err(invalid("medicine_id is required"));
    }
    let registered = state
        .database
        .register_barcode(
            request.medicine_id.trim(),
            &request.barcode,
            Some(&state.actor),
        )
        .await
        .map_err(map_storage)?;
    let medicine_name = lookup(state, &registered.barcode)
        .await?
        .map(|m| m.name)
        .unwrap_or_default();
    Ok(
        json!({"ok":true,"medicine_id":registered.medicine_id,"barcode":registered.barcode,"already_registered":registered.already_registered,"medicine_name":medicine_name}),
    )
}

async fn scan_batch(state: &State, request: BatchScan) -> Result<Value, BridgeError> {
    let batch_number = request.batch_number.trim();
    if batch_number.is_empty() || batch_number.chars().count() > 40 {
        return Err(invalid("batch_number must contain 1 to 40 characters"));
    }
    let candidates = state
        .database
        .medicines_by_batch_number(batch_number, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    let values: Vec<Value> = candidates
        .iter()
        .map(|c| {
            json!({
                "medicine": {"id":c.medicine_id,"name":c.medicine_name,"pack":format!("{} units/strip; {} strips/box",c.units_per_strip,c.strips_per_box),"mrp_paise":c.mrp_per_unit.paise(),"composition":c.generic_name.clone().unwrap_or_default(),"manufacturer":c.manufacturer.clone().unwrap_or_default()},
                "batch_number": c.batch_number,
                "expiry": c.expiry_date,
                "units_on_hand": c.units_on_hand,
                "mrp_paise": c.mrp_per_unit.paise(),
                "barcodes": c.barcodes,
            })
        })
        .collect();
    Ok(json!({"found": !values.is_empty(), "candidates": values}))
}

async fn medicine_batches(state: &State, medicine_id: &str) -> Result<Value, BridgeError> {
    state
        .authorize_actor(Some(Permission::ManageInventory))
        .await?;
    let medicine_id = medicine_id.trim();
    if medicine_id.is_empty() || medicine_id.len() > 200 || medicine_id.contains('/') {
        return Err(invalid("medicine not found in this branch"));
    }
    let c = &state.scope;
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM medicines WHERE id = ? AND tenant_id = ? AND branch_id = ? AND is_active = 1",
    )
    .bind(medicine_id)
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .fetch_optional(state.database.pool())
    .await?;
    if exists.is_none() {
        return Err(invalid("medicine not found in this branch"));
    }
    let rows = sqlx::query(
        "SELECT id, batch_number, expiry_date, units_on_hand, mrp_per_unit_paise
         FROM batches
         WHERE medicine_id = ? AND branch_id = ?
         ORDER BY expiry_date, id",
    )
    .bind(medicine_id)
    .bind(&c.branch_id)
    .fetch_all(state.database.pool())
    .await?;
    let mut batches = Vec::with_capacity(rows.len());
    for row in &rows {
        batches.push(json!({
            "batch_id": row.try_get::<String, _>("id")?,
            "batch_number": row.try_get::<String, _>("batch_number")?,
            "expiry": row.try_get::<String, _>("expiry_date")?,
            "units_on_hand": row.try_get::<i64, _>("units_on_hand")?,
            "mrp_paise": row.try_get::<i64, _>("mrp_per_unit_paise")?,
        }));
    }
    Ok(Value::Array(batches))
}

async fn stock_audit(state: &State, request: AuditRequest) -> Result<Value, BridgeError> {
    state
        .authorize_actor(Some(Permission::ManageInventory))
        .await?;
    if request.lines.is_empty() || request.lines.len() > 500 {
        return Err(invalid("audit lines must contain 1 to 500 batches"));
    }
    let today = state.database.business_date().await.map_err(map_storage)?;
    let draft = StockAuditDraft {
        date: today,
        notes: Some("Phone stock audit".to_owned()),
        lines: request
            .lines
            .iter()
            .map(|line| StockAuditLineDraft {
                medicine_id: line.medicine_id.trim().to_owned(),
                batch_number: line.batch_number.trim().to_owned(),
                counted_units: line.counted_units,
            })
            .collect(),
    };
    let record = state
        .database
        .create_stock_audit(&draft, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(json!({
        "ok": true,
        "audit_id": record.id,
        "audit_date": record.audit_date,
        "line_count": record.line_count,
        "total_variance": record.total_variance,
    }))
}

pub(crate) fn map_storage(error: StorageError) -> BridgeError {
    match error {
        StorageError::Forbidden => BridgeError::Unauthorized,
        StorageError::DuplicateBarcode(_) => {
            BridgeError::Conflict("barcode is already assigned to another medicine".to_owned())
        }
        StorageError::Inventory(InventoryError::QuantityOverflow) => {
            BridgeError::Conflict("batch quantity exceeds the supported range".to_owned())
        }
        StorageError::Inventory(e) => invalid(&e.to_string()),
        StorageError::MedicineNotFound => invalid("medicine is no longer active in this branch"),
        StorageError::BatchNotFound => invalid("audit batch not found in this branch"),
        StorageError::HeldBill(error) => invalid(&error.to_string()),
        e => BridgeError::Storage(e),
    }
}

pub(crate) fn search_query(query: &str) -> Result<String, BridgeError> {
    let bytes = query.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'%'
            && (bytes.get(i + 1).is_none_or(|b| !b.is_ascii_hexdigit())
                || bytes.get(i + 2).is_none_or(|b| !b.is_ascii_hexdigit()))
        {
            return Err(BridgeError::BadRequest);
        }
    }
    let values: Vec<_> = url::form_urlencoded::parse(bytes).collect();
    if values.len() != 1
        || values[0].0 != "q"
        || values[0].1.chars().count() > 200
        || values[0].1.contains(char::is_control)
        || values[0].1.contains('\u{fffd}')
    {
        return Err(BridgeError::BadRequest);
    }
    Ok(values[0].1.to_string())
}
