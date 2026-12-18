use dzybills_cloud::{CloudStore, serve};
use dzybills_domain::{
    BusinessDate, DeviceCredentials, DrugSchedule, InvoiceDraft, MedicineDraft, Money,
    OnboardingDraft, PackConfiguration, PaymentMode, Role, SaleLineDraft, StockReceipt, SyncScope,
    UserDraft,
};
use dzybills_storage::{
    Database, RemoteSyncAction, RemoteSyncConfig, RemoteTransport, StorageError,
};
use tokio::{net::TcpListener, runtime::Runtime, sync::oneshot};

fn onboarding() -> OnboardingDraft {
    OnboardingDraft {
        pharmacy_name: "Remote Pharmacy".into(),
        proprietor_name: "Owner".into(),
        address: "Chennai".into(),
        state: "Tamil Nadu".into(),
        gstin: None,
        drug_license_number: None,
        pharmacist_name: "Pharmacist".into(),
        pharmacist_registration_number: "TN-1".into(),
        invoice_prefix: "A".into(),
        username: "owner".into(),
        password: "correct-horse".into(),
    }
}

fn config(endpoint: &str) -> RemoteSyncConfig {
    RemoteSyncConfig {
        endpoint: endpoint.into(),
        device_id: "device-a".into(),
        secret: "synthetic-test-secret-32-bytes-long".into(),
    }
}

#[test]
fn remote_settings_are_persistent_permission_gated_and_reset_cursor_on_identity_change() {
    let runtime = Runtime::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    runtime.block_on(async {
        let db = Database::connect(directory.path().join("local.sqlite"))
            .await
            .unwrap();
        let owner = db.onboard(&onboarding()).await.unwrap().primary_user_id;
        let cashier = db
            .create_user(
                &UserDraft {
                    username: "cashier".into(),
                    display_name: "Cashier".into(),
                    password: "correct-horse".into(),
                    role_codes: vec![Role::Cashier.code().into()],
                },
                Some(&owner),
            )
            .await
            .unwrap();
        assert!(matches!(
            db.save_remote_sync_config(&config("http://127.0.0.1:8787"), Some(&cashier.id))
                .await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            db.remote_sync_settings(Some(&cashier.id)).await,
            Err(StorageError::Forbidden)
        ));
        db.save_remote_sync_config(&config("http://127.0.0.1:8787/"), Some(&owner))
            .await
            .unwrap();
        let settings = db
            .remote_sync_settings(Some(&owner))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settings.config.endpoint, "http://127.0.0.1:8787");
        db.record_remote_sync_result(&settings, 12, Some("offline"), Some(&owner))
            .await
            .unwrap();
        db.record_remote_sync_result(&settings, 3, None, Some(&owner))
            .await
            .unwrap();
        let reopened = Database::connect(directory.path().join("local.sqlite"))
            .await
            .unwrap();
        assert_eq!(
            reopened
                .remote_sync_settings(Some(&owner))
                .await
                .unwrap()
                .unwrap()
                .cursor,
            12
        );
        reopened
            .save_remote_sync_config(&config("http://127.0.0.1:8788"), Some(&owner))
            .await
            .unwrap();
        let changed = reopened
            .remote_sync_settings(Some(&owner))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(changed.cursor, 0);
        assert!(changed.last_error.is_none());
        assert!(
            reopened
                .record_remote_sync_result(&settings, 99, None, Some(&owner))
                .await
                .is_err()
        );
    });
}

#[test]
fn remote_config_rejects_insecure_remote_urls_and_embedded_credentials() {
    for endpoint in [
        "http://example.com",
        "https://user:password@example.com",
        "https://example.com/?token=x",
        "https://example.com/#x",
        "file:///tmp/test",
        "https://example.com/base",
    ] {
        assert!(config(endpoint).validate().is_err(), "{endpoint}");
    }
    assert!(config("https://cloud.example.com").validate().is_ok());
    assert!(config("http://127.0.0.1:8787").validate().is_ok());
}

async fn finalized_invoice(db: &Database, owner: &str) {
    let medicine = db
        .create_medicine(&MedicineDraft {
            name: "Paracetamol".into(),
            generic_name: None,
            manufacturer: None,
            strength: None,
            dosage_form: "Tablet".into(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".into(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 1,
            barcode: None,
        })
        .await
        .unwrap();
    db.receive_stock(
        &medicine,
        &StockReceipt {
            batch_number: "B1".into(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units: 4,
            cost_per_unit: Money::from_paise(12500),
            mrp_per_unit: Money::from_paise(20000),
        },
        Some(owner),
    )
    .await
    .unwrap();
    db.create_invoice(
        &InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: None,
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Upi,
            lines: vec![SaleLineDraft {
                medicine_id: medicine,
                units: 3,
                discount_bp: 0,
            }],
        },
        Some(owner),
    )
    .await
    .unwrap();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end two-client push/pull/token-refresh scenario stays one flow"
)]
fn two_clients_push_materialized_invoice_and_pull_with_token_refresh() {
    let runtime = Runtime::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (db, owner, store, endpoint, stop, task, scope) = runtime.block_on(async {
        let db = Database::connect(directory.path().join("local.sqlite"))
            .await
            .unwrap();
        let result = db.onboard(&onboarding()).await.unwrap();
        let scope = SyncScope {
            tenant_id: result.installation.tenant_id,
            branch_id: result.installation.branch_id,
            terminal_id: result.installation.terminal_id,
        };
        finalized_invoice(&db, &result.primary_user_id).await;
        let store = CloudStore::in_memory().await.unwrap();
        store
            .provision_device(&DeviceCredentials {
                device_id: "device-a".into(),
                secret: config("").secret,
                scope: scope.clone(),
            })
            .await
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        db.save_remote_sync_config(&config(&endpoint), Some(&result.primary_user_id))
            .await
            .unwrap();
        let (stop, stopped) = oneshot::channel();
        let service = store.clone();
        let task = tokio::spawn(serve(listener, service, async {
            stopped.await.unwrap();
        }));
        (
            db,
            result.primary_user_id,
            store,
            endpoint,
            stop,
            task,
            scope,
        )
    });
    db.run_remote_sync(runtime.handle(), &owner, RemoteSyncAction::TestConnection)
        .unwrap();
    let report = db
        .run_remote_sync(runtime.handle(), &owner, RemoteSyncAction::Push)
        .unwrap();
    // Medicine + batch + stock receipt + invoice events are all pending.
    assert_eq!(report.processed, 4);
    let mut second_scope = scope;
    second_scope.terminal_id = "second-terminal".into();
    let mut second_config = config(&endpoint);
    second_config.device_id = "device-b".into();
    runtime
        .block_on(store.provision_device(&DeviceCredentials {
            device_id: second_config.device_id.clone(),
            secret: second_config.secret.clone(),
            scope: second_scope.clone(),
        }))
        .unwrap();
    let second = RemoteTransport::new(&second_config, &second_scope).unwrap();
    let page = second.pull(0, 10).unwrap();
    assert_eq!(page.events.len(), 4);
    let mut entity_types: Vec<&str> = page
        .events
        .iter()
        .map(|item| item.event.entity_type.as_str())
        .collect();
    entity_types.sort_unstable();
    assert_eq!(
        entity_types,
        ["batch", "invoice", "medicine", "stock_receipt"]
    );
    let values: (i64, i64, i64) = runtime
        .block_on(
            sqlx::query_as("SELECT total_paise, taxable_paise, cgst_paise FROM cloud_invoices")
                .fetch_one(store.pool()),
        )
        .unwrap();
    assert_eq!(values, (60000, 53571, 3214));
    let medicine_name: String = runtime
        .block_on(async {
            sqlx::query_scalar::<_, String>("SELECT name FROM cloud_medicines")
                .fetch_one(store.pool())
                .await
        })
        .unwrap();
    assert_eq!(medicine_name, "Paracetamol");
    let rows: (i64, i64) = runtime.block_on(sqlx::query_as("SELECT (SELECT COUNT(*) FROM cloud_invoice_items), (SELECT COALESCE(SUM(amount_paise), 0) FROM cloud_invoice_tenders)").fetch_one(store.pool())).unwrap();
    assert_eq!(rows, (1, 60000));
    runtime
        .block_on(sqlx::query("UPDATE cloud_sessions SET expires_at=0").execute(store.pool()))
        .unwrap();
    assert!(second.pull(page.next_cursor, 10).unwrap().events.is_empty());
    let report = db
        .run_remote_sync(runtime.handle(), &owner, RemoteSyncAction::Pull)
        .unwrap();
    assert_eq!(report.processed, 4);
    assert_eq!(report.cursor, page.next_cursor);
    assert_eq!(
        db.run_remote_sync(runtime.handle(), &owner, RemoteSyncAction::Pull)
            .unwrap()
            .processed,
        0
    );
    runtime.block_on(async {
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    });
}

#[test]
fn worker_records_connection_failures_without_marking_pending_events_sent() {
    let runtime = Runtime::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (db, owner) = runtime.block_on(async {
        let db = Database::connect(directory.path().join("local.sqlite"))
            .await
            .unwrap();
        let owner = db.onboard(&onboarding()).await.unwrap().primary_user_id;
        finalized_invoice(&db, &owner).await;
        // Bind and release a local ephemeral port; failure is immediate, without an external network.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        db.save_remote_sync_config(&config(&endpoint), Some(&owner))
            .await
            .unwrap();
        (db, owner)
    });
    assert!(
        db.run_remote_sync(runtime.handle(), &owner, RemoteSyncAction::TestConnection)
            .is_err()
    );
    assert!(
        runtime
            .block_on(db.remote_sync_settings(Some(&owner)))
            .unwrap()
            .unwrap()
            .last_error
            .is_some()
    );
    assert!(
        db.run_remote_sync(runtime.handle(), &owner, RemoteSyncAction::Push)
            .is_err()
    );
    let pending = runtime
        .block_on(db.pending_sync_events(Some(&owner), 10))
        .unwrap();
    // Medicine + batch + stock receipt + invoice events are pending and failed.
    assert_eq!(pending.len(), 4);
    assert!(pending.iter().all(|event| {
        event.status == dzybills_domain::SyncStatus::Failed
            && event.attempts == 1
            && event.sent_at.is_none()
    }));
}

#[tokio::test]
async fn remote_transport_rejects_execution_inside_an_async_runtime() {
    let scope = SyncScope {
        tenant_id: "t".into(),
        branch_id: "b".into(),
        terminal_id: "p".into(),
    };
    assert!(RemoteTransport::new(&config("http://127.0.0.1:8787"), &scope).is_err());
}
