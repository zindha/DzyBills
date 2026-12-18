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
async fn cumulative_fefo_discount_rounding_is_accepted() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut event = common::invoice();
    event.event_id = "cumulative-discount".into();
    event.entity_id = "invoice-cumulative".into();
    event.payload_json = serde_json::json!({
        "invoice_number": "A/2026-27/0011", "payment_mode": "upi",
        "taxable_paise": 189, "cgst_paise": 0, "sgst_paise": 0,
        "round_off_paise": 11, "total_paise": 200, "created_at": 100,
        "lines": [
            {
                "medicine_id": "med-1", "batch_id": "batch-1", "medicine_name": "Paracetamol",
                "hsn_code": "30049099", "batch_number": "B1", "expiry": "2999-12-31",
                "units": 1, "free_units": 0, "discount_bp": 1000,
                "unit_price_paise": 105, "gst_rate_percent": 0,
                "taxable_paise": 94, "cgst_paise": 0, "sgst_paise": 0,
                "total_paise": 94, "cost_per_unit_paise": 50
            },
            {
                "medicine_id": "med-1", "batch_id": "batch-2", "medicine_name": "Paracetamol",
                "hsn_code": "30049099", "batch_number": "B2", "expiry": "2999-12-31",
                "units": 1, "free_units": 0, "discount_bp": 1000,
                "unit_price_paise": 105, "gst_rate_percent": 0,
                "taxable_paise": 95, "cgst_paise": 0, "sgst_paise": 0,
                "total_paise": 95, "cost_per_unit_paise": 50
            }
        ]
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
}

#[tokio::test]
async fn split_tenders_materialize_and_mismatch_is_rejected() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut event = common::invoice();
    let mut value: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap();
    value["tenders"] = serde_json::json!([
        {"mode": "upi", "amount_paise": 20000},
        {"mode": "cash", "amount_paise": 40000},
    ]);
    event.payload_json = value.to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);

    let tenders: Vec<(String, i64)> =
        sqlx::query_as("SELECT mode, amount_paise FROM cloud_invoice_tenders ORDER BY position")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        tenders,
        [("upi".to_owned(), 20_000), ("cash".to_owned(), 40_000)]
    );
    let payments: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cloud_payments")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(
        payments, 0,
        "split payloads must not add a single-mode payment row"
    );

    let mut bad = common::invoice();
    bad.event_id = "bad-tenders".into();
    bad.entity_id = "invoice-bad-tenders".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad.payload_json).unwrap();
    value["tenders"] = serde_json::json!([{"mode": "upi", "amount_paise": 59999}]);
    bad.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad], 201).await,
        Err(CloudError::Validation(_))
    ));
}

#[tokio::test]
async fn purchase_bill_materializes_header_and_lines() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut event = common::invoice();
    event.event_id = "purchase-event".into();
    event.entity_id = "purchase-1".into();
    event.entity_type = "purchase_bill".into();
    event.payload_json = serde_json::json!({
        "invoice_number": "PB-1", "invoice_date": "2026-12-01",
        "supplier_id": "supplier-1", "supplier_name": "Chennai Pharma",
        "notes": null, "total_paise": 1500, "tax_paise": 180,
        "grand_total_paise": 1680, "created_by_user_id": null, "created_at": 100,
        "finalized": true,
        "lines": [{
            "id": "line-1",
            "medicine_id": "med-1", "batch_id": "batch-1", "medicine_name": "Paracetamol",
            "batch_number": "B1", "expiry": "2999-12-31", "units": 10, "free_units": 0, "units_on_hand": 10,
            "unit_cost_paise": 150, "mrp_paise": 200, "line_total_paise": 1500,
            "gst_rate": 12, "inter_state": false,
            "taxable_paise": 1500, "cgst_paise": 90, "sgst_paise": 90, "igst_paise": 0
        }]
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);

    let header: (String, i64, i64, i64) = sqlx::query_as(
        "SELECT invoice_number, taxable_paise, tax_paise, grand_total_paise FROM cloud_purchase_bills",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(header, ("PB-1".to_owned(), 1500, 180, 1680));
    let line: (String, i64, i64) =
        sqlx::query_as("SELECT medicine_name, units, total_paise FROM cloud_purchase_bill_lines")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(line, ("Paracetamol".to_owned(), 10, 1500));
}

#[tokio::test]
async fn medicine_master_materializes_with_barcodes_and_rejects_bad_gst() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut event = common::invoice();
    event.event_id = "medicine-event".into();
    event.entity_id = "med-remote-1".into();
    event.entity_type = "medicine".into();
    event.payload_json = serde_json::json!({
        "medicine_id": "med-remote-1", "name": "Dolo 650", "generic_name": "Paracetamol",
        "manufacturer": "Micro Labs", "strength": "650 mg", "dosage_form": "Tablet",
        "schedule": "general", "hsn_code": "30049099", "gst_rate_percent": 12,
        "units_per_strip": 10, "strips_per_box": 10, "reorder_level_units": 20,
        "rack": "R1", "bin": "B2", "ptr_per_unit_paise": null,
        "barcodes": ["8901234567890"], "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&event), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);

    let row: (String, String, i64) =
        sqlx::query_as("SELECT name, schedule, gst_rate_percent FROM cloud_medicines")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(row, ("Dolo 650".to_owned(), "general".to_owned(), 12));
    let barcodes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cloud_medicine_barcodes")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(barcodes, 1);

    let mut bad = event.clone();
    bad.event_id = "medicine-bad".into();
    bad.entity_id = "med-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad.payload_json).unwrap();
    value["gst_rate_percent"] = 7.into();
    bad.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad], 201).await,
        Err(CloudError::Validation(_))
    ));
}

#[tokio::test]
async fn customer_supplier_doctor_masters_materialize_and_bad_phone_is_rejected() {
    let store = CloudStore::in_memory().await.unwrap();

    let mut customer = common::invoice();
    customer.event_id = "customer-event".into();
    customer.entity_id = "customer-remote-1".into();
    customer.entity_type = "customer".into();
    customer.payload_json = serde_json::json!({
        "customer_id": "customer-remote-1", "name": "Meena", "phone": "9876543210",
        "address": null, "gstin": null, "account_type": "retail",
        "trade_discount_bp": 0, "credit_limit_paise": null, "minimum_order_paise": null,
        "is_active": true, "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&customer), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);

    let mut supplier = common::invoice();
    supplier.event_id = "supplier-event".into();
    supplier.entity_id = "supplier-remote-1".into();
    supplier.entity_type = "supplier".into();
    supplier.payload_json = serde_json::json!({
        "supplier_id": "supplier-remote-1", "name": "Chennai Pharma",
        "phone": "9876543210", "gstin": "33ABCDE1234F1Z5", "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&supplier), 201)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);

    let mut doctor = common::invoice();
    doctor.event_id = "doctor-event".into();
    doctor.entity_id = "doctor-remote-1".into();
    doctor.entity_type = "doctor".into();
    doctor.payload_json = serde_json::json!({
        "doctor_id": "doctor-remote-1", "name": "Dr. Priya",
        "registration_number": "TN-001", "specialty": "General", "phone": "9876543211",
        "commission_bp": 500, "is_active": true, "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&doctor), 202)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);

    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM cloud_customers), (SELECT COUNT(*) FROM cloud_suppliers), (SELECT COUNT(*) FROM cloud_doctors)",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(counts, (1, 1, 1));

    let mut bad = customer.clone();
    bad.event_id = "customer-bad".into();
    bad.entity_id = "customer-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad.payload_json).unwrap();
    value["phone"] = "12345".into();
    bad.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad], 203).await,
        Err(CloudError::Validation(_))
    ));
}

#[tokio::test]
async fn batch_upsert_materializes_and_stock_receipt_passes_through() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut batch = common::invoice();
    batch.event_id = "batch-event".into();
    batch.entity_id = "batch-remote-1".into();
    batch.entity_type = "batch".into();
    batch.operation = "create".into();
    batch.payload_json = serde_json::json!({
        "batch_id": "batch-remote-1", "medicine_id": "med-1", "batch_number": "B1",
        "expiry": "2999-12-31", "received_on": "2026-12-01", "units_received": 40,
        "unit_cost_paise": 12500, "mrp_per_unit_paise": 20000, "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&batch), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let stored: (String, i64, i64) = sqlx::query_as(
        "SELECT batch_number, units_received, mrp_per_unit_paise FROM cloud_batches",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(stored, ("B1".to_owned(), 40, 20_000));

    let mut bad = batch.clone();
    bad.event_id = "batch-bad".into();
    bad.entity_id = "batch-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad.payload_json).unwrap();
    value["expiry"] = "not-a-date".into();
    value["batch_id"] = "batch-remote-2".into();
    bad.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad], 201).await,
        Err(CloudError::Validation(_))
    ));

    let mut receipt = common::invoice();
    receipt.event_id = "receipt-event".into();
    receipt.entity_id = "receipt-remote-1".into();
    receipt.entity_type = "stock_receipt".into();
    receipt.payload_json = serde_json::json!({
        "medicine_id": "med-1", "batch_id": "batch-remote-1", "batch_number": "B1",
        "expiry": "2999-12-31", "received_on": "2026-12-01", "units": 5,
        "unit_cost_paise": 12500, "mrp_paise": 20000, "units_on_hand": 45,
        "reference": "B1", "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&receipt), 202)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let pulled = store.pull(&common::scope(), 0, 100).await.unwrap();
    assert!(
        pulled
            .events
            .iter()
            .any(|item| item.event.entity_type == "stock_receipt")
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one test covers materialization and each rejection for ledger payments"
)]
async fn ledger_payments_materialize_and_bad_values_are_rejected() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut payment = common::invoice();
    payment.event_id = "pay-event".into();
    payment.entity_id = "pay-remote-1".into();
    payment.entity_type = "customer_payment".into();
    payment.payload_json = serde_json::json!({
        "customer_id": "cust-1", "amount_paise": 5000, "note": "counter", "created_at": 100
    })
    .to_string();
    let mut opening = payment.clone();
    opening.event_id = "open-event".into();
    opening.entity_id = "open-remote-1".into();
    opening.entity_type = "customer_opening_balance".into();
    opening.payload_json = serde_json::json!({
        "customer_id": "cust-1", "amount_paise": 8000, "note": null, "created_at": 100
    })
    .to_string();
    let mut supplier_payment = payment.clone();
    supplier_payment.event_id = "sup-pay-event".into();
    supplier_payment.entity_id = "sup-remote-1".into();
    supplier_payment.entity_type = "supplier_payment".into();
    supplier_payment.payload_json = serde_json::json!({
        "supplier_id": "sup-1", "purchase_order_id": null, "po_number": null,
        "amount_paise": 7000, "mode": "bank", "reference": "CHQ-1",
        "paid_on": "2026-12-01", "notes": null, "created_at": 100
    })
    .to_string();
    let mut payout = payment.clone();
    payout.event_id = "doc-pay-event".into();
    payout.entity_id = "doc-remote-1".into();
    payout.entity_type = "doctor_payout".into();
    payout.payload_json = serde_json::json!({
        "doctor_id": "doc-1", "amount_paise": 3000, "mode": "upi", "reference": null,
        "note": "November", "paid_on": "2026-12-02", "created_at": 100
    })
    .to_string();
    for (index, event) in [&payment, &opening, &supplier_payment, &payout]
        .into_iter()
        .enumerate()
    {
        let result = store
            .push(
                &common::scope(),
                std::slice::from_ref(event),
                200 + i64::try_from(index).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    }
    let payment_row: (String, i64, Option<String>) = sqlx::query_as(
        "SELECT kind, amount_paise, note FROM cloud_customer_payments WHERE id = 'pay-remote-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        payment_row,
        ("payment".to_owned(), 5_000, Some("counter".to_owned()))
    );
    let opening_row: (String, i64) = sqlx::query_as(
        "SELECT kind, amount_paise FROM cloud_customer_payments WHERE id = 'open-remote-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(opening_row, ("opening".to_owned(), 8_000));
    let supplier_row: (String, i64, String, Option<String>, String) = sqlx::query_as(
        "SELECT supplier_id, amount_paise, mode, reference, paid_on FROM cloud_supplier_payments",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        supplier_row,
        (
            "sup-1".to_owned(),
            7_000,
            "bank".to_owned(),
            Some("CHQ-1".to_owned()),
            "2026-12-01".to_owned()
        )
    );
    let payout_row: (String, i64, String, Option<String>) =
        sqlx::query_as("SELECT doctor_id, amount_paise, mode, note FROM cloud_doctor_payouts")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(
        payout_row,
        (
            "doc-1".to_owned(),
            3_000,
            "upi".to_owned(),
            Some("November".to_owned())
        )
    );

    let mut bad_amount = payment.clone();
    bad_amount.event_id = "pay-bad-event".into();
    bad_amount.entity_id = "pay-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_amount.payload_json).unwrap();
    value["amount_paise"] = 0.into();
    bad_amount.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_amount], 210).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_mode = supplier_payment.clone();
    bad_mode.event_id = "sup-bad-event".into();
    bad_mode.entity_id = "sup-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_mode.payload_json).unwrap();
    value["mode"] = "card".into();
    bad_mode.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_mode], 211).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_date = payout.clone();
    bad_date.event_id = "doc-bad-event".into();
    bad_date.entity_id = "doc-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_date.payload_json).unwrap();
    value["paid_on"] = "not-a-date".into();
    bad_date.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_date], 212).await,
        Err(CloudError::Validation(_))
    ));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one test covers materialization and each rejection for daybook and promises"
)]
async fn daybook_and_promises_materialize_and_bad_values_are_rejected() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut expense = common::invoice();
    expense.event_id = "exp-event".into();
    expense.entity_id = "exp-remote-1".into();
    expense.entity_type = "expense".into();
    expense.payload_json = serde_json::json!({
        "business_date": "2026-12-01", "category": "rent", "amount_paise": 50000,
        "mode": "bank", "note": "December rent", "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&expense), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let expense_row: (String, i64, String) = sqlx::query_as(
        "SELECT category, amount_paise, mode FROM cloud_expenses WHERE id = 'exp-remote-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(expense_row, ("rent".to_owned(), 50_000, "bank".to_owned()));

    let mut delete = expense.clone();
    delete.event_id = "exp-del-event".into();
    delete.operation = "delete".into();
    delete.payload_json = serde_json::json!({
        "business_date": "2026-12-01", "created_at": 100
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&delete), 201)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cloud_expenses")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(remaining, 0);

    let mut recon = expense.clone();
    recon.event_id = "recon-event".into();
    recon.entity_id = "recon-remote-1".into();
    recon.entity_type = "cash_reconciliation".into();
    recon.payload_json = serde_json::json!({
        "ledger_date": "2026-12-01", "opening_cash_paise": 10000, "counted_cash_paise": 9000,
        "note": null, "cash_sales_paise": 0, "cash_refunds_paise": 0, "cash_expenses_paise": 0,
        "cash_supplier_payments_paise": 0, "expected_cash_paise": 10000, "variance_paise": -1000,
        "reconciled_at": 102, "created_at": 100
    })
    .to_string();
    let mut recon_update = recon.clone();
    recon_update.event_id = "recon-update-event".into();
    recon_update.entity_id = "recon-remote-2".into();
    recon_update.operation = "update".into();
    recon_update.payload_json = serde_json::json!({
        "ledger_date": "2026-12-01", "opening_cash_paise": 10000, "counted_cash_paise": 9500,
        "note": "recount", "cash_sales_paise": 100, "cash_refunds_paise": 0, "cash_expenses_paise": 0,
        "cash_supplier_payments_paise": 0, "expected_cash_paise": 10100, "variance_paise": -600,
        "reconciled_at": 103, "created_at": 100
    })
    .to_string();
    for (index, event) in [&recon, &recon_update].into_iter().enumerate() {
        let result = store
            .push(
                &common::scope(),
                std::slice::from_ref(event),
                202 + i64::try_from(index).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    }
    let recon_rows: (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), MAX(counted_cash_paise), MAX(variance_paise) FROM cloud_cash_reconciliations",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(recon_rows, (1, 9_500, -600));

    let mut promise = expense.clone();
    promise.event_id = "promise-event".into();
    promise.entity_id = "promise-remote-1".into();
    promise.entity_type = "promise_order".into();
    promise.payload_json = serde_json::json!({
        "medicine_id": null, "medicine_name": "Sunphan", "quantity": 2,
        "customer_id": null, "customer_name": "Meena", "customer_phone": null,
        "substitute_medicine_id": null, "status": "open", "notes": null,
        "fulfilled_invoice_number": null, "fulfilled_at": null, "created_at": 100
    })
    .to_string();
    let mut promise_update = promise.clone();
    promise_update.event_id = "promise-update-event".into();
    promise_update.operation = "update".into();
    promise_update.payload_json = serde_json::json!({
        "medicine_id": null, "medicine_name": "Sunphan", "quantity": 2,
        "customer_id": null, "customer_name": "Meena", "customer_phone": null,
        "substitute_medicine_id": null, "status": "fulfilled", "notes": null,
        "fulfilled_invoice_number": "A/26-27/0007", "fulfilled_at": 105, "created_at": 100
    })
    .to_string();
    for (index, event) in [&promise, &promise_update].into_iter().enumerate() {
        let result = store
            .push(
                &common::scope(),
                std::slice::from_ref(event),
                204 + i64::try_from(index).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    }
    let promise_row: (String, Option<String>) = sqlx::query_as(
        "SELECT status, fulfilled_invoice_number FROM cloud_promise_orders WHERE id = 'promise-remote-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        promise_row,
        ("fulfilled".to_owned(), Some("A/26-27/0007".to_owned()))
    );

    let mut bad_category = expense.clone();
    bad_category.event_id = "exp-bad-event".into();
    bad_category.entity_id = "exp-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_category.payload_json).unwrap();
    value["category"] = "luxury".into();
    bad_category.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_category], 210).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_opening = recon.clone();
    bad_opening.event_id = "recon-bad-event".into();
    bad_opening.entity_id = "recon-remote-9".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_opening.payload_json).unwrap();
    value["opening_cash_paise"] = (-5).into();
    bad_opening.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_opening], 211).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_quantity = promise.clone();
    bad_quantity.event_id = "promise-bad-event".into();
    bad_quantity.entity_id = "promise-remote-9".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_quantity.payload_json).unwrap();
    value["quantity"] = 0.into();
    bad_quantity.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_quantity], 212).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_status = promise.clone();
    bad_status.event_id = "promise-bad2-event".into();
    bad_status.entity_id = "promise-remote-8".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_status.payload_json).unwrap();
    value["status"] = "pending".into();
    bad_status.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_status], 213).await,
        Err(CloudError::Validation(_))
    ));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one test covers materialization and each rejection for stock transfers"
)]
async fn stock_transfers_materialize_and_bad_values_are_rejected() {
    let store = CloudStore::in_memory().await.unwrap();
    let mut create = common::invoice();
    create.event_id = "transfer-event".into();
    create.entity_id = "transfer-remote-1".into();
    create.entity_type = "stock_transfer".into();
    create.payload_json = serde_json::json!({
        "transfer_number": "TR/26-27/0001", "from_branch_id": "branch-a",
        "to_branch_id": "branch-b", "status": "in_transit", "notes": null, "created_at": 100,
        "lines": [{
            "id": "tline-1", "source_medicine_id": "med-1", "source_batch_id": "batch-1",
            "medicine_name": "Paracetamol", "generic_name": null, "manufacturer": null,
            "strength": null, "dosage_form": "Tablet", "schedule": "general",
            "hsn_code": "30049099", "gst_rate": 12, "units_per_strip": 10, "strips_per_box": 10,
            "reorder_level_units": 1, "rack": null, "bin": null, "batch_number": "A1",
            "expiry_date": "2999-12-31", "units": 3, "cost_per_unit_paise": 100,
            "mrp_per_unit_paise": 200
        }]
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&create), 200)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let header: (String, String, String) = sqlx::query_as(
        "SELECT transfer_number, status, to_branch_id FROM cloud_stock_transfers WHERE id = 'transfer-remote-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        header,
        (
            "TR/26-27/0001".to_owned(),
            "in_transit".to_owned(),
            "branch-b".to_owned()
        )
    );

    let mut receive = create.clone();
    receive.event_id = "transfer-receive-event".into();
    receive.operation = "update".into();
    receive.payload_json = serde_json::json!({
        "transfer_number": "TR/26-27/0001", "from_branch_id": "branch-a",
        "to_branch_id": "branch-b", "status": "received", "received_at": 110, "created_at": 100,
        "lines": [{
            "id": "tline-1", "received_units": 3, "medicine_id": "dest-med-1",
            "batch_id": "dest-batch-1", "medicine_name": "Paracetamol", "generic_name": null,
            "manufacturer": null, "strength": null, "dosage_form": "Tablet",
            "schedule": "general", "hsn_code": "30049099", "gst_rate": 12,
            "units_per_strip": 10, "strips_per_box": 10, "reorder_level_units": 1,
            "rack": null, "bin": null, "batch_number": "A1", "expiry_date": "2999-12-31",
            "cost_per_unit_paise": 100, "mrp_per_unit_paise": 200, "received_on": "2026-12-16"
        }]
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&receive), 201)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let line: (i64, i64) = sqlx::query_as(
        "SELECT units, received_units FROM cloud_stock_transfer_lines WHERE id = 'tline-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(line, (3, 3));
    let status: String = sqlx::query_scalar(
        "SELECT status FROM cloud_stock_transfers WHERE id = 'transfer-remote-1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(status, "received");

    let mut cancel_create = create.clone();
    cancel_create.event_id = "transfer2-event".into();
    cancel_create.entity_id = "transfer-remote-2".into();
    let mut value: serde_json::Value = serde_json::from_str(&cancel_create.payload_json).unwrap();
    value["transfer_number"] = "TR/26-27/0002".into();
    cancel_create.payload_json = value.to_string();
    store
        .push(&common::scope(), std::slice::from_ref(&cancel_create), 202)
        .await
        .unwrap();
    let mut cancel = cancel_create.clone();
    cancel.event_id = "transfer-cancel-event".into();
    cancel.operation = "update".into();
    cancel.payload_json = serde_json::json!({
        "transfer_number": "TR/26-27/0002", "from_branch_id": "branch-a",
        "to_branch_id": "branch-b", "status": "cancelled", "created_at": 100,
        "lines": [{ "id": "tline-1", "restore_units": 3 }]
    })
    .to_string();
    let result = store
        .push(&common::scope(), std::slice::from_ref(&cancel), 203)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let status: String = sqlx::query_scalar(
        "SELECT status FROM cloud_stock_transfers WHERE id = 'transfer-remote-2'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(status, "cancelled");

    let mut bad_gst = create.clone();
    bad_gst.event_id = "transfer-bad-event".into();
    bad_gst.entity_id = "transfer-remote-9".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_gst.payload_json).unwrap();
    value["lines"][0]["gst_rate"] = 13.into();
    bad_gst.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_gst], 210).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_status = receive.clone();
    bad_status.event_id = "transfer-bad2-event".into();
    bad_status.entity_id = "transfer-remote-8".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_status.payload_json).unwrap();
    value["status"] = "pending".into();
    bad_status.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_status], 211).await,
        Err(CloudError::Validation(_))
    ));
    let mut bad_received = receive.clone();
    bad_received.event_id = "transfer-bad3-event".into();
    bad_received.entity_id = "transfer-remote-7".into();
    let mut value: serde_json::Value = serde_json::from_str(&bad_received.payload_json).unwrap();
    value["lines"][0]["received_units"] = 0.into();
    bad_received.payload_json = value.to_string();
    assert!(matches!(
        store.push(&common::scope(), &[bad_received], 212).await,
        Err(CloudError::Validation(_))
    ));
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
