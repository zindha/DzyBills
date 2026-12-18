//! Counter bills parked from either the desktop or the paired phone.

use dzybills_domain::{HeldBillDraft, Permission};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{BridgeError, State, invalid, routes::map_storage};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HoldRequest {
    label: String,
    draft: HeldBillDraft,
}

pub(crate) async fn save(state: &State, request: HoldRequest) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let id = state
        .database
        .save_held_bill(&request.draft, &request.label, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(json!({"ok": true, "id": id}))
}

pub(crate) async fn list(state: &State) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let bills = state
        .database
        .held_bills(Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(Value::Array(
        bills
            .into_iter()
            .map(|bill| {
                json!({
                    "id": bill.id,
                    "label": bill.label,
                    "created_at": bill.created_at,
                    "draft": bill.draft,
                })
            })
            .collect(),
    ))
}

pub(crate) async fn delete(state: &State, id: &str) -> Result<Value, BridgeError> {
    state.authorize_actor(Some(Permission::Bill)).await?;
    let id = id.trim();
    if id.is_empty() || id.len() > 64 || id.contains('/') {
        return Err(invalid("held bill not found in this branch"));
    }
    let deleted = state
        .database
        .delete_held_bill(id, Some(&state.actor))
        .await
        .map_err(map_storage)?;
    Ok(json!({"ok": true, "deleted": deleted}))
}
