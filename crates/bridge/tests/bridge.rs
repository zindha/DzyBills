use base64::{Engine as _, engine::general_purpose::STANDARD};
use dzybills_bridge::{BridgeConfig, BridgeHandle, MAX_BODY_BYTES, MAX_PAGE_BYTES, start_bridge};
use dzybills_storage::Database;
use serde_json::{Value, json};
use sqlx::Row;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{Duration, timeout},
};

const SEED:&str="
INSERT INTO tenants VALUES('tenant','Test pharmacy','Owner',0,0);
INSERT INTO branches(id,tenant_id,name,code,address,state,invoice_prefix,created_at,updated_at) VALUES('branch','tenant','Main','MAIN','Chennai','Tamil Nadu','B1',0,0);
INSERT INTO terminals VALUES('terminal','branch','Counter','POS1',0,0);
INSERT INTO app_settings VALUES('active_branch','branch');
INSERT INTO users(id,tenant_id,branch_id,username,display_name,password_hash,is_active,created_at,updated_at) VALUES('owner','tenant','branch','owner','Owner','unused',1,0,0);
INSERT INTO roles VALUES('owner-role','tenant','OWNER','Owner',0);
INSERT INTO roles VALUES('auditor-role','tenant','AUDITOR','Auditor',0);
INSERT INTO roles VALUES('pharmacist-role','tenant','PHARMACIST','Pharmacist',0);
INSERT INTO roles VALUES('cashier-role','tenant','CASHIER','Cashier',0);
INSERT INTO users(id,tenant_id,branch_id,username,display_name,password_hash,is_active,created_at,updated_at) VALUES('cashier','tenant','branch','cashier','Cashier','unused',1,0,0);
INSERT INTO user_roles VALUES('owner','owner-role',0);
INSERT INTO user_roles VALUES('cashier','cashier-role',0);
INSERT INTO medicines(id,tenant_id,branch_id,name,generic_name,manufacturer,dosage_form,schedule,hsn_code,gst_rate,units_per_strip,strips_per_box,reorder_level_units,created_at,updated_at) VALUES('medicine','tenant','branch','Dolo 650','Paracetamol (650mg)','Micro Labs','Tablet','general','3004',12,10,1,10,0,0);
INSERT INTO medicine_barcodes VALUES('branch','001234567890','medicine',0);
INSERT INTO medicine_catalog(name,normalized_name,mrp_paise,manufacturer,pack,composition,catalog_version) VALUES('Dolo 650','dolo 650',2500,'Micro Labs','10 tablets','Paracetamol (650mg)',1);
";

struct Fixture {
    directory: tempfile::TempDir,
    database: Database,
    handle: BridgeHandle,
}
impl Fixture {
    async fn new() -> Self {
        Self::new_as("owner").await
    }
    async fn new_as(actor: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("business.sqlite");
        let database = Database::connect(&path).await.unwrap();
        sqlx::raw_sql(SEED).execute(database.pool()).await.unwrap();
        let mut config = BridgeConfig::new(&path, actor);
        config.port = 0;
        config.data_root = Some(directory.path().join("mobile"));
        let handle = start_bridge(config).await.unwrap();
        Self {
            directory,
            database,
            handle,
        }
    }
    async fn request(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (u16, Value) {
        let body = if method == "GET" || method == "DELETE" {
            String::new()
        } else {
            body.to_string()
        };
        let auth = token.map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
        self.raw(&format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len())).await
    }
    async fn raw(&self, request: &str) -> (u16, Value) {
        let stream = TcpStream::connect((
            std::net::Ipv4Addr::LOCALHOST,
            self.handle.local_addr().port(),
        ))
        .await
        .unwrap();
        use tokio_rustls::{
            TlsConnector,
            rustls::{ClientConfig, RootCertStore, crypto::ring},
        };
        let mut roots = RootCertStore::empty();
        roots
            .add(self.handle.certificate_der().to_vec().into())
            .unwrap();
        let client =
            ClientConfig::builder_with_provider(std::sync::Arc::new(ring::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
        let mut stream = TlsConnector::from(std::sync::Arc::new(client))
            .connect("127.0.0.1".try_into().unwrap(), stream)
            .await
            .unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        timeout(Duration::from_secs(10), stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        let response = String::from_utf8(response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(head.contains("Content-Type: application/json"));
        (
            head.split(' ').nth(1).unwrap().parse().unwrap(),
            serde_json::from_str(body).unwrap(),
        )
    }
    async fn pair(&self, id: &str) -> String {
        let pair = self.handle.create_pairing_token().await.unwrap();
        let (status, result) = self
            .request(
                "POST",
                "/v1/pair",
                None,
                json!({"token":pair.token,"device_id":id,"device_name":"Test Android"}),
            )
            .await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["tenant_name"], "Test pharmacy");
        assert_eq!(result["branch_name"], "Main");
        result["device_token"].as_str().unwrap().to_owned()
    }
    async fn stock(&self, token: &str, qty: i64) -> (u16, Value) {
        self.request("POST","/v1/stock/scan",Some(token),json!({"barcode":"001234567890","qty":qty,"batch_no":"B-01","expiry":"2999-12-31","mrp_paise":250,"cost_paise":125})).await
    }
    async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(self.database.pool())
            .await
            .unwrap()
    }
    async fn close(self) {
        self.handle.shutdown().await.unwrap();
        self.database.pool().close().await;
        drop(self.directory);
    }
}

fn assert_error(result: &(u16, Value), status: u16, code: &str) {
    assert_eq!(result.0, status, "{}", result.1);
    assert_eq!(result.1["error"], code);
    assert!(result.1["message"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(result.1.as_object().unwrap().len(), 2);
}

fn page(text: &str) -> Value {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 70)
        .encode(&[255; 12], 2, 2, image::ColorType::Rgb8)
        .unwrap();
    json!({"image_b64":STANDARD.encode(jpeg),"mime":"image/jpeg","ocr_text":text,"blocks":[{"text":"Dolo 650","x":0,"y":0,"w":2,"h":2}]})
}

#[tokio::test]
async fn mobile_migration_keeps_tenant_scope_on_every_row() {
    let directory = tempfile::tempdir().unwrap();
    let database = dzybills_storage::Database::connect(directory.path().join("test.sqlite"))
        .await
        .unwrap();
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        directory.path().join("test.sqlite").display()
    ))
    .await
    .unwrap();
    for table in [
        "mobile_pairing_tokens",
        "mobile_devices",
        "mobile_cart_additions",
        "mobile_bill_uploads",
        "mobile_bill_pages",
        "mobile_bill_draft_lines",
        "mobile_sales",
    ] {
        let columns = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&pool)
            .await
            .unwrap();
        for required in ["tenant_id", "branch_id"] {
            assert!(
                columns
                    .iter()
                    .any(|row| row.get::<String, _>("name") == required),
                "{table} missing {required}"
            );
        }
    }
    pool.close().await;
    drop(database);
}

#[tokio::test]
async fn health_is_public_and_all_operational_routes_require_bearer() {
    let f = Fixture::new().await;
    assert_eq!(
        f.request("GET", "/v1/health", None, Value::Null).await,
        (200, json!({"status":"ok","version":"1"}))
    );
    for (method, path) in [
        ("GET", "/v1/medicines/search?q=dolo"),
        ("POST", "/v1/scan"),
        ("POST", "/v1/sales/scan"),
        ("POST", "/v1/sales/quote"),
        ("POST", "/v1/sales"),
        ("GET", "/v1/customers/search?q=meena"),
        ("POST", "/v1/stock/scan"),
        ("POST", "/v1/bills"),
        ("GET", "/v1/bills/00000000-0000-0000-0000-000000000000"),
        ("GET", "/v1/held-bills"),
        ("POST", "/v1/held-bills"),
        (
            "DELETE",
            "/v1/held-bills/00000000-0000-0000-0000-000000000000",
        ),
    ] {
        assert_error(
            &f.request(method, path, None, json!({})).await,
            401,
            "unauthorized",
        );
        assert_error(
            &f.request(method, path, Some("bad"), json!({})).await,
            401,
            "unauthorized",
        );
    }
    f.close().await;
}

#[tokio::test]
async fn plaintext_cannot_reach_the_health_route() {
    let f = Fixture::new().await;
    let mut stream =
        TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, f.handle.local_addr().port()))
            .await
            .unwrap();
    stream
        .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut response = [0; 256];
    let result = timeout(Duration::from_secs(6), stream.read(&mut response))
        .await
        .unwrap();
    assert!(!response.starts_with(b"HTTP/"));
    assert!(result.is_err() || result.unwrap() == 0 || response[0] == 21);
}

#[tokio::test]
async fn pairing_is_single_use_hashed_at_rest_and_qr_is_android_compatible() {
    let f = Fixture::new().await;
    let pairing = f.handle.create_pairing_token().await.unwrap();
    assert!(pairing.qr_payload("http://192.168.1.5:7345").is_err());
    let qr = pairing.qr_payload("https://192.168.1.5:7345").unwrap();
    assert!(qr.starts_with("dzybills://pair?v=2&url=https%3A%2F%2F192.168.1.5%3A7345&token="));
    assert_eq!(qr.rsplit_once('.').unwrap().1.len(), 43);
    assert!(
        pairing
            .qr_payload("https://user:secret@192.168.1.5:7345")
            .is_err()
    );
    assert!(
        pairing
            .qr_payload("https://192.168.1.5:7345/extra")
            .is_err()
    );
    assert!(!format!("{pairing:?}").contains(&pairing.token));
    let payload =
        json!({"token":pairing.token,"device_id":"android-1","device_name":"Counter phone"});
    let (status, result) = f.request("POST", "/v1/pair", None, payload.clone()).await;
    assert_eq!(status, 200);
    let token = result["device_token"].as_str().unwrap();
    assert!(token.len() >= 43);
    assert!(result["expires_at"].is_string());
    assert_error(
        &f.request("POST", "/v1/pair", None, payload).await,
        401,
        "unauthorized",
    );
    let saved: String = sqlx::query_scalar("SELECT token_hash FROM mobile_devices")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_ne!(saved, token);
    let saved: String = sqlx::query_scalar("SELECT token_hash FROM mobile_pairing_tokens")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_ne!(saved, pairing.token);
    let devices = f.handle.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "Counter phone");
    assert_eq!(devices[0].terminal_id, "terminal");
    assert!(devices[0].last_seen_at.is_some());
    f.close().await;
}

#[tokio::test]
async fn expired_pairing_token_is_rejected_without_device_creation() {
    let f = Fixture::new().await;
    let pair = f.handle.create_pairing_token().await.unwrap();
    sqlx::query("UPDATE mobile_pairing_tokens SET created_at = 1, expires_at = 2")
        .execute(f.database.pool())
        .await
        .unwrap();
    assert_error(
        &f.request(
            "POST",
            "/v1/pair",
            None,
            json!({"token":pair.token,"device_id":"phone","device_name":"Phone"}),
        )
        .await,
        401,
        "unauthorized",
    );
    assert_eq!(f.count("mobile_devices").await, 0);
    f.close().await;
}

#[tokio::test]
async fn simultaneous_pairing_allows_only_one_device() {
    let f = Fixture::new().await;
    let pair = f.handle.create_pairing_token().await.unwrap();
    let a = f.request(
        "POST",
        "/v1/pair",
        None,
        json!({"token":pair.token,"device_id":"one","device_name":"One"}),
    );
    let b = f.request(
        "POST",
        "/v1/pair",
        None,
        json!({"token":pair.token,"device_id":"two","device_name":"Two"}),
    );
    let (a, b) = tokio::join!(a, b);
    let mut statuses = [a.0, b.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 401]);
    assert_eq!(f.count("mobile_devices").await, 1);
    f.close().await;
}

#[tokio::test]
async fn revoked_and_expired_device_credentials_are_rejected() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    assert!(f.handle.revoke_device("phone").await.unwrap());
    assert!(!f.handle.revoke_device("phone").await.unwrap());
    assert_error(
        &f.request(
            "GET",
            "/v1/medicines/search?q=dolo",
            Some(&token),
            Value::Null,
        )
        .await,
        401,
        "unauthorized",
    );
    assert!(f.handle.devices().await.unwrap()[0].revoked_at.is_some());
    let replacement = f.pair("phone").await;
    assert_ne!(replacement, token);
    assert_error(
        &f.request(
            "GET",
            "/v1/medicines/search?q=dolo",
            Some(&token),
            Value::Null,
        )
        .await,
        401,
        "unauthorized",
    );
    sqlx::query("UPDATE mobile_devices SET created_at = 1, expires_at = 2")
        .execute(f.database.pool())
        .await
        .unwrap();
    assert_error(
        &f.request(
            "GET",
            "/v1/medicines/search?q=dolo",
            Some(&replacement),
            Value::Null,
        )
        .await,
        401,
        "unauthorized",
    );
    f.close().await;
}

#[tokio::test]
async fn device_tenant_branch_and_terminal_mismatches_are_rejected() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    sqlx::raw_sql("INSERT INTO tenants VALUES('other-tenant','Other','Owner',0,0); INSERT INTO branches(id,tenant_id,name,code,address,state,invoice_prefix,created_at,updated_at) VALUES('other-branch','other-tenant','Other','OTHER','Chennai','Tamil Nadu','B2',0,0); INSERT INTO terminals VALUES('other-terminal','other-branch','Other','POS2',0,0);").execute(f.database.pool()).await.unwrap();
    for (column, foreign, original) in [
        ("tenant_id", "other-tenant", "tenant"),
        ("branch_id", "other-branch", "branch"),
        ("terminal_id", "other-terminal", "terminal"),
    ] {
        sqlx::query(&format!("UPDATE mobile_devices SET {column} = ?"))
            .bind(foreign)
            .execute(f.database.pool())
            .await
            .unwrap();
        assert_error(&f.stock(&token, 2).await, 401, "unauthorized");
        sqlx::query(&format!("UPDATE mobile_devices SET {column} = ?"))
            .bind(original)
            .execute(f.database.pool())
            .await
            .unwrap();
    }
    assert_eq!(f.count("batches").await, 0);
    f.close().await;
}

#[tokio::test]
async fn desktop_branch_switch_disables_old_bridge_and_preserves_scope() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    sqlx::raw_sql("INSERT INTO branches(id,tenant_id,name,code,address,state,invoice_prefix,created_at,updated_at) VALUES('other-branch','tenant','Other','OTHER','Chennai','Tamil Nadu','B2',0,0); INSERT INTO terminals VALUES('other-terminal','other-branch','Other','POS2',0,0); UPDATE app_settings SET value = 'other-branch' WHERE setting_key = 'active_branch';").execute(f.database.pool()).await.unwrap();
    assert_eq!(f.handle.scope().branch_id, "branch");
    assert_error(&f.stock(&token, 2).await, 401, "unauthorized");
    assert_eq!(f.count("batches").await, 0);
    f.close().await;
}

#[tokio::test]
async fn actor_deactivation_and_role_changes_cannot_be_bypassed_by_device_token() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    sqlx::query("UPDATE users SET is_active = 0 WHERE id = 'owner'")
        .execute(f.database.pool())
        .await
        .unwrap();
    assert_error(&f.stock(&token, 1).await, 401, "unauthorized");
    sqlx::raw_sql(
        "UPDATE users SET is_active = 1; UPDATE user_roles SET role_id = 'auditor-role';",
    )
    .execute(f.database.pool())
    .await
    .unwrap();
    assert_error(
        &f.request(
            "GET",
            "/v1/medicines/search?q=dolo",
            Some(&token),
            Value::Null,
        )
        .await,
        401,
        "unauthorized",
    );
    sqlx::query("UPDATE user_roles SET role_id = 'pharmacist-role'")
        .execute(f.database.pool())
        .await
        .unwrap();
    assert_error(
        &f.request(
            "POST",
            "/v1/bills",
            Some(&token),
            json!({"pages":[page("")]}),
        )
        .await,
        401,
        "unauthorized",
    );
    assert_eq!(f.stock(&token, 1).await.0, 200);
    f.close().await;
}

#[tokio::test]
async fn search_uses_catalogue_composition_and_caps_results_with_literal_wildcards() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let (status, result) = f
        .request(
            "GET",
            "/v1/medicines/search?q=Paracetamol%20%28650mg%29",
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(result[0]["name"], "Dolo 650");
    assert_eq!(result[0]["mrp_paise"], 2500);
    assert_eq!(result[0]["pack"], "10 tablets");
    for i in 0..30 {
        sqlx::query("INSERT INTO medicine_catalog(name,normalized_name,mrp_paise,manufacturer,pack,composition,catalog_version) VALUES(?,?,100,'Test','1 tablet','Test',1)").bind(format!("Dolo variant {i}")).bind(format!("dolo variant {i}")).execute(f.database.pool()).await.unwrap();
    }
    assert_eq!(
        f.request(
            "GET",
            "/v1/medicines/search?q=dolo",
            Some(&token),
            Value::Null
        )
        .await
        .1
        .as_array()
        .unwrap()
        .len(),
        25
    );
    assert_eq!(
        f.request(
            "GET",
            "/v1/medicines/search?q=%25_",
            Some(&token),
            Value::Null
        )
        .await
        .1,
        json!([])
    );
    assert_error(
        &f.request(
            "GET",
            "/v1/medicines/search?q=%ZZ",
            Some(&token),
            Value::Null,
        )
        .await,
        400,
        "bad_request",
    );
    f.close().await;
}

#[tokio::test]
async fn scan_reports_found_unknown_and_missing_batch_truthfully() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let lookup = json!({"barcode":"001234567890","mode":"sale"});
    let found = f
        .request("POST", "/v1/scan", Some(&token), lookup.clone())
        .await;
    assert_eq!(found.0, 200);
    assert_eq!(found.1["found"], true);
    assert_eq!(found.1["medicine"]["id"], "medicine");
    assert_eq!(found.1["needs_batch"], true);
    assert_eq!(f.stock(&token, 10).await.0, 200);
    assert_eq!(
        f.request("POST", "/v1/scan", Some(&token), lookup).await.1["needs_batch"],
        false
    );
    assert_eq!(
        f.request(
            "POST",
            "/v1/scan",
            Some(&token),
            json!({"barcode":"009999999999","mode":"sale"})
        )
        .await,
        (200, json!({"found":false,"needs_batch":false}))
    );
    assert_error(
        &f.request(
            "POST",
            "/v1/scan",
            Some(&token),
            json!({"barcode":"001234567890","mode":"other"}),
        )
        .await,
        422,
        "validation_error",
    );
    f.close().await;
}

#[tokio::test]
async fn unknown_barcode_can_be_registered_then_found_and_batch_scan_lists_candidates() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    sqlx::query("INSERT INTO medicines(id,tenant_id,branch_id,name,generic_name,manufacturer,dosage_form,schedule,hsn_code,gst_rate,units_per_strip,strips_per_box,reorder_level_units,created_at,updated_at) VALUES('medicine2','tenant','branch','Ibuprofen 200','Ibuprofen','Acme','Tablet','general','3004',12,10,1,10,0,0)")
        .execute(f.database.pool())
        .await
        .unwrap();

    // Unknown before registration.
    let before = f
        .request(
            "POST",
            "/v1/scan",
            Some(&token),
            json!({"barcode":"009999999999","mode":"sale"}),
        )
        .await;
    assert_eq!(before.1["found"], false);

    // Branch search finds the branch master, not catalogue rows.
    let found = f
        .request(
            "GET",
            "/v1/medicines/branch-search?q=Dolo",
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(found.0, 200, "{}", found.1);
    assert_eq!(found.1.as_array().unwrap().len(), 1);
    assert_eq!(found.1[0]["id"], "medicine");

    // Register, then the scan resolves; repeat is idempotent.
    let registered = f
        .request(
            "POST",
            "/v1/barcodes/register",
            Some(&token),
            json!({"barcode":"009999999999","medicine_id":"medicine"}),
        )
        .await;
    assert_eq!(registered.0, 200, "{}", registered.1);
    assert_eq!(registered.1["already_registered"], false);
    assert_eq!(registered.1["medicine_name"], "Dolo 650");
    let again = f
        .request(
            "POST",
            "/v1/barcodes/register",
            Some(&token),
            json!({"barcode":"009999999999","medicine_id":"medicine"}),
        )
        .await;
    assert_eq!(again.1["already_registered"], true);
    let after = f
        .request(
            "POST",
            "/v1/scan",
            Some(&token),
            json!({"barcode":"009999999999","mode":"sale"}),
        )
        .await;
    assert_eq!(after.1["found"], true);
    assert_eq!(after.1["medicine"]["id"], "medicine");

    // Barcode owned by another medicine conflicts; malformed is 422.
    assert_error(
        &f.request(
            "POST",
            "/v1/barcodes/register",
            Some(&token),
            json!({"barcode":"001234567890","medicine_id":"medicine2"}),
        )
        .await,
        409,
        "conflict",
    );
    assert_error(
        &f.request(
            "POST",
            "/v1/barcodes/register",
            Some(&token),
            json!({"barcode":"123","medicine_id":"medicine"}),
        )
        .await,
        422,
        "validation_error",
    );
    assert_error(
        &f.request(
            "POST",
            "/v1/barcodes/register",
            None,
            json!({"barcode":"009999999998","medicine_id":"medicine"}),
        )
        .await,
        401,
        "unauthorized",
    );

    f.close().await;
}

#[tokio::test]
async fn batch_scan_lists_stocked_candidates_and_empty_for_unknown() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    assert_eq!(f.stock(&token, 10).await.0, 200);
    let by_batch = f
        .request(
            "POST",
            "/v1/scan/batch",
            Some(&token),
            json!({"batch_number":"B-01"}),
        )
        .await;
    assert_eq!(by_batch.0, 200, "{}", by_batch.1);
    assert_eq!(by_batch.1["found"], true);
    assert_eq!(by_batch.1["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(by_batch.1["candidates"][0]["medicine"]["id"], "medicine");
    assert_eq!(by_batch.1["candidates"][0]["batch_number"], "B-01");
    assert_eq!(by_batch.1["candidates"][0]["units_on_hand"], 10);
    assert_eq!(by_batch.1["candidates"][0]["barcodes"][0], "001234567890");
    let unknown_batch = f
        .request(
            "POST",
            "/v1/scan/batch",
            Some(&token),
            json!({"batch_number":"NOPE99"}),
        )
        .await;
    assert_eq!(unknown_batch.1["found"], false);
    assert_eq!(unknown_batch.1["candidates"].as_array().unwrap().len(), 0);
    f.close().await;
}

#[tokio::test]
async fn sale_scan_enqueues_a_cart_item_without_posting_and_desktop_consumes_once() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    assert_eq!(f.stock(&token, 10).await.0, 200);
    let sale = f
        .request(
            "POST",
            "/v1/sales/scan",
            Some(&token),
            json!({"barcode":"001234567890","qty":3}),
        )
        .await;
    assert_eq!(sale.0, 200);
    assert_eq!(sale.1["ok"], true);
    assert_eq!(sale.1["line_name"], "Dolo 650");
    assert_eq!(sale.1["qty"], 3);
    let cart = f
        .database
        .pending_mobile_cart_additions(10, "owner")
        .await
        .unwrap();
    assert_eq!(cart.len(), 1);
    assert_eq!(cart[0].qty, 3);
    assert_eq!(cart[0].barcode, "001234567890");
    assert_eq!(f.count("invoices").await, 0);
    assert_eq!(f.count("stock_movements").await, 1);
    assert!(
        f.database
            .consume_mobile_cart_addition(&cart[0].id, "owner")
            .await
            .unwrap()
    );
    assert!(
        !f.database
            .consume_mobile_cart_addition(&cart[0].id, "owner")
            .await
            .unwrap()
    );
    assert!(
        f.database
            .pending_mobile_cart_additions(10, "owner")
            .await
            .unwrap()
            .is_empty()
    );
    f.close().await;
}

#[tokio::test]
async fn sale_rejects_unknown_zero_quantity_and_unavailable_stock() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    for body in [
        json!({"barcode":"001234567890","qty":0}),
        json!({"barcode":"009999999999","qty":1}),
    ] {
        assert_error(
            &f.request("POST", "/v1/sales/scan", Some(&token), body)
                .await,
            422,
            "validation_error",
        );
    }
    assert_error(
        &f.request(
            "POST",
            "/v1/sales/scan",
            Some(&token),
            json!({"barcode":"001234567890","qty":1}),
        )
        .await,
        409,
        "conflict",
    );
    assert_eq!(f.count("mobile_cart_additions").await, 0);
    f.close().await;
}

#[tokio::test]
async fn held_bills_save_list_and_delete_with_bill_permission() {
    let f = Fixture::new().await;
    let token = f.pair("held-phone").await;
    let draft = json!({
        "customer_id": null,
        "customer_name": "Meena",
        "customer_phone": "9876543210",
        "patient_address": null,
        "doctor_id": null,
        "doctor_name": null,
        "prescriber_registration_number": null,
        "prescription_number": null,
        "place_of_supply_state": null,
        "payment_mode_code": "cash",
        "loyalty_points": 0,
        "tenders": [{"mode_code": "cash", "amount_paise": 250}],
        "lines": [{"medicine_id": "medicine", "units": 2, "discount_bp": 0}]
    });
    let (status, saved) = f
        .request(
            "POST",
            "/v1/held-bills",
            Some(&token),
            json!({"label": "  Meena · morning  ", "draft": draft}),
        )
        .await;
    assert_eq!(status, 200, "{saved}");
    let id = saved["id"].as_str().unwrap().to_owned();

    let (status, list) = f
        .request("GET", "/v1/held-bills", Some(&token), Value::Null)
        .await;
    assert_eq!(status, 200, "{list}");
    let bills = list.as_array().unwrap();
    assert_eq!(bills.len(), 1);
    assert_eq!(bills[0]["id"], id.as_str());
    assert_eq!(bills[0]["label"], "Meena · morning");
    assert_eq!(bills[0]["draft"]["customer_name"], "Meena");
    assert_eq!(bills[0]["draft"]["lines"][0]["medicine_id"], "medicine");
    assert_eq!(bills[0]["draft"]["lines"][0]["units"], 2);
    assert_eq!(bills[0]["draft"]["tenders"][0]["amount_paise"], 250);

    let (status, deleted) = f
        .request(
            "DELETE",
            &format!("/v1/held-bills/{id}"),
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, 200, "{deleted}");
    assert_eq!(deleted["deleted"], true);
    let (status, again) = f
        .request(
            "DELETE",
            &format!("/v1/held-bills/{id}"),
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["deleted"], false);
    assert_eq!(f.count("held_bills").await, 0);

    let empty_lines =
        json!({"payment_mode_code":"cash","loyalty_points":0,"tenders":[],"lines":[]});
    assert_error(
        &f.request(
            "POST",
            "/v1/held-bills",
            Some(&token),
            json!({"label": "Draft", "draft": empty_lines}),
        )
        .await,
        422,
        "validation_error",
    );

    sqlx::query("UPDATE user_roles SET role_id = 'auditor-role'")
        .execute(f.database.pool())
        .await
        .unwrap();
    assert_error(
        &f.request("GET", "/v1/held-bills", Some(&token), Value::Null)
            .await,
        401,
        "unauthorized",
    );
    f.close().await;
}

#[tokio::test]
async fn stock_scan_receives_real_batches_movements_and_topups() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let first = f.stock(&token, 7).await;
    assert_eq!(first.0, 200);
    assert_eq!(first.1["units_received"], 7);
    assert_eq!(first.1["units_on_hand"], 7);
    let second = f.stock(&token, 2).await;
    assert_eq!(second.0, 200);
    assert_eq!(second.1["batch_id"], first.1["batch_id"]);
    assert_eq!(second.1["units_on_hand"], 9);
    assert_eq!(f.count("batches").await, 1);
    let movements = f.database.stock_movements("medicine").await.unwrap();
    assert_eq!(movements.len(), 2);
    assert!(movements.iter().all(|m| m.kind_code == "purchase"));
    assert_eq!(movements.iter().map(|m| m.units_delta).sum::<i64>(), 9);
    f.close().await;
}

#[tokio::test]
async fn phone_batches_and_stock_audit_post_variance() {
    let f = Fixture::new().await;
    let token = f.pair("phone-audit").await;
    assert_eq!(f.stock(&token, 10).await.0, 200);

    let batches = f
        .request(
            "GET",
            "/v1/medicines/medicine/batches",
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(batches.0, 200, "{}", batches.1);
    assert_eq!(batches.1.as_array().unwrap().len(), 1);
    assert_eq!(batches.1[0]["batch_number"], "B-01");
    assert_eq!(batches.1[0]["expiry"], "2999-12-31");
    assert_eq!(batches.1[0]["units_on_hand"], 10);

    let unknown_medicine = f
        .request(
            "GET",
            "/v1/medicines/no-such-med/batches",
            Some(&token),
            Value::Null,
        )
        .await;
    assert_error(&unknown_medicine, 422, "validation_error");

    let audit = f
        .request(
            "POST",
            "/v1/stock/audit",
            Some(&token),
            json!({"lines": [{"medicine_id": "medicine", "batch_number": "B-01", "counted_units": 7}]}),
        )
        .await;
    assert_eq!(audit.0, 200, "{}", audit.1);
    assert_eq!(audit.1["line_count"], 1);
    assert_eq!(audit.1["total_variance"], -3);
    let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_eq!(on_hand, 7);

    assert_error(
        &f.request(
            "POST",
            "/v1/stock/audit",
            Some(&token),
            json!({"lines": [{"medicine_id": "medicine", "batch_number": "NOPE", "counted_units": 1}]}),
        )
        .await,
        422,
        "validation_error",
    );
    assert_error(
        &f.request(
            "POST",
            "/v1/stock/audit",
            Some(&token),
            json!({"lines": []}),
        )
        .await,
        422,
        "validation_error",
    );
    f.close().await;
}

#[tokio::test]
async fn invalid_stock_fields_return_422_and_quantity_overflow_returns_409() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let valid = json!({"barcode":"001234567890","qty":2,"batch_no":"B-01","expiry":"2999-12-31","mrp_paise":250,"cost_paise":125});
    for (field, value) in [
        ("qty", json!(-1)),
        ("cost_paise", json!(-1)),
        ("mrp_paise", json!(0)),
        ("batch_no", json!("bad batch")),
        ("expiry", json!("2000-01-01")),
        ("expiry", json!("2030-2-1")),
        ("barcode", json!("000000000000")),
    ] {
        let mut body = valid.clone();
        body[field] = value;
        assert_error(
            &f.request("POST", "/v1/stock/scan", Some(&token), body)
                .await,
            422,
            "validation_error",
        );
    }
    assert_eq!(f.count("batches").await, 0);
    assert_eq!(f.stock(&token, 1).await.0, 200);
    sqlx::query("UPDATE batches SET units_received = ?,units_on_hand = ?")
        .bind(i64::MAX)
        .bind(i64::MAX)
        .execute(f.database.pool())
        .await
        .unwrap();
    assert_error(&f.stock(&token, 1).await, 409, "conflict");
    assert_eq!(f.count("stock_movements").await, 1);
    f.close().await;
}

#[tokio::test]
async fn bill_upload_persists_images_ocr_drafts_and_review_status_without_posting() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let fixture = include_str!("fixtures/purchase_ocr.txt");
    let (status,result)=f.request("POST","/v1/bills",Some(&token),json!({"supplier_hint":"../not-a-path","invoice_no_hint":"INV-42","pages":[page(fixture)]})).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["status"], "needs_review");
    let id = result["upload_id"].as_str().unwrap();
    let detail = f
        .database
        .mobile_bill_upload(id, "owner")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.invoice_hint.as_deref(), Some("INV-42"));
    assert_eq!(detail.pages[0].ocr_text, fixture);
    assert_eq!(detail.draft_lines.len(), 3);
    let first = &detail.draft_lines[0];
    assert_eq!(first.medicine_id.as_deref(), Some("medicine"));
    assert_eq!(first.qty, Some(10));
    assert_eq!(first.unit_cost_paise, Some(125));
    assert_eq!(first.mrp_paise, Some(250));
    assert_eq!(first.expiry_date.as_deref(), Some("2999-12-31"));
    assert!(!first.needs_review);
    assert!(detail.draft_lines[1].needs_review);
    assert!(detail.draft_lines[1].medicine_id.is_none());
    assert!(detail.draft_lines[1].qty.is_none());
    assert_eq!(detail.draft_lines[2].name, "Dolo 650");
    assert!(detail.draft_lines[2].needs_review);
    assert!(detail.draft_lines[2].medicine_id.is_none());
    let path = std::path::Path::new(&detail.pages[0].image_path);
    assert!(
        path.starts_with(
            tokio::fs::canonicalize(f.directory.path().join("mobile/bills"))
                .await
                .unwrap()
        )
    );
    assert_eq!(path.file_name().unwrap(), "page-1.jpg");
    assert!(
        tokio::fs::read(path)
            .await
            .unwrap()
            .starts_with(&[255, 216, 255])
    );
    let response = f
        .request("GET", &format!("/v1/bills/{id}"), Some(&token), Value::Null)
        .await;
    assert_eq!(response.0, 200);
    assert_eq!(response.1["draft_lines"].as_array().unwrap().len(), 3);
    assert_eq!(
        f.database
            .pending_mobile_bill_uploads(20, "owner")
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        f.database
            .set_mobile_bill_status(id, "failed", "Operator must recapture", "owner")
            .await
            .unwrap()
    );
    assert_eq!(
        f.request("GET", &format!("/v1/bills/{id}"), Some(&token), Value::Null)
            .await
            .1["status"],
        "failed"
    );
    assert_eq!(f.count("batches").await, 0);
    assert_eq!(f.count("purchase_bills").await, 0);
    f.close().await;
}

#[tokio::test]
async fn bill_table_evidence_persists_free_discount_gst_and_pack_without_posting() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let table = "Product Pack Qty Free Rate Disc GST Amount MRP Batch Exp\n\
                 Dolo 650 10x10 2 1 100.00 10 12 190.00 250.00 B-99 02/27";
    let (status, result) = f
        .request(
            "POST",
            "/v1/bills",
            Some(&token),
            json!({"pages": [page(table)]}),
        )
        .await;
    assert_eq!(status, 200, "{result}");
    let id = result["upload_id"].as_str().unwrap();
    let detail = f
        .database
        .mobile_bill_upload(id, "owner")
        .await
        .unwrap()
        .unwrap();
    let line = detail
        .draft_lines
        .iter()
        .find(|line| line.name.starts_with("Dolo"))
        .expect("table row parsed");
    assert_eq!(line.qty, Some(2));
    assert_eq!(line.free_units, Some(1));
    assert_eq!(line.discount_bp, Some(1_000));
    assert_eq!(line.gst_rate_percent, Some(12));
    assert_eq!(line.pack_units, Some(100));
    assert_eq!(line.qty_basis.as_deref(), Some("box"));
    // Printed taxable rate less the 10% supplier discount.
    assert_eq!(line.unit_cost_paise, Some(9_000));
    assert_eq!(line.mrp_paise, Some(25_000));
    assert_eq!(line.batch_number.as_deref(), Some("B-99"));
    assert_eq!(line.expiry_date.as_deref(), Some("2027-02-28"));
    // Suggestions only: no batch or purchase is posted by upload.
    assert_eq!(f.count("batches").await, 0);
    assert_eq!(f.count("purchase_bills").await, 0);
    f.close().await;
}

#[tokio::test]
async fn bill_upload_is_idempotent_for_a_stable_client_identity() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let fixture = include_str!("fixtures/purchase_ocr.txt");
    let body = json!({
        "client_upload_id": "9f6c2be0-a1e2-4b6e-9b74-2afe0b0f6a11",
        "invoice_no_hint": "INV-77",
        "pages": [page(fixture)]
    });
    let first = f
        .request("POST", "/v1/bills", Some(&token), body.clone())
        .await;
    assert_eq!(first.0, 200, "{}", first.1);
    let id = first.1["upload_id"].as_str().unwrap().to_owned();
    // A retried upload with the same identity returns the original evidence.
    let second = f.request("POST", "/v1/bills", Some(&token), body).await;
    assert_eq!(second.0, 200, "{}", second.1);
    assert_eq!(second.1["upload_id"].as_str(), Some(id.as_str()));
    assert_eq!(f.count("mobile_bill_uploads").await, 1);
    assert_eq!(f.count("mobile_bill_draft_lines").await, 3);
    assert_eq!(f.count("batches").await, 0);
    f.close().await;
}

#[tokio::test]
async fn bill_upload_rejects_a_malformed_client_identity() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    for bad in ["../escape", "a b", "", &"x".repeat(129)] {
        let (status, body) = f
            .request(
                "POST",
                "/v1/bills",
                Some(&token),
                json!({"client_upload_id": bad, "pages": [page("Dolo Qty:1 Rate:1 MRP:2 Batch:B Exp:2999-12-31")]}),
            )
            .await;
        assert_eq!(status, 422, "{bad:?}: {body}");
    }
    assert_eq!(f.count("mobile_bill_uploads").await, 0);
    f.close().await;
}

#[tokio::test]
async fn bill_rejects_page_count_size_base64_mime_and_corrupt_jpeg() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    assert_error(
        &f.request("POST", "/v1/bills", Some(&token), json!({"pages":[]}))
            .await,
        422,
        "validation_error",
    );
    assert_error(
        &f.request(
            "POST",
            "/v1/bills",
            Some(&token),
            json!({"pages":vec![page("");6]}),
        )
        .await,
        413,
        "payload_too_large",
    );
    for (field, value) in [
        ("mime", json!("image/png")),
        ("image_b64", json!("!!!!")),
        ("image_b64", json!(STANDARD.encode(b"not jpeg"))),
        ("image_b64", json!(STANDARD.encode([255, 216, 255, 217]))),
    ] {
        let mut p = page("");
        p[field] = value;
        assert_error(
            &f.request("POST", "/v1/bills", Some(&token), json!({"pages":[p]}))
                .await,
            422,
            "validation_error",
        );
    }
    let mut p = page("");
    p["image_b64"] = json!(STANDARD.encode(vec![0; MAX_PAGE_BYTES + 1]));
    assert_error(
        &f.request("POST", "/v1/bills", Some(&token), json!({"pages":[p]}))
            .await,
        413,
        "payload_too_large",
    );
    let mut p = page("");
    p["blocks"][0]["w"] = json!(i64::MAX);
    assert_error(
        &f.request("POST", "/v1/bills", Some(&token), json!({"pages":[p]}))
            .await,
        422,
        "validation_error",
    );
    assert_eq!(f.count("mobile_bill_uploads").await, 0);
    assert!(
        std::fs::read_dir(f.directory.path().join("mobile/bills"))
            .unwrap()
            .next()
            .is_none()
    );
    f.close().await;
}

#[tokio::test]
async fn five_jpeg_pages_with_empty_ocr_are_accepted_for_manual_review() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    let result = f
        .request(
            "POST",
            "/v1/bills",
            Some(&token),
            json!({"pages":vec![page("");5]}),
        )
        .await;
    assert_eq!(result.0, 200);
    assert_eq!(f.count("mobile_bill_pages").await, 5);
    assert_eq!(f.count("mobile_bill_draft_lines").await, 0);
    f.close().await;
}

#[tokio::test]
async fn bill_status_is_device_scoped_and_paths_cannot_traverse() {
    let f = Fixture::new().await;
    let one = f.pair("one").await;
    let two = f.pair("two").await;
    let created = f
        .request("POST", "/v1/bills", Some(&one), json!({"pages":[page("")]}))
        .await;
    let id = created.1["upload_id"].as_str().unwrap();
    assert_error(
        &f.request("GET", &format!("/v1/bills/{id}"), Some(&two), Value::Null)
            .await,
        422,
        "validation_error",
    );
    for path in [
        "/v1/bills/../outside",
        "/v1/bills/%2e%2e%2foutside",
        "/v1/bills/C:\\outside",
    ] {
        assert_error(
            &f.request("GET", path, Some(&one), Value::Null).await,
            422,
            "validation_error",
        );
    }
    f.close().await;
}

#[tokio::test]
async fn request_limits_and_ambiguous_framing_return_json_errors() {
    let f = Fixture::new().await;
    assert_error(&f.raw(&format!("POST /v1/bills HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",MAX_BODY_BYTES+1)).await,413,"payload_too_large");
    for head in [
        "Content-Length: 0\r\nContent-Length: 0",
        "Content-Length: 0\r\nTransfer-Encoding: chunked",
        "Content-Length: -1",
        "Content-Length: 0\r\nAuthorization: Bearer a\r\nAuthorization: Bearer b",
    ] {
        assert_error(&f.raw(&format!("POST /v1/pair HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n{head}\r\n\r\n")).await,400,"bad_request");
    }
    assert_error(&f.raw("POST /v1/pair HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 1\r\n\r\n{").await,400,"bad_request");
    f.close().await;
}

#[tokio::test]
async fn pairing_attempts_are_rate_limited_without_consuming_valid_token() {
    let f = Fixture::new().await;
    for _ in 0..10 {
        assert_error(
            &f.request(
                "POST",
                "/v1/pair",
                None,
                json!({"token":"wrong","device_id":"phone","device_name":"Phone"}),
            )
            .await,
            401,
            "unauthorized",
        );
    }
    let token = f.handle.create_pairing_token().await.unwrap();
    assert_error(
        &f.request(
            "POST",
            "/v1/pair",
            None,
            json!({"token":token.token,"device_id":"phone","device_name":"Phone"}),
        )
        .await,
        401,
        "pairing_rate_limited",
    );
    assert_eq!(f.count("mobile_devices").await, 0);
    let unused: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mobile_pairing_tokens WHERE used_at IS NULL")
            .fetch_one(f.database.pool())
            .await
            .unwrap();
    assert_eq!(unused, 1);
    f.close().await;
}

#[tokio::test]
async fn missing_database_path_never_creates_a_business_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("missing.sqlite");
    let mut config = BridgeConfig::new(&path, "owner");
    config.port = 0;
    config.data_root = Some(directory.path().join("mobile"));
    assert!(start_bridge(config).await.is_err());
    assert!(!path.exists());
}

#[tokio::test]
async fn storage_queues_require_actor_permission_and_terminal_scope() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    assert_eq!(f.stock(&token, 3).await.0, 200);
    assert_eq!(
        f.request(
            "POST",
            "/v1/sales/scan",
            Some(&token),
            json!({"barcode":"001234567890","qty":1})
        )
        .await
        .0,
        200
    );
    assert!(
        f.database
            .pending_mobile_cart_additions(10, "missing")
            .await
            .is_err()
    );
    sqlx::query("INSERT INTO terminals VALUES('second-terminal','branch','Second','POS2',1,1)")
        .execute(f.database.pool())
        .await
        .unwrap();
    let other = f
        .database
        .scoped_to_branch("branch", "second-terminal")
        .await
        .unwrap();
    assert!(
        other
            .pending_mobile_cart_additions(10, "owner")
            .await
            .unwrap()
            .is_empty()
    );
    let first = f
        .database
        .pending_mobile_cart_additions(10, "owner")
        .await
        .unwrap();
    assert!(
        !other
            .consume_mobile_cart_addition(&first[0].id, "owner")
            .await
            .unwrap()
    );
    f.close().await;
}

#[tokio::test]
async fn bill_database_failure_rolls_back_rows_and_removes_new_images() {
    let f = Fixture::new().await;
    let token = f.pair("phone").await;
    sqlx::raw_sql("CREATE TRIGGER reject_mobile_draft BEFORE INSERT ON mobile_bill_draft_lines BEGIN SELECT RAISE(ABORT,'private-internal-detail'); END;").execute(f.database.pool()).await.unwrap();
    let result = f
        .request(
            "POST",
            "/v1/bills",
            Some(&token),
            json!({"pages":[page("Dolo 650 Qty:2")]}),
        )
        .await;
    assert_error(&result, 500, "internal_error");
    assert!(!result.1.to_string().contains("private-internal-detail"));
    assert_eq!(f.count("mobile_bill_uploads").await, 0);
    assert_eq!(f.count("mobile_bill_pages").await, 0);
    assert_eq!(f.count("mobile_bill_draft_lines").await, 0);
    assert!(
        std::fs::read_dir(f.directory.path().join("mobile/bills"))
            .unwrap()
            .next()
            .is_none()
    );
    f.close().await;
}

#[tokio::test]
async fn wrong_terminal_pairing_token_remains_unused_and_cannot_pair() {
    let f = Fixture::new().await;
    let pairing = f.handle.create_pairing_token().await.unwrap();
    sqlx::raw_sql("INSERT INTO terminals VALUES('other-terminal','branch','Other','POS2',1,1); UPDATE mobile_pairing_tokens SET terminal_id = 'other-terminal';").execute(f.database.pool()).await.unwrap();
    assert_error(
        &f.request(
            "POST",
            "/v1/pair",
            None,
            json!({"token":pairing.token,"device_id":"phone","device_name":"Phone"}),
        )
        .await,
        401,
        "unauthorized",
    );
    assert_eq!(f.count("mobile_devices").await, 0);
    let unused: bool = sqlx::query_scalar("SELECT used_at IS NULL FROM mobile_pairing_tokens")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert!(unused);
    f.close().await;
}

fn sale_payload(client_sale_id: Option<&str>, units: i64) -> Value {
    let mut value = json!({
        "payment_mode": "cash",
        "lines": [{"medicine_id": "medicine", "units": units}]
    });
    if let Some(id) = client_sale_id {
        value["client_sale_id"] = id.into();
    }
    value
}

#[tokio::test]
async fn phone_quote_and_sale_post_once_with_idempotent_retry() {
    let f = Fixture::new().await;
    let token = f.pair("phone-sale").await;
    assert_eq!(f.stock(&token, 10).await.0, 200);

    let quote = f
        .request(
            "POST",
            "/v1/sales/quote",
            Some(&token),
            sale_payload(None, 2),
        )
        .await;
    assert_eq!(quote.0, 200, "{}", quote.1);
    assert_eq!(quote.1["payable_paise"], 500);
    assert_eq!(quote.1["lines"][0]["medicine_name"], "Dolo 650");

    let first = f
        .request(
            "POST",
            "/v1/sales",
            Some(&token),
            sale_payload(Some("phone-sale-0001"), 2),
        )
        .await;
    assert_eq!(first.0, 200, "{}", first.1);
    let number = first.1["invoice_number"].as_str().unwrap().to_owned();
    assert_eq!(first.1["total_paise"], 500);
    assert!(first.1["receipt_text"].as_str().unwrap().contains(&number));
    assert_eq!(f.count("invoices").await, 1);
    assert_eq!(f.count("mobile_sales").await, 1);
    let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_eq!(on_hand, 8);

    let replay = f
        .request(
            "POST",
            "/v1/sales",
            Some(&token),
            sale_payload(Some("phone-sale-0001"), 2),
        )
        .await;
    assert_eq!(replay.0, 200, "{}", replay.1);
    assert_eq!(replay.1["invoice_number"], number);
    assert_eq!(f.count("invoices").await, 1);
    let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_eq!(on_hand, 8);

    let mut changed = sale_payload(Some("phone-sale-0001"), 3);
    changed["payment_mode"] = "upi".into();
    assert_error(
        &f.request("POST", "/v1/sales", Some(&token), changed).await,
        409,
        "conflict",
    );
    f.close().await;
}

#[tokio::test]
async fn phone_sale_accepts_split_tenders_and_rejects_mismatch() {
    let f = Fixture::new().await;
    let token = f.pair("phone-split").await;
    assert_eq!(f.stock(&token, 10).await.0, 200);

    let mut split = sale_payload(Some("phone-split-0001"), 2);
    split["tenders"] = json!([
        {"mode": "cash", "amount_paise": 300},
        {"mode": "upi", "amount_paise": 200},
    ]);
    let created = f.request("POST", "/v1/sales", Some(&token), split).await;
    assert_eq!(created.0, 200, "{}", created.1);
    let recent = f.database.recent_invoices(1).await.unwrap();
    assert_eq!(
        recent[0]
            .tenders
            .iter()
            .map(|tender| (tender.mode_code.as_str(), tender.amount.paise()))
            .collect::<Vec<_>>(),
        [("cash", 300), ("upi", 200)]
    );

    let mut mismatch = sale_payload(Some("phone-split-0002"), 2);
    mismatch["tenders"] = json!([{"mode": "cash", "amount_paise": 499}]);
    assert_error(
        &f.request("POST", "/v1/sales", Some(&token), mismatch).await,
        422,
        "validation_error",
    );
    assert_eq!(f.count("invoices").await, 1);
    f.close().await;
}

#[tokio::test]
async fn phone_lookup_and_return_are_idempotent_and_restore_stock() {
    let f = Fixture::new().await;
    let token = f.pair("phone-return").await;
    assert_eq!(f.stock(&token, 10).await.0, 200);
    let sale = f
        .request(
            "POST",
            "/v1/sales",
            Some(&token),
            sale_payload(Some("return-sale-0001"), 2),
        )
        .await;
    assert_eq!(sale.0, 200, "{}", sale.1);
    let invoice = sale.1["invoice_number"].as_str().unwrap().to_owned();
    let lookup = f
        .request(
            "GET",
            &format!(
                "/v1/sales/lookup?invoice_number={}",
                invoice.replace('/', "%2F")
            ),
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(lookup.0, 200, "{}", lookup.1);
    let line_id = lookup.1["lines"][0]["invoice_line_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let payload = json!({
        "client_return_id": "return-client-0001",
        "invoice_number": invoice,
        "invoice_line_id": line_id,
        "units": 1,
        "reason": "phone test",
    });
    let first = f
        .request("POST", "/v1/returns", Some(&token), payload.clone())
        .await;
    assert_eq!(first.0, 200, "{}", first.1);
    assert_eq!(first.1["units"], 1);
    assert!(
        first.1["credit_note_number"]
            .as_str()
            .unwrap()
            .ends_with("-R01")
    );
    let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_eq!(on_hand, 9);
    let replay = f
        .request("POST", "/v1/returns", Some(&token), payload)
        .await;
    assert_eq!(replay.0, 200, "{}", replay.1);
    assert_eq!(
        replay.1["credit_note_number"],
        first.1["credit_note_number"]
    );
    assert_eq!(f.count("sales_returns").await, 1);
    assert_eq!(f.count("mobile_returns").await, 1);
    let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches")
        .fetch_one(f.database.pool())
        .await
        .unwrap();
    assert_eq!(on_hand, 9);
    f.close().await;
}

#[tokio::test]
async fn billing_only_cashier_can_post_a_phone_sale() {
    let f = Fixture::new_as("cashier").await;
    let token = f.pair("cashier-phone").await;
    sqlx::query(
        "INSERT INTO batches
            (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
             units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise,
             created_at, updated_at)
         VALUES ('batch-1', 'branch', 'medicine', 'B-01', '2999-12-31', '2026-01-01',
                 10, 10, 125, 250, 0, 0)",
    )
    .execute(f.database.pool())
    .await
    .unwrap();
    let sale = f
        .request(
            "POST",
            "/v1/sales",
            Some(&token),
            sale_payload(Some("cashier-sale-01"), 1),
        )
        .await;
    assert_eq!(sale.0, 200, "{}", sale.1);
    assert_eq!(sale.1["total_paise"], 300);
    assert_error(
        &f.request(
            "POST",
            "/v1/stock/scan",
            Some(&token),
            json!({"barcode":"001234567890","qty":1,"batch_no":"B-02",
                   "expiry":"2999-12-31","mrp_paise":250,"cost_paise":125}),
        )
        .await,
        401,
        "unauthorized",
    );
    f.close().await;
}

#[tokio::test]
async fn credit_sale_requires_a_customer_and_customer_search_returns_points() {
    let f = Fixture::new().await;
    let token = f.pair("credit-phone").await;
    let mut credit = sale_payload(Some("credit-sale-001"), 1);
    credit["payment_mode"] = "credit".into();
    assert_error(
        &f.request("POST", "/v1/sales", Some(&token), credit).await,
        422,
        "validation_error",
    );

    sqlx::query(
        "INSERT INTO customers
            (id, tenant_id, branch_id, name, phone, address, gstin, is_active, created_at, updated_at)
         VALUES ('customer-1', 'tenant', 'branch', 'Meena', '9876543210', NULL, NULL, 1, 0, 0)",
    )
    .execute(f.database.pool())
    .await
    .unwrap();
    let found = f
        .request(
            "GET",
            "/v1/customers/search?q=meena",
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(found.0, 200, "{}", found.1);
    assert_eq!(found.1[0]["name"], "Meena");
    assert_eq!(found.1[0]["points"], 0);
    f.close().await;
}
