//! Phone-originated sales: quote, idempotent create, and customer search.

use dzybills_domain::{
    InvoiceDraft, Money, PaymentMode, Permission, PrintSettings, Receipt, ReceiptLine,
    ReceiptTender, SaleLineDraft, TenderDraft, render_receipt_with_options,
};
use dzybills_storage::{CompletedInvoice, StorageError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    BridgeError, State, invalid,
    routes::{map_storage, search_query},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaleRequest {
    #[serde(default)]
    client_sale_id: String,
    payment_mode: String,
    #[serde(default)]
    customer_id: Option<String>,
    #[serde(default)]
    loyalty_points: i64,
    #[serde(default)]
    customer_name: Option<String>,
    #[serde(default)]
    customer_phone: Option<String>,
    #[serde(default)]
    patient_address: Option<String>,
    #[serde(default)]
    doctor_id: Option<String>,
    #[serde(default)]
    doctor_name: Option<String>,
    #[serde(default)]
    prescriber_registration: Option<String>,
    #[serde(default)]
    prescription_number: Option<String>,
    #[serde(default)]
    lines: Vec<SaleLineRequest>,
    #[serde(default)]
    tenders: Vec<TenderRequest>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TenderRequest {
    mode: String,
    amount_paise: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SaleLineRequest {
    medicine_id: String,
    units: i64,
    #[serde(default)]
    discount_bp: u16,
}

impl SaleRequest {
    fn draft(&self) -> Result<InvoiceDraft, BridgeError> {
        let payment_mode =
            PaymentMode::from_code(&self.payment_mode).ok_or_else(|| invalid("payment_mode"))?;
        let customer_id = optional(self.customer_id.as_deref());
        if payment_mode == PaymentMode::Credit && customer_id.is_none() {
            return Err(invalid("a credit sale needs customer_id"));
        }
        if self.loyalty_points < 0 {
            return Err(invalid("loyalty_points must not be negative"));
        }
        if self.lines.is_empty() || self.lines.len() > 100 {
            return Err(invalid("lines must contain 1 to 100 medicines"));
        }
        let mut tenders = Vec::with_capacity(self.tenders.len());
        for tender in &self.tenders {
            let mode = PaymentMode::from_code(&tender.mode)
                .filter(|parsed| parsed.code() == tender.mode)
                .ok_or_else(|| invalid("tender mode"))?;
            tenders.push(TenderDraft {
                mode,
                amount: Money::from_paise(tender.amount_paise),
            });
        }
        if tenders
            .iter()
            .any(|tender| tender.mode == PaymentMode::Credit)
            && customer_id.is_none()
        {
            return Err(invalid("a credit payment needs customer_id"));
        }
        let draft = InvoiceDraft {
            tenders,
            customer_id: customer_id.map(str::to_owned),
            customer_name: optional(self.customer_name.as_deref()).map(str::to_owned),
            customer_phone: optional(self.customer_phone.as_deref()).map(str::to_owned),
            patient_address: optional(self.patient_address.as_deref()).map(str::to_owned),
            doctor_name: optional(self.doctor_name.as_deref()).map(str::to_owned),
            prescriber_registration_number: optional(self.prescriber_registration.as_deref())
                .map(str::to_owned),
            prescription_number: optional(self.prescription_number.as_deref()).map(str::to_owned),
            payment_mode,
            lines: self
                .lines
                .iter()
                .map(|line| SaleLineDraft {
                    medicine_id: line.medicine_id.trim().to_owned(),
                    units: line.units,
                    discount_bp: line.discount_bp,
                })
                .collect(),
        };
        draft
            .validate()
            .map_err(|error| invalid(&error.to_string()))?;
        Ok(draft)
    }

    fn sale_id(&self) -> Result<&str, BridgeError> {
        let id = self.client_sale_id.trim();
        if !(8..=128).contains(&id.len())
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(invalid(
                "client_sale_id must be 8-128 letters, digits, hyphens, or underscores",
            ));
        }
        Ok(id)
    }
}

pub(crate) async fn quote(state: &State, request: SaleRequest) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let draft = request.draft()?;
    let quote = state
        .database
        .quote_invoice_with_loyalty(&draft, request.loyalty_points)
        .await
        .map_err(map_sale_storage)?;
    Ok(json!({
        "lines": quote.lines.iter().map(|line| json!({
            "medicine_id": line.medicine_id,
            "medicine_name": line.medicine_name,
            "units": line.units,
            "free_units": line.free_units,
            "offer_name": line.offer_name,
            "discount_bp": line.discount_bp,
            "unit_price_paise": line.unit_price.map(Money::paise),
            "discount_paise": line.discount.paise(),
            "total_paise": line.total.paise(),
        })).collect::<Vec<_>>(),
        "taxable_paise": quote.totals.taxable.paise(),
        "cgst_paise": quote.totals.cgst.paise(),
        "sgst_paise": quote.totals.sgst.paise(),
        "round_off_paise": quote.totals.round_off.paise(),
        "subtotal_paise": quote.totals.grand_total.paise(),
        "loyalty_discount_paise": quote.loyalty_discount.paise(),
        "payable_paise": quote.payable.paise(),
    }))
}

pub(crate) async fn create(
    state: &State,
    device: &str,
    request: SaleRequest,
) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let mut draft = request.draft()?;
    let doctor_id = optional(request.doctor_id.as_deref()).map(str::to_owned);
    if let Some(doctor_id) = doctor_id.as_deref() {
        let doctor = state
            .database
            .doctor(doctor_id)
            .await
            .map_err(map_storage)?
            .ok_or_else(|| invalid("doctor not found or inactive"))?;
        if !doctor.is_active {
            return Err(invalid("doctor not found or inactive"));
        }
        draft.doctor_name = Some(doctor.name);
        draft.prescriber_registration_number =
            Some(doctor.registration_number).filter(|text| !text.trim().is_empty());
    }
    let sale_id = request.sale_id()?;
    let request_hash = request_hash(&request)?;
    let now = crate::now()?;

    match reserve(state, device, sale_id, &request_hash, now).await? {
        Reserved::Posted(value) => return Ok(value),
        Reserved::Fresh => {}
    }

    let result = if let Some(doctor_id) = doctor_id.as_deref() {
        state
            .database
            .create_invoice_with_doctor(
                &draft,
                doctor_id,
                request.loyalty_points,
                Some(&state.actor),
            )
            .await
    } else {
        state
            .database
            .create_invoice_with_loyalty(&draft, request.loyalty_points, Some(&state.actor))
            .await
    };
    let completed = match result {
        Ok(completed) => completed,
        Err(error) => {
            release(state, device, sale_id).await?;
            return Err(map_sale_storage(error));
        }
    };
    let value = completed_json(state, &draft, &completed, sale_id).await?;
    let response_json = serde_json::to_string(&value)
        .map_err(|_| BridgeError::Validation("sale response could not be stored".to_owned()))?;
    complete(
        state,
        device,
        sale_id,
        &completed.invoice.id,
        &completed.invoice.invoice_number,
        &response_json,
        now,
    )
    .await?;
    Ok(value)
}

pub(crate) async fn customers(state: &State, query: &str) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    if query.chars().count() > 100 || query.contains(char::is_control) {
        return Err(invalid("customer query is too long"));
    }
    let needle = query.trim().to_lowercase();
    let mut records = state
        .database
        .customer_outstandings(true)
        .await
        .map_err(map_storage)?;
    records.retain(|customer| {
        needle.is_empty()
            || customer.name.to_lowercase().contains(&needle)
            || customer.phone.contains(&needle)
    });
    records.truncate(8);
    let mut values = Vec::with_capacity(records.len());
    for customer in records {
        let points = state
            .database
            .customer_loyalty_points(&customer.customer_id, Some(&state.actor))
            .await
            .unwrap_or(0);
        values.push(json!({
            "id": customer.customer_id,
            "name": customer.name,
            "phone": customer.phone,
            "outstanding_paise": customer.outstanding.paise(),
            "points": points,
        }));
    }
    Ok(Value::Array(values))
}

pub(crate) async fn doctors(state: &State, query: &str) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let needle = query.trim().to_lowercase();
    let mut records = state.database.doctors(None).await.map_err(map_storage)?;
    records.retain(|doctor| {
        doctor.is_active
            && (needle.is_empty()
                || doctor.name.to_lowercase().contains(&needle)
                || doctor.registration_number.to_lowercase().contains(&needle)
                || doctor.specialty.to_lowercase().contains(&needle))
    });
    records.truncate(8);
    Ok(Value::Array(
        records
            .into_iter()
            .map(|doctor| {
                json!({
                    "id": doctor.id,
                    "name": doctor.name,
                    "registration": doctor.registration_number,
                    "specialty": doctor.specialty,
                })
            })
            .collect(),
    ))
}

async fn completed_json(
    state: &State,
    draft: &InvoiceDraft,
    completed: &CompletedInvoice,
    sale_id: &str,
) -> Result<Value, BridgeError> {
    let installation = state
        .database
        .installation()
        .await
        .map_err(map_storage)?
        .ok_or_else(|| BridgeError::Validation("pharmacy setup is missing".to_owned()))?;
    let date = state.database.business_date().await.map_err(map_storage)?;
    let receipt = Receipt {
        tenders: completed
            .invoice
            .tenders
            .iter()
            .map(|tender| ReceiptTender {
                label: PaymentMode::from_code(&tender.mode_code)
                    .map_or("Cash", PaymentMode::label)
                    .to_owned(),
                amount: tender.amount,
            })
            .collect(),
        pharmacy_name: installation.pharmacy_name,
        address: installation.address,
        gstin: installation.gstin,
        invoice_number: completed.invoice.invoice_number.clone(),
        date: date.to_iso(),
        customer: draft.customer_name.clone(),
        doctor: draft.doctor_name.clone(),
        payment_mode: draft.payment_mode.label().to_owned(),
        taxable: completed.invoice.taxable,
        cgst: completed.invoice.cgst,
        sgst: completed.invoice.sgst,
        igst: completed.invoice.igst,
        round_off: completed.invoice.round_off,
        loyalty_discount: completed.invoice.loyalty_discount,
        loyalty_points_redeemed: completed.invoice.loyalty_points_redeemed,
        loyalty_points_earned: completed.invoice.loyalty_points_earned,
        total: completed.invoice.total,
        lines: completed
            .lines
            .iter()
            .map(|line| ReceiptLine {
                name: line.medicine_name.clone(),
                batch_number: line.batch_number.clone(),
                expiry: line.expiry.clone(),
                units: line.units,
                free_units: line.free_units,
                unit_price: line.unit_price,
                total: line.total,
            })
            .collect(),
    };
    Ok(json!({
        "ok": true,
        "client_sale_id": sale_id,
        "invoice_id": completed.invoice.id,
        "invoice_number": completed.invoice.invoice_number,
        "payment_mode": draft.payment_mode.code(),
        "total_paise": completed.invoice.total.paise(),
        "taxable_paise": completed.invoice.taxable.paise(),
        "cgst_paise": completed.invoice.cgst.paise(),
        "sgst_paise": completed.invoice.sgst.paise(),
        "round_off_paise": completed.invoice.round_off.paise(),
        "loyalty_points_earned": completed.invoice.loyalty_points_earned,
        "loyalty_points_redeemed": completed.invoice.loyalty_points_redeemed,
        "loyalty_discount_paise": completed.invoice.loyalty_discount.paise(),
        "receipt_text": render_receipt_with_options(&receipt, &PrintSettings::default()),
        "lines": completed.lines.iter().map(|line| json!({
            "medicine_id": line.medicine_id,
            "medicine_name": line.medicine_name,
            "units": line.units,
            "free_units": line.free_units,
            "offer_name": line.offer_name,
            "unit_price_paise": line.unit_price.paise(),
            "total_paise": line.total.paise(),
        })).collect::<Vec<_>>(),
    }))
}

enum Reserved {
    Fresh,
    Posted(Value),
}

async fn reserve(
    state: &State,
    device: &str,
    sale_id: &str,
    request_hash: &str,
    now: i64,
) -> Result<Reserved, BridgeError> {
    let c = &state.scope;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO mobile_sales
            (tenant_id, branch_id, terminal_id, device_id, client_sale_id,
             request_hash, status, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, 'pending', ?, ?)",
    )
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(sale_id)
    .bind(request_hash)
    .bind(now)
    .bind(now)
    .execute(state.database.pool())
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Reserved::Fresh);
    }
    let row = sqlx::query(
        "SELECT request_hash, status, response_json FROM mobile_sales
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
           AND device_id = ? AND client_sale_id = ?",
    )
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(sale_id)
    .fetch_optional(state.database.pool())
    .await?
    .ok_or_else(|| BridgeError::Conflict("sale reservation disappeared".to_owned()))?;
    let stored_hash: String = sqlx::Row::try_get(&row, "request_hash")?;
    if stored_hash != request_hash {
        return Err(BridgeError::Conflict(
            "client_sale_id was already used for a different sale".to_owned(),
        ));
    }
    let status: String = sqlx::Row::try_get(&row, "status")?;
    if status == "posted" {
        let response: String = sqlx::Row::try_get(&row, "response_json")?;
        let value = serde_json::from_str(&response)
            .map_err(|_| BridgeError::Conflict("stored sale response is invalid".to_owned()))?;
        return Ok(Reserved::Posted(value));
    }
    Err(BridgeError::Conflict(
        "this client_sale_id is still being processed; check invoices before retrying".to_owned(),
    ))
}

async fn complete(
    state: &State,
    device: &str,
    sale_id: &str,
    invoice_id: &str,
    invoice_number: &str,
    response_json: &str,
    now: i64,
) -> Result<(), BridgeError> {
    let c = &state.scope;
    let updated = sqlx::query(
        "UPDATE mobile_sales
         SET status = 'posted', invoice_id = ?, invoice_number = ?, response_json = ?, updated_at = ?
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
           AND device_id = ? AND client_sale_id = ? AND status = 'pending'",
    )
    .bind(invoice_id)
    .bind(invoice_number)
    .bind(response_json)
    .bind(now)
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(sale_id)
    .execute(state.database.pool())
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(BridgeError::Conflict(
            "sale posted but its idempotency row could not be completed".to_owned(),
        ));
    }
    Ok(())
}

async fn release(state: &State, device: &str, sale_id: &str) -> Result<(), BridgeError> {
    let c = &state.scope;
    sqlx::query(
        "DELETE FROM mobile_sales
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
           AND device_id = ? AND client_sale_id = ? AND status = 'pending'",
    )
    .bind(&c.tenant_id)
    .bind(&c.branch_id)
    .bind(&c.terminal_id)
    .bind(device)
    .bind(sale_id)
    .execute(state.database.pool())
    .await?;
    Ok(())
}

fn request_hash(request: &SaleRequest) -> Result<String, BridgeError> {
    let bytes = serde_json::to_vec(request)
        .map_err(|_| BridgeError::Validation("sale request could not be hashed".to_owned()))?;
    let digest = Sha256::digest(&bytes);
    let mut hash = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut hash, "{byte:02x}").map_err(|_| {
            BridgeError::Validation("sale request hash could not be formatted".to_owned())
        })?;
    }
    Ok(hash)
}

fn optional(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

pub(crate) fn map_sale_storage(error: StorageError) -> BridgeError {
    match error {
        StorageError::Forbidden => BridgeError::Unauthorized,
        StorageError::Inventory(dzybills_domain::InventoryError::InsufficientStock { .. }) => {
            BridgeError::Conflict("not enough unexpired stock for this sale".to_owned())
        }
        StorageError::Inventory(error) => invalid(&error.to_string()),
        StorageError::Billing(error) => invalid(&error.to_string()),
        StorageError::Customer(error) => invalid(&error.to_string()),
        StorageError::CustomerNotFound => invalid("customer not found in this branch"),
        StorageError::Loyalty(error) => invalid(&error.to_string()),
        StorageError::Offer(error) => invalid(&error.to_string()),
        StorageError::MedicineNotFound => invalid("medicine is no longer active in this branch"),
        StorageError::DoctorNotFound => invalid("doctor not found or inactive in this branch"),
        StorageError::CreditLimitExceeded { .. } => invalid("customer credit limit exceeded"),
        StorageError::TenderMismatch { expected, actual } => invalid(&format!(
            "payment amounts total ₹{} but the bill payable is ₹{}",
            Money::from_paise(actual),
            Money::from_paise(expected)
        )),
        StorageError::MinimumOrderNotMet { .. } => invalid("wholesale minimum order is not met"),
        other => map_storage(other),
    }
}

/// Parses the shared `q` query parameter without allowing extra parameters.
pub(crate) fn customer_query(query: &str) -> Result<String, BridgeError> {
    search_query(query)
}

pub(crate) fn doctor_query(query: &str) -> Result<String, BridgeError> {
    search_query(query)
}

#[cfg(test)]
mod tests {
    use super::map_sale_storage;
    use crate::BridgeError;
    use dzybills_storage::StorageError;

    #[test]
    fn sale_business_errors_are_validation_errors() {
        assert!(matches!(
            map_sale_storage(StorageError::DoctorNotFound),
            BridgeError::Validation(_)
        ));
        assert!(matches!(
            map_sale_storage(StorageError::CreditLimitExceeded {
                outstanding: 1,
                limit: 1
            }),
            BridgeError::Validation(_)
        ));
        assert!(matches!(
            map_sale_storage(StorageError::MinimumOrderNotMet {
                minimum: 10,
                actual: 5
            }),
            BridgeError::Validation(_)
        ));
    }
}
