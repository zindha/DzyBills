mod common;

use dzybills_cloud::{CloudStore, serve};
use dzybills_domain::{DeviceCredentials, PullResponse, PushRequest, PushResponse, TokenResponse};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

struct Server {
    store: CloudStore,
    url: String,
    stop: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), dzybills_cloud::CloudError>>,
}

impl Server {
    async fn start() -> Self {
        let store = CloudStore::in_memory().await.unwrap();
        store.provision_device(&credentials()).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel();
        let service = store.clone();
        let task = tokio::spawn(serve(listener, service, async {
            stopped.await.unwrap();
        }));
        Self {
            store,
            url,
            stop: Some(stop),
            task,
        }
    }

    async fn token(&self) -> String {
        let response = reqwest::Client::new()
            .post(format!("{}/v1/auth/token", self.url))
            .json(&credentials())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        response.json::<TokenResponse>().await.unwrap().access_token
    }

    async fn raw(&self, request: &[u8]) -> String {
        let mut stream = TcpStream::connect(self.url.trim_start_matches("http://"))
            .await
            .unwrap();
        stream.write_all(request).await.unwrap();
        stream.shutdown().await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }

    async fn shutdown(mut self) {
        self.stop.take().unwrap().send(()).unwrap();
        (&mut self.task).await.unwrap().unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn credentials() -> DeviceCredentials {
    DeviceCredentials {
        device_id: "device-a".into(),
        secret: "synthetic-test-secret-32-bytes-long".into(),
        scope: common::scope(),
    }
}

#[tokio::test]
async fn malformed_http_missing_auth_and_bad_json_are_rejected() {
    let server = Server::start().await;
    for request in [
        &b"garbage\r\n\r\n"[..],
        &b"POST /v1/auth/token HTTP/1.1\r\nHost: local\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}"[..],
        &b"POST /v1/auth/token HTTP/1.1\r\nHost: local\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"[..],
        &b"POST /v1/auth/token HTTP/1.1\r\nHost: local\r\nContent-Length: 10\r\n\r\n{}"[..],
        &b"GET /health HTTP/1.1\r\nHost: local\r\nContent-Length: 1048577\r\n\r\n"[..],
    ] {
        let response = server.raw(request).await;
        assert!(response.starts_with("HTTP/1.1 400"), "{response}");
        assert!(response.contains("Connection: close"));
    }
    let client = reqwest::Client::new();
    for route in ["/health", "/v1/sync/push", "/v1/sync/pull?after=0&limit=10"] {
        assert_eq!(
            client
                .get(format!("{}{route}", server.url))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    assert_eq!(
        client
            .post(format!("{}/v1/auth/token", server.url))
            .header("Content-Type", "application/json")
            .body("{")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    server.shutdown().await;
}

#[tokio::test]
async fn http_auth_rejects_bad_credentials_scope_and_expired_sessions() {
    let server = Server::start().await;
    let client = reqwest::Client::new();
    let mut bad = credentials();
    bad.secret = "wrong".into();
    assert_eq!(
        client
            .post(format!("{}/v1/auth/token", server.url))
            .json(&bad)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    bad = credentials();
    bad.scope.terminal_id = "other".into();
    assert_eq!(
        client
            .post(format!("{}/v1/auth/token", server.url))
            .json(&bad)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let token = server.token().await;
    assert_eq!(
        client
            .get(format!("{}/health", server.url))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    sqlx::query("UPDATE cloud_sessions SET expires_at = 0")
        .execute(server.store.pool())
        .await
        .unwrap();
    assert_eq!(
        client
            .get(format!("{}/health", server.url))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    server.shutdown().await;
}

#[tokio::test]
async fn http_push_materializes_idempotently_pulls_and_reports_conflicts() {
    let server = Server::start().await;
    let client = reqwest::Client::new();
    let token = server.token().await;
    let event = common::invoice();
    let push = PushRequest {
        events: vec![event.clone()],
    };
    for _ in 0..2 {
        let response = client
            .post(format!("{}/v1/sync/push", server.url))
            .bearer_auth(&token)
            .json(&push)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<PushResponse>().await.unwrap().outcomes[0].event_id,
            "event-1"
        );
    }
    let page = client
        .get(format!("{}/v1/sync/pull?after=0&limit=1", server.url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json::<PullResponse>()
        .await
        .unwrap();
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].event, event);
    let mut conflict = event.clone();
    conflict.event_id = "conflict".into();
    let mut value: serde_json::Value = serde_json::from_str(&event.payload_json).unwrap();
    value["invoice_number"] = "DIVERGENT".into();
    conflict.payload_json = value.to_string();
    let response = client
        .post(format!("{}/v1/sync/push", server.url))
        .bearer_auth(&token)
        .json(&conflict)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 409);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM cloud_conflicts")
            .fetch_one(server.store.pool())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT total_paise FROM cloud_invoices")
            .fetch_one(server.store.pool())
            .await
            .unwrap(),
        60000
    );
    server.shutdown().await;
}

#[tokio::test]
async fn http_forbids_spoofed_scope_and_tenant_pull_does_not_leak() {
    let server = Server::start().await;
    let client = reqwest::Client::new();
    let token = server.token().await;
    for field in 0..3 {
        let mut event = common::invoice();
        match field {
            0 => event.tenant_id = "foreign".into(),
            1 => event.branch_id = "foreign".into(),
            _ => event.terminal_id = Some("foreign".into()),
        }
        assert_eq!(
            client
                .post(format!("{}/v1/sync/push", server.url))
                .bearer_auth(&token)
                .json(&event)
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
    }
    server
        .store
        .push(&common::scope(), &[common::invoice()], 200)
        .await
        .unwrap();
    let mut foreign = credentials();
    foreign.device_id = "foreign-device".into();
    foreign.scope.tenant_id = "foreign-tenant".into();
    server.store.provision_device(&foreign).await.unwrap();
    let token = client
        .post(format!("{}/v1/auth/token", server.url))
        .json(&foreign)
        .send()
        .await
        .unwrap()
        .json::<TokenResponse>()
        .await
        .unwrap()
        .access_token;
    let page = client
        .get(format!("{}/v1/sync/pull?after=0&limit=100", server.url))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<PullResponse>()
        .await
        .unwrap();
    assert!(page.events.is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn http_returns_404_for_unknown_routes_and_422_for_invalid_contracts() {
    let server = Server::start().await;
    let client = reqwest::Client::new();
    let token = server.token().await;
    assert_eq!(
        client
            .get(format!("{}/missing", server.url))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    for query in [
        "after=-1&limit=1",
        "after=0&limit=0",
        "after=x&limit=10",
        "after=0&after=1",
        "tenant_id=other",
    ] {
        assert_eq!(
            client
                .get(format!("{}/v1/sync/pull?{query}", server.url))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .status(),
            422
        );
    }
    let mut invalid = common::invoice();
    invalid.payload_json = "{}".into();
    assert_eq!(
        client
            .post(format!("{}/v1/sync/push", server.url))
            .bearer_auth(&token)
            .json(&invalid)
            .send()
            .await
            .unwrap()
            .status(),
        422
    );
    server.shutdown().await;
}
