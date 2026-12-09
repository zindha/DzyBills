mod common;

use dzybills_cloud::{CloudError, CloudStore};
use dzybills_domain::PushOutcome;
use sqlx::Row;

#[tokio::test]
async fn invoice_materialization_preserves_values_and_retries_do_not_duplicate() {
    let store = CloudStore::in_memory().await.unwrap();
    let event = common::invoice();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let result = store.push(&common::scope(), &[event], 201).await.unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::AlreadyApplied);
    let header: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT taxable_paise, cgst_paise, sgst_paise, round_off_paise, total_paise FROM cloud_invoices",
    ).fetch_one(store.pool()).await.unwrap();
    assert_eq!(header, (53571, 3214, 3215, 0, 60000));
    let item = sqlx::query("SELECT * FROM cloud_invoice_items")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(item.get::<String, _>("medicine_id"), "med-1");
    assert_eq!(item.get::<i64, _>("units"), 3);
    assert_eq!(item.get::<i64, _>("unit_price_paise"), 20000);
    assert_eq!(item.get::<i64, _>("cost_per_unit_paise"), 12500);
    assert_eq!(item.get::<i64, _>("total_paise"), 60000);
    let payment: (String, i64) =
        sqlx::query_as("SELECT payment_mode, amount_paise FROM cloud_payments")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(payment, ("upi".into(), 60000));
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cloud_events")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn conflicts_are_durable_and_do_not_overwrite_financial_records() {
    let store = CloudStore::in_memory().await.unwrap();
    let original = common::invoice();
    store
        .push(&common::scope(), std::slice::from_ref(&original), 200)
        .await
        .unwrap();
    let mut conflict = original.clone();
    conflict.event_id = "different-event".into();
    let mut value: serde_json::Value = serde_json::from_str(&conflict.payload_json).unwrap();
    value["invoice_number"] = "A/2026-27/0002".into();
    conflict.payload_json = value.to_string();
    assert!(matches!(
        store
            .push(&common::scope(), std::slice::from_ref(&conflict), 201)
            .await,
        Err(CloudError::Conflict)
    ));
    assert!(matches!(
        store.push(&common::scope(), &[conflict], 202).await,
        Err(CloudError::Conflict)
    ));
    let conflicts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cloud_conflicts")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(conflicts, 1);
    let number: String = sqlx::query_scalar("SELECT invoice_number FROM cloud_invoices")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(number, "A/2026-27/0001");
    let mut changed_id = original;
    changed_id.entity_id = "another-invoice".into();
    assert!(matches!(
        store.push(&common::scope(), &[changed_id], 202).await,
        Err(CloudError::Conflict)
    ));
}

#[tokio::test]
async fn noncanonical_payment_mode_is_rejected_as_validation_before_sql() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut event = common::invoice();
    let mut value: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap();
    value["payment_mode"] = "upi ".into();
    event.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[event], 200).await,
        Err(CloudError::Validation(_))
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM cloud_invoices")
            .fetch_one(store.pool())
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn divergent_finalized_amounts_are_conflicts_even_when_the_new_totals_are_invalid() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut event = common::invoice();
    store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    event.event_id = "divergent-amount-event".into();
    let mut value: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap();
    value["total_paise"] = 60001.into();
    event.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[event], 201).await,
        Err(CloudError::Conflict)
    ));
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM cloud_conflicts), (SELECT total_paise FROM cloud_invoices)",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(counts, (1, 60000));
}

#[tokio::test]
async fn push_enforces_all_scope_fields_and_pull_is_tenant_scoped_and_monotonic() {
    let store = CloudStore::in_memory().await.unwrap();
    for field in 0..3 {
        let mut event = common::invoice();
        match field {
            0 => event.tenant_id = "foreign".into(),
            1 => event.branch_id = "foreign".into(),
            _ => event.terminal_id = None,
        }
        assert!(matches!(
            store.push(&common::scope(), &[event], 200).await,
            Err(CloudError::Forbidden)
        ));
    }
    store
        .push(&common::scope(), &[common::invoice()], 200)
        .await
        .unwrap();
    let mut other = common::scope();
    other.tenant_id = "tenant-b".into();
    assert!(store.pull(&other, 0, 10).await.unwrap().events.is_empty());
    let page = store.pull(&common::scope(), 0, 1).await.unwrap();
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].event.entity_id, "invoice-1");
    assert!(page.next_cursor > 0);
    let empty = store
        .pull(&common::scope(), page.next_cursor, 1)
        .await
        .unwrap();
    assert!(empty.events.is_empty());
    assert_eq!(empty.next_cursor, page.next_cursor);
    assert!(matches!(
        store.pull(&common::scope(), -1, 10).await,
        Err(CloudError::Validation(_))
    ));
}

#[tokio::test]
async fn malformed_financial_payload_rolls_back_the_whole_batch() {
    let store = CloudStore::in_memory().await.unwrap();
    let first = common::invoice();
    let mut invalid = first.clone();
    invalid.event_id = "event-invalid".into();
    invalid.entity_id = "invalid-invoice".into();
    let mut value: serde_json::Value = serde_json::from_str(&invalid.payload_json).unwrap();
    value["total_paise"] = 1.into();
    invalid.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[first, invalid], 200).await,
        Err(CloudError::Validation(_))
    ));
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cloud_events")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn later_batch_conflict_rolls_back_earlier_new_entities_and_keeps_conflict() {
    let store = CloudStore::in_memory().await.unwrap();
    let original = common::invoice();
    store
        .push(&common::scope(), std::slice::from_ref(&original), 200)
        .await
        .unwrap();
    let mut fresh = original.clone();
    fresh.event_id = "fresh-event".into();
    fresh.entity_id = "fresh-entity".into();
    let mut conflict = original;
    conflict.event_id = "conflicting-event".into();
    let mut payload: serde_json::Value = serde_json::from_str(&conflict.payload_json).unwrap();
    payload["invoice_number"] = "DIFFERENT".into();
    conflict.payload_json = payload.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[fresh, conflict], 201).await,
        Err(CloudError::Conflict)
    ));
    let counts: (i64,i64,i64,i64) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM cloud_events), (SELECT COUNT(*) FROM cloud_invoices), (SELECT COUNT(*) FROM cloud_invoice_items), (SELECT COUNT(*) FROM cloud_conflicts)")
        .fetch_one(store.pool()).await.unwrap();
    assert_eq!(counts, (1, 1, 1, 1));
}

#[tokio::test]
async fn semantic_retries_ignore_transport_metadata_and_do_not_duplicate_business_rows() {
    let store = CloudStore::in_memory().await.unwrap();
    let original = common::invoice();
    store
        .push(&common::scope(), std::slice::from_ref(&original), 200)
        .await
        .unwrap();
    let mut retry = original;
    let value: serde_json::Value = serde_json::from_str(&retry.payload_json).unwrap();
    retry.payload_json = serde_json::to_string_pretty(&value).unwrap();
    retry.attempts = 3;
    retry.status = dzybills_domain::SyncStatus::Failed;
    retry.last_error = Some("previous outage".into());
    assert_eq!(
        store
            .push(&common::scope(), std::slice::from_ref(&retry), 201)
            .await
            .unwrap()
            .outcomes[0]
            .outcome,
        PushOutcome::AlreadyApplied
    );
    retry.event_id = "same-entity-another-event".into();
    assert_eq!(
        store
            .push(&common::scope(), &[retry], 202)
            .await
            .unwrap()
            .outcomes[0]
            .outcome,
        PushOutcome::AlreadyApplied
    );
    let counts: (i64,i64,i64) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM cloud_events), (SELECT COUNT(*) FROM cloud_invoices), (SELECT COUNT(*) FROM cloud_payments)")
        .fetch_one(store.pool()).await.unwrap();
    assert_eq!(counts, (2, 1, 1));
}

#[tokio::test]
async fn returns_and_audit_adjustments_are_materialized() {
    let store = CloudStore::in_memory().await.unwrap();
    let fixtures = [
        (
            "customer_return",
            "create",
            serde_json::json!({
                "invoice_id":"invoice-1", "invoice_number":"A/2026-27/0001", "credit_note_number":"CN1",
                "invoice_line_id":"line-1", "medicine_id":"med-1", "batch_id":"batch-1", "units":1,
                "unit_price_paise":20000, "gst_rate_percent":12, "taxable_paise":17857, "cgst_paise":1071,
                "sgst_paise":1072, "round_off_paise":0, "total_paise":20000, "reason":"return", "created_at":100
            }),
        ),
        (
            "supplier_return",
            "update",
            serde_json::json!({
                "medicine_id":"med-1", "batch_id":"batch-1", "batch_number":"B1", "units":2,
                "units_on_hand":5, "reason":"damaged", "created_at":100
            }),
        ),
        (
            "stock_audit",
            "create",
            serde_json::json!({
                "audit_date":"2026-11-29", "notes":"count", "total_variance":-2, "created_at":100,
                "lines":[{"medicine_id":"med-1", "batch_id":"batch-1", "batch_number":"B1", "system_units":5, "counted_units":3, "variance":-2}]
            }),
        ),
    ];
    for (kind, operation, payload) in fixtures {
        let mut event = common::invoice();
        event.event_id = format!("event-{kind}");
        event.entity_id = format!("entity-{kind}");
        event.entity_type = kind.into();
        event.operation = operation.into();
        event.payload_json = payload.to_string();
        store.push(&common::scope(), &[event], 200).await.unwrap();
    }
    let returned: i64 = sqlx::query_scalar("SELECT total_paise FROM cloud_customer_returns")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(returned, 20000);
    let supplier: (i64, i64) =
        sqlx::query_as("SELECT units, units_on_hand FROM cloud_supplier_returns")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(supplier, (2, 5));
    let variance: i64 = sqlx::query_scalar("SELECT variance FROM cloud_stock_adjustments")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(variance, -2);
}

#[tokio::test]
async fn discounted_buy_get_with_loyalty_materializes_paid_and_free_rows() {
    use dzybills_domain::{Money, invoice_totals, tax_inclusive_line};

    let store = CloudStore::in_memory().await.unwrap();
    let paid = tax_inclusive_line(1, Money::from_paise(20_000), 12).unwrap();
    let totals = invoice_totals(&[
        paid,
        dzybills_domain::LineTotals {
            gross: Money::ZERO,
            discount: Money::ZERO,
            taxable: Money::ZERO,
            cgst: Money::ZERO,
            sgst: Money::ZERO,
            igst: Money::ZERO,
            total: Money::ZERO,
        },
    ])
    .unwrap();
    let mut event = common::invoice();
    event.event_id = "buy-get-loyalty".into();
    event.entity_id = "invoice-buy-get".into();
    event.payload_json = serde_json::json!({
        "invoice_number": "A/2026-27/0010", "payment_mode": "upi",
        "taxable_paise": totals.taxable.paise(),
        "cgst_paise": totals.cgst.paise(),
        "sgst_paise": totals.sgst.paise(),
        "round_off_paise": totals.round_off.paise(),
        "total_paise": totals.grand_total.paise() - 500,
        "loyalty_points_earned": 0,
        "loyalty_points_redeemed": 5,
        "loyalty_discount_paise": 500,
        "created_at": 100,
        "lines": [
            {
                "medicine_id": "med-1", "batch_id": "batch-1", "medicine_name": "Paracetamol",
                "hsn_code": "30049099", "batch_number": "B1", "expiry": "2999-12-31",
                "units": 1, "free_units": 0, "discount_bp": 0,
                "unit_price_paise": 20000, "gst_rate_percent": 12,
                "taxable_paise": paid.taxable.paise(), "cgst_paise": paid.cgst.paise(),
                "sgst_paise": paid.sgst.paise(), "total_paise": paid.total.paise(),
                "cost_per_unit_paise": 12500
            },
            {
                "medicine_id": "med-1", "batch_id": "batch-2", "medicine_name": "Paracetamol",
                "hsn_code": "30049099", "batch_number": "B2", "expiry": "2999-12-31",
                "units": 1, "free_units": 1, "discount_bp": 0,
                "unit_price_paise": 20000, "gst_rate_percent": 12,
                "taxable_paise": 0, "cgst_paise": 0, "sgst_paise": 0,
                "total_paise": 0, "cost_per_unit_paise": 12500
            }
        ]
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let header: (i64, i64, i64) = sqlx::query_as(
        "SELECT total_paise, loyalty_discount_paise, loyalty_points_redeemed
         FROM cloud_invoices",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(header, (totals.grand_total.paise() - 500, 500, 5));
    let items: (i64, i64, i64) =
        sqlx::query_as("SELECT COUNT(*), SUM(free_units), SUM(units) FROM cloud_invoice_items")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(items, (2, 1, 2));
}
