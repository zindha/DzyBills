//! Conservative OCR suggestions. Unlabelled numbers never become quantities or money.

use dzybills_domain::{BusinessDate, Money};
use dzybills_storage::MobileBillDraftLine;
use sqlx::Row;
use uuid::Uuid;

use crate::{BridgeError, State, routes::map_storage};

#[derive(Default)]
struct Fields {
    qty: Option<i64>,
    cost: Option<i64>,
    mrp: Option<i64>,
    batch: Option<String>,
    expiry: Option<String>,
}

pub(crate) async fn parse_lines(
    state: &State,
    texts: &[&str],
) -> Result<Vec<MobileBillDraftLine>, BridgeError> {
    let mut lines = Vec::new();
    for raw in texts
        .iter()
        .flat_map(|text| text.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if lines.len() >= 500 {
            return Err(BridgeError::TooLarge(
                "bill contains more than 500 OCR lines",
            ));
        }
        let lower = raw.to_lowercase();
        if [
            "invoice",
            "supplier",
            "gstin",
            "subtotal",
            "grand total",
            "tax total",
            "total",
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
        let (name, fields) = extract(raw);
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
        lines.push(MobileBillDraftLine {
            id: Uuid::new_v4().to_string(),
            line_no: i64::try_from(lines.len() + 1)
                .map_err(|_| BridgeError::TooLarge("too many lines"))?,
            raw_text: raw.to_owned(),
            medicine_id,
            name: suggested_name,
            qty: fields.qty,
            unit_cost_paise: fields.cost,
            mrp_paise: fields.mrp,
            batch_number: fields.batch,
            expiry_date: fields.expiry,
            confidence,
            needs_review: !complete,
        });
    }
    Ok(lines)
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
    let unique = candidates.len() == 1;
    let matched = if unique {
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
        "cost" | "rate" => Some("cost"),
        "mrp" => Some("mrp"),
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
            let value = value.trim_matches(['|', ',', ';']);
            match key {
                "qty" => fields.qty = value.parse::<i64>().ok().filter(|n| (1..=9999).contains(n)),
                "cost" => fields.cost = Money::parse_rupees(value).ok().map(Money::paise),
                "mrp" => {
                    fields.mrp = Money::parse_rupees(value)
                        .ok()
                        .map(Money::paise)
                        .filter(|n| *n > 0);
                }
                "batch" => fields.batch = valid_batch(value).then(|| value.to_owned()),
                "expiry" => {
                    fields.expiry = BusinessDate::parse(value)
                        .ok()
                        .filter(|d| d.to_iso() == value)
                        .map(BusinessDate::to_iso);
                }
                _ => {}
            }
        }
        index += 1;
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
    use super::extract;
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
}
