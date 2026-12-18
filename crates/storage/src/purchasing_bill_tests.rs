//! Direct purchase bill integration tests against isolated SQLite databases.

use dzybills_domain::{
    BusinessDate, DrugSchedule, InventoryError, MedicineDraft, Money, PackConfiguration,
    PurchaseBillDraft, PurchaseBillError, PurchaseBillLineDraft, Role, StockReceipt, SupplierDraft,
    UserDraft,
};
use sqlx::Row;

use crate::{Database, OnboardingDraft, PurchaseBillRecord, StorageError};

async fn prepared() -> (tempfile::TempDir, Database, String, PurchaseBillDraft) {
    let directory = tempfile::tempdir().unwrap();
    let db = Database::connect(directory.path().join("purchase-bills.sqlite"))
        .await
        .unwrap();
    let installed = db
        .onboard(&OnboardingDraft {
            pharmacy_name: "Purchase Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Pharmacist".to_owned(),
            pharmacist_registration_number: "TN-1".to_owned(),
            invoice_prefix: "A".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        })
        .await
        .unwrap();
    let supplier_id = db.create_supplier(&supplier()).await.unwrap();
    let medicine_id = db.create_medicine(&medicine("Paracetamol")).await.unwrap();
    let other = db.create_medicine(&medicine("Amoxicillin")).await.unwrap();
    let draft = PurchaseBillDraft {
        supplier_id,
        invoice_number: " INV/26/001 ".to_owned(),
        invoice_date: BusinessDate::parse("1900-01-01").unwrap(),
        notes: Some(" Deliver before noon ".to_owned()),
        lines: vec![
            line(&medicine_id, "LOT-1", 3, 125, 200),
            line(&other, "LOT-2", 2, 210, 300),
        ],
    };
    (directory, db, installed.primary_user_id, draft)
}

fn supplier() -> SupplierDraft {
    SupplierDraft {
        name: "Supplier".to_owned(),
        phone: None,
        gstin: None,
    }
}

fn medicine(name: &str) -> MedicineDraft {
    MedicineDraft {
        name: name.to_owned(),
        generic_name: None,
        manufacturer: None,
        strength: None,
        dosage_form: "Tablet".to_owned(),
        schedule: DrugSchedule::H,
        hsn_code: "30049099".to_owned(),
        gst_rate_percent: 12,
        pack: PackConfiguration {
            units_per_strip: 10,
            strips_per_box: 10,
        },
        reorder_level_units: 5,
        barcode: None,
    }
}

fn line(id: &str, batch: &str, units: i64, cost: i64, mrp: i64) -> PurchaseBillLineDraft {
    PurchaseBillLineDraft {
        medicine_id: id.to_owned(),
        units,
        free_units: 0,
        unit_cost: Money::from_paise(cost),
        mrp: Money::from_paise(mrp),
        batch_number: batch.to_owned(),
        expiry: BusinessDate::parse("2999-12-31").unwrap(),
        gst_rate_percent: 0,
        inter_state: false,
    }
}

// Counts all transactional side effects, including audit rows unrelated to bills.
async fn counts(db: &Database) -> (i64, i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM purchase_bills), (SELECT COUNT(*) FROM purchase_bill_lines),
         (SELECT COUNT(*) FROM batches), (SELECT COUNT(*) FROM stock_movements),
         (SELECT COUNT(*) FROM audit_logs), (SELECT COUNT(*) FROM sync_outbox)",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn purchase_bill_post_receives_all_lines_and_records_totals() {
    let (_dir, db, owner, draft) = prepared().await;
    let bill = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    assert_eq!(bill.invoice_number, "INV/26/001");
    assert_eq!(bill.invoice_date, "1900-01-01");
    assert_eq!(bill.notes.as_deref(), Some("Deliver before noon"));
    assert_eq!(bill.created_by_user_id.as_deref(), Some(owner.as_str()));
    assert_eq!(bill.total.paise(), 795);
    assert_eq!(bill.lines.len(), 2);
    assert_eq!(bill.lines[0].line_total.paise(), 375);
    assert_eq!(bill.lines[1].line_total.paise(), 420);
    let batches: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise
         FROM batches ORDER BY batch_number",
    )
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(batches, [(3, 3, 125, 200), (2, 2, 210, 300)]);
    let movements: Vec<(String, i64, i64, String, String)> = sqlx::query_as(
        "SELECT kind, units_delta, units_after, reference, actor_user_id FROM stock_movements
         ORDER BY units_delta DESC",
    )
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        movements,
        [
            (
                "purchase".to_owned(),
                3,
                3,
                "INV/26/001".to_owned(),
                owner.clone()
            ),
            (
                "purchase".to_owned(),
                2,
                2,
                "INV/26/001".to_owned(),
                owner.clone()
            ),
        ]
    );
    let stored: (i64, i64) = sqlx::query_as(
        "SELECT total_paise, (SELECT SUM(line_total_paise) FROM purchase_bill_lines)
         FROM purchase_bills",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(stored, (795, 795));
    let masters: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT schedule, hsn_code, gst_rate FROM medicines")
            .fetch_all(&db.pool)
            .await
            .unwrap();
    assert!(
        masters
            .iter()
            .all(|row| row == &("h".to_owned(), "30049099".to_owned(), 12))
    );
    assert_eq!(db.purchase_bills(10).await.unwrap(), [bill]);
}

#[tokio::test]
async fn purchase_bill_tops_up_existing_batch_and_adopts_latest_prices() {
    let (_dir, db, owner, mut draft) = prepared().await;
    draft.lines.truncate(1);
    let received = db
        .receive_stock(
            &draft.lines[0].medicine_id,
            &StockReceipt {
                units: 5,
                cost_per_unit: Money::from_paise(90),
                mrp_per_unit: Money::from_paise(180),
                ..StockReceipt::from(&draft.lines[0])
            },
            None,
        )
        .await
        .unwrap();
    db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    let rows: Vec<(String, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT id, units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise FROM batches",
    ).fetch_all(&db.pool).await.unwrap();
    assert_eq!(rows, [(received.batch_id, 8, 8, 125, 200)]);
    let movement: (i64, String) = sqlx::query_as(
        "SELECT units_after, reference FROM stock_movements WHERE reference = 'INV/26/001'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(movement, (8, "INV/26/001".to_owned()));
    draft.invoice_number = "different-expiry".to_owned();
    draft.lines[0].expiry = BusinessDate::parse("2999-11-30").unwrap();
    db.post_purchase_bill(&draft, None).await.unwrap();
    assert_eq!(counts(&db).await.2, 2);
}

#[tokio::test]
async fn purchase_bill_repeated_batch_lines_keep_separate_movements_and_prices() {
    let (_dir, db, owner, mut draft) = prepared().await;
    draft.lines[1].medicine_id = draft.lines[0].medicine_id.clone();
    draft.lines[1].batch_number = draft.lines[0].batch_number.clone();
    let bill = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    let batches: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT units_on_hand, cost_per_unit_paise, mrp_per_unit_paise FROM batches",
    )
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(batches, [(5, 210, 300)]);
    let movements: Vec<(i64, i64)> =
        sqlx::query_as("SELECT units_delta, units_after FROM stock_movements ORDER BY rowid")
            .fetch_all(&db.pool)
            .await
            .unwrap();
    assert_eq!(movements, [(3, 3), (2, 5)]);
    assert_eq!(bill.lines[0].unit_cost.paise(), 125);
    assert_eq!(bill.lines[1].unit_cost.paise(), 210);
    assert_eq!(bill.total.paise(), 795);
    assert_eq!(db.purchase_bills(10).await.unwrap(), [bill]);
}

#[tokio::test]
async fn purchase_bill_duplicate_invoice_has_no_side_effects() {
    let (_dir, db, owner, mut draft) = prepared().await;
    db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    let before = counts(&db).await;
    draft.invoice_number = "INV/26/001".to_owned();
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::DuplicatePurchaseInvoice)
    ));
    assert_eq!(counts(&db).await, before);
    let units: i64 = sqlx::query_scalar("SELECT SUM(units_on_hand) FROM batches")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(units, 5);
    draft.supplier_id = db.create_supplier(&supplier()).await.unwrap();
    db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    assert_eq!(db.purchase_bills(10).await.unwrap().len(), 2);
}

#[tokio::test]
async fn purchase_bill_unknown_later_medicine_rolls_back_all_receipts() {
    let (_dir, db, owner, mut draft) = prepared().await;
    let before = counts(&db).await;
    draft.lines[1].medicine_id = "missing".to_owned();
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::MedicineNotFound)
    ));
    assert_eq!(counts(&db).await, before);
    assert!(db.purchase_bills(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn purchase_bill_expired_later_line_leaves_no_partial_stock() {
    let (_dir, db, owner, mut draft) = prepared().await;
    let before = counts(&db).await;
    draft.lines[1].expiry = BusinessDate::parse("1900-01-01").unwrap();
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::PurchaseBill(PurchaseBillError::Inventory(
            InventoryError::ExpiredBatch { .. }
        )))
    ));
    assert_eq!(counts(&db).await, before);
}

#[tokio::test]
async fn purchase_bill_post_requires_purchase_permission() {
    let (_dir, db, owner, draft) = prepared().await;
    let cashier = db
        .create_user(
            &UserDraft {
                username: "cashier".to_owned(),
                display_name: "Cashier".to_owned(),
                password: "correct-horse".to_owned(),
                role_codes: vec![Role::Cashier.code().to_owned()],
            },
            Some(&owner),
        )
        .await
        .unwrap();
    let before = counts(&db).await;
    for actor in [&cashier.id, "unknown"] {
        assert!(matches!(
            db.post_purchase_bill(&draft, Some(actor)).await,
            Err(StorageError::Forbidden)
        ));
    }
    sqlx::query("UPDATE users SET is_active = 0 WHERE id = ?")
        .bind(&owner)
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::Forbidden)
    ));
    assert_eq!(counts(&db).await, before);
    // Trusted background/system calls retain the storage API's explicit bypass.
    db.post_purchase_bill(&draft, None).await.unwrap();
}

#[tokio::test]
async fn purchase_bill_audit_and_finalized_outbox_share_the_transaction() {
    let (_dir, db, owner, draft) = prepared().await;
    let before = counts(&db).await;
    let bill = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    let after = counts(&db).await;
    // 2 batch events (one per line) + 1 purchase_bill event.
    assert_eq!(after, (1, 2, 2, 2, before.4 + 1, before.5 + 3));
    let audit = sqlx::query(
        "SELECT actor_user_id, entity_id, occurred_at, payload_json FROM audit_logs
         WHERE event_type = 'PURCHASE_BILL_POSTED'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(audit.get::<String, _>("entity_id"), bill.id);
    assert_eq!(audit.get::<String, _>("actor_user_id"), owner);
    assert_eq!(audit.get::<i64, _>("occurred_at"), bill.created_at);
    let mut events = db.pending_sync_events(Some(&owner), 10).await.unwrap();
    events.retain(|event| event.entity_type == "purchase_bill");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event.entity_type, "purchase_bill");
    assert_eq!(event.entity_id, bill.id);
    assert_eq!(event.operation, "create");
    assert_eq!(event.tenant_id, bill.tenant_id);
    assert_eq!(event.branch_id, bill.branch_id);
    assert_eq!(event.payload_json, audit.get::<String, _>("payload_json"));
    event.validate().unwrap();
    let payload: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap();
    assert_eq!(payload["finalized"], true);
    assert_eq!(payload["total_paise"], 795);
    assert_eq!(payload["lines"][0]["units_on_hand"], 3);
    assert_eq!(payload["lines"][1]["line_total_paise"], 420);
    assert!(payload["lines"][0]["batch_id"].as_str().is_some());
}

#[tokio::test]
async fn purchase_bill_finalized_event_syncs_to_cloud_once() {
    use dzybills_domain::{PushOutcome, SyncScope};

    let (_dir, db, owner, draft) = prepared().await;
    db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    let event = db
        .pending_sync_events(Some(&owner), 10)
        .await
        .unwrap()
        .into_iter()
        .find(|event| event.entity_type == "purchase_bill")
        .expect("purchase bill event");
    let scope = SyncScope {
        tenant_id: event.tenant_id.clone(),
        branch_id: event.branch_id.clone(),
        terminal_id: event.terminal_id.clone().unwrap(),
    };
    let cloud = dzybills_cloud::CloudStore::in_memory().await.unwrap();
    let result = cloud
        .push(&scope, std::slice::from_ref(&event), event.created_at)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::Applied);
    let result = cloud
        .push(&scope, std::slice::from_ref(&event), event.created_at)
        .await
        .unwrap();
    assert_eq!(result.outcomes[0].outcome, PushOutcome::AlreadyApplied);
    let pulled = cloud.pull(&scope, 0, 100).await.unwrap();
    assert_eq!(pulled.events.len(), 1);
    assert_eq!(pulled.events[0].event.payload_json, event.payload_json);
    let mut invalid = event;
    invalid.event_id = "bad-event".to_owned();
    invalid.entity_id = "bad-bill".to_owned();
    let mut payload: serde_json::Value = serde_json::from_str(&invalid.payload_json).unwrap();
    payload["total_paise"] = 796.into();
    invalid.payload_json = payload.to_string();
    assert!(matches!(
        cloud.push(&scope, &[invalid], 0).await,
        Err(dzybills_cloud::CloudError::Validation(_))
    ));
    assert_eq!(cloud.pull(&scope, 0, 100).await.unwrap().events.len(), 1);
}

#[tokio::test]
async fn purchase_bill_outbox_failure_rolls_back_audit_stock_and_lines() {
    let (_dir, db, owner, draft) = prepared().await;
    db.receive_stock(
        &draft.lines[0].medicine_id,
        &StockReceipt {
            units: 5,
            cost_per_unit: Money::from_paise(90),
            mrp_per_unit: Money::from_paise(180),
            ..StockReceipt::from(&draft.lines[0])
        },
        None,
    )
    .await
    .unwrap();
    let before = counts(&db).await;
    sqlx::query(
        "CREATE TRIGGER fail_purchase_outbox BEFORE INSERT ON sync_outbox
         WHEN NEW.entity_type = 'purchase_bill'
         BEGIN SELECT RAISE(ABORT, 'outbox unavailable'); END",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::Database(_))
    ));
    assert_eq!(counts(&db).await, before);
    let batch: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise FROM batches",
    ).fetch_one(&db.pool).await.unwrap();
    assert_eq!(batch, (5, 5, 90, 180));
    sqlx::query("DROP TRIGGER fail_purchase_outbox")
        .execute(&db.pool)
        .await
        .unwrap();
    db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    assert_eq!(counts(&db).await, (1, 2, 2, 3, before.4 + 1, before.5 + 3));
}

#[tokio::test]
async fn purchase_bill_quantity_overflow_rolls_back_earlier_lines() {
    let (_dir, db, owner, mut draft) = prepared().await;
    db.receive_stock(
        &draft.lines[1].medicine_id,
        &StockReceipt {
            units: i64::MAX,
            cost_per_unit: Money::ZERO,
            ..StockReceipt::from(&draft.lines[1])
        },
        None,
    )
    .await
    .unwrap();
    // units_received must also be checked even when stock has since been sold.
    sqlx::query("UPDATE batches SET units_on_hand = 0")
        .execute(&db.pool)
        .await
        .unwrap();
    let before = counts(&db).await;
    draft.lines[1].unit_cost = Money::ZERO;
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::Inventory(InventoryError::QuantityOverflow))
    ));
    assert_eq!(counts(&db).await, before);
    let row: (i64, i64) = sqlx::query_as("SELECT units_received, units_on_hand FROM batches")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(row, (i64::MAX, 0));
}

async fn insert_branch(db: &Database, tenant: &str, branch: &str) {
    sqlx::query(
        "INSERT INTO branches
            (id, tenant_id, name, code, address, state, invoice_prefix, created_at, updated_at)
         VALUES (?, ?, 'Other branch', ?, 'Chennai', 'Tamil Nadu', 'B', 0, 0)",
    )
    .bind(branch)
    .bind(tenant)
    .bind(branch)
    .execute(&db.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn purchase_bills_isolate_branch_receipts_and_history() {
    let (_dir, db, owner, draft) = prepared().await;
    let first = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    insert_branch(&db, &first.tenant_id, "other-branch").await;
    db.switch_branch("other-branch", None, Some(&owner))
        .await
        .unwrap();
    assert!(db.purchase_bills(10).await.unwrap().is_empty());
    let before = counts(&db).await;
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::SupplierNotFound)
    ));
    let mut other = draft.clone();
    other.supplier_id = db.create_supplier(&supplier()).await.unwrap();
    let after_supplier = counts(&db).await;
    assert!(matches!(
        db.post_purchase_bill(&other, Some(&owner)).await,
        Err(StorageError::MedicineNotFound)
    ));
    assert_eq!(counts(&db).await, after_supplier);
    other.lines = vec![line(
        &db.create_medicine(&medicine("Other medicine"))
            .await
            .unwrap(),
        "LOT-1",
        7,
        300,
        500,
    )];
    let second = db.post_purchase_bill(&other, Some(&owner)).await.unwrap();
    assert_eq!(second.invoice_number, first.invoice_number);
    assert_eq!(db.purchase_bills(10).await.unwrap(), [second]);
    db.switch_branch(&first.branch_id, None, Some(&owner))
        .await
        .unwrap();
    assert_eq!(db.purchase_bills(10).await.unwrap(), [first]);
    assert_eq!(before.0, 1);
}

#[tokio::test]
async fn purchase_bills_reject_foreign_tenant_suppliers_medicines_and_actors() {
    let (_dir, db, owner, draft) = prepared().await;
    let context = db.branch_context().await.unwrap();
    sqlx::query(
        "INSERT INTO tenants (id, name, proprietor_name, created_at, updated_at)
         VALUES ('foreign', 'Foreign pharmacy', 'Owner', 0, 0)",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    // Even inconsistent cross-tenant rows sharing the active branch are excluded.
    let other_supplier = db.create_supplier(&supplier()).await.unwrap();
    sqlx::query("UPDATE suppliers SET tenant_id = 'foreign' WHERE id = ?")
        .bind(&other_supplier)
        .execute(&db.pool)
        .await
        .unwrap();
    let mut foreign = draft.clone();
    foreign.supplier_id = other_supplier;
    assert!(matches!(
        db.post_purchase_bill(&foreign, Some(&owner)).await,
        Err(StorageError::SupplierNotFound)
    ));
    sqlx::query("UPDATE medicines SET tenant_id = 'foreign' WHERE id = ?")
        .bind(&draft.lines[1].medicine_id)
        .execute(&db.pool)
        .await
        .unwrap();
    let before = counts(&db).await;
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&owner)).await,
        Err(StorageError::MedicineNotFound)
    ));
    assert_eq!(counts(&db).await, before);
    sqlx::query("UPDATE medicines SET tenant_id = ? WHERE id = ?")
        .bind(&context.tenant_id)
        .bind(&draft.lines[1].medicine_id)
        .execute(&db.pool)
        .await
        .unwrap();
    let foreign_actor = db
        .create_user(
            &UserDraft {
                username: "foreign".to_owned(),
                display_name: "Foreign".to_owned(),
                password: "correct-horse".to_owned(),
                role_codes: vec![Role::Owner.code().to_owned()],
            },
            Some(&owner),
        )
        .await
        .unwrap();
    sqlx::query("UPDATE users SET tenant_id = 'foreign' WHERE id = ?")
        .bind(&foreign_actor.id)
        .execute(&db.pool)
        .await
        .unwrap();
    let before = counts(&db).await;
    assert!(matches!(
        db.post_purchase_bill(&draft, Some(&foreign_actor.id)).await,
        Err(StorageError::Forbidden)
    ));
    assert_eq!(counts(&db).await, before);
    let bill = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    sqlx::query("UPDATE purchase_bills SET tenant_id = 'foreign' WHERE id = ?")
        .bind(&bill.id)
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(db.purchase_bills(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn purchase_bills_history_is_newest_first_with_ordered_lines_and_limits() {
    let (_dir, db, owner, mut draft) = prepared().await;
    let first = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    draft.invoice_number = "INV/26/002".to_owned();
    let second = db.post_purchase_bill(&draft, Some(&owner)).await.unwrap();
    // Force a tie to prove deterministic insertion order independent of UUIDs.
    sqlx::query("UPDATE purchase_bills SET created_at = 1")
        .execute(&db.pool)
        .await
        .unwrap();
    let history = db.purchase_bills(1000).await.unwrap();
    assert_eq!(
        history.iter().map(|bill| &bill.id).collect::<Vec<_>>(),
        [&second.id, &first.id]
    );
    assert_eq!(history[0].lines, second.lines);
    assert_eq!(history[1].lines, first.lines);
    assert_eq!(db.purchase_bills(1).await.unwrap().len(), 1);
    assert_eq!(db.purchase_bills(0).await.unwrap().len(), 1);
    assert_eq!(history[0].total.paise(), 795);
    assert_eq!(history[0].lines[0].medicine_name, "Paracetamol");
    // Names may evolve; immutable posting amounts still read from the bill lines.
    assert_record_prices(&history[0]);
}

fn assert_record_prices(bill: &PurchaseBillRecord) {
    assert_eq!(bill.lines[0].unit_cost.paise(), 125);
    assert_eq!(bill.lines[0].mrp.paise(), 200);
    assert_eq!(bill.lines[0].expiry, "2999-12-31");
}
