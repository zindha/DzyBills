use std::{
    collections::HashMap,
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use dzybills_domain::{DeviceCredentials, PushRequest, SyncEvent};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};

use crate::{CloudError, CloudStore, invalid};

const MAX_HEADER: usize = 16 * 1024;
const MAX_BODY: usize = 1024 * 1024;

/// Serves one bounded HTTP/1.1 JSON request per connection until shutdown.
/// The listener may bind port zero for deterministic integration tests.
/// At most 64 connections are active; headers are limited to 16 KiB and bodies
/// to 1 MiB. Chunked encoding, pipelining, and keep-alive are unsupported.
/// All connection tasks are cancelled and joined before shutdown returns.
///
/// # Errors
/// Returns an IO error if accepting a connection fails.
pub async fn serve(
    listener: TcpListener,
    store: CloudStore,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<(), CloudError> {
    tokio::pin!(shutdown);
    let mut tasks = JoinSet::new();
    let result = loop {
        tokio::select! {
            () = &mut shutdown => break Ok(()),
            accepted = listener.accept(), if tasks.len() < 64 => {
                match accepted {
                    Ok((stream, _)) => {
                        let store = store.clone();
                        tasks.spawn(async move {
                            if handle(stream, &store).await.is_err() {
                                eprintln!("cloud connection closed before response completed");
                            }
                        });
                    }
                    Err(error) => break Err(CloudError::Io(error)),
                }
            }
            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                if result.is_err() { eprintln!("cloud connection task failed"); }
            }
        }
    };
    tasks.abort_all();
    while let Some(result) = tasks.join_next().await {
        if result.is_err_and(|error| !error.is_cancelled()) {
            eprintln!("cloud connection task failed during shutdown");
        }
    }
    result
}

struct Request {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn handle(mut stream: TcpStream, store: &CloudStore) -> Result<(), CloudError> {
    let request = timeout(Duration::from_secs(10), read_request(&mut stream))
        .await
        .unwrap_or(Err(CloudError::BadRequest));
    let result = match request {
        Ok(request) => route(store, &request).await,
        Err(error) => Err(error),
    };
    let (status, body) = match result {
        Ok(body) => (200, body),
        Err(error) => error_response(&error),
    };
    let body = body.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        _ => "Internal Server Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    timeout(
        Duration::from_secs(10),
        stream.write_all(response.as_bytes()),
    )
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "response deadline"))??;
    stream.shutdown().await?;
    Ok(())
}

fn error_response(error: &CloudError) -> (u16, Value) {
    let status = match error {
        CloudError::BadRequest => 400,
        CloudError::Unauthorized => 401,
        CloudError::Forbidden => 403,
        CloudError::NotFound => 404,
        CloudError::Conflict => 409,
        CloudError::Validation(_) => 422,
        _ => 500,
    };
    let message = if status == 500 {
        "cloud service unavailable".to_owned()
    } else {
        error.to_string()
    };
    (status, json!({"error": message}))
}

async fn read_request(stream: &mut TcpStream) -> Result<Request, CloudError> {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    let header_end = loop {
        let count = stream.read(&mut buffer).await?;
        if count == 0 {
            return Err(CloudError::BadRequest);
        }
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            if end > MAX_HEADER {
                return Err(CloudError::BadRequest);
            }
            break end + 4;
        }
        if bytes.len() > MAX_HEADER {
            return Err(CloudError::BadRequest);
        }
    };
    let head = std::str::from_utf8(&bytes[..header_end - 4]).map_err(|_| CloudError::BadRequest)?;
    let (method, target, headers) = parse_head(head)?;
    if headers.contains_key("transfer-encoding") || headers.contains_key("expect") {
        return Err(CloudError::BadRequest);
    }
    let length = match headers.get("content-length") {
        Some(value) if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
            value.parse::<usize>().map_err(|_| CloudError::BadRequest)?
        }
        None if method == "GET" => 0,
        _ => return Err(CloudError::BadRequest),
    };
    if length > MAX_BODY || (method == "GET" && length != 0) {
        return Err(CloudError::BadRequest);
    }
    if method == "POST"
        && !headers.get("content-type").is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return Err(CloudError::BadRequest);
    }
    let expected = header_end + length;
    if bytes.len() > expected {
        return Err(CloudError::BadRequest);
    }
    while bytes.len() < expected {
        let remaining = (expected - bytes.len()).min(buffer.len());
        let count = stream.read(&mut buffer[..remaining]).await?;
        if count == 0 {
            return Err(CloudError::BadRequest);
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    Ok(Request {
        method,
        target,
        headers,
        body: bytes[header_end..].to_vec(),
    })
}

fn parse_head(head: &str) -> Result<(String, String, HashMap<String, String>), CloudError> {
    let mut lines = head.split("\r\n");
    let parts = lines
        .next()
        .ok_or(CloudError::BadRequest)?
        .split(' ')
        .collect::<Vec<_>>();
    if parts.len() != 3
        || parts[2] != "HTTP/1.1"
        || parts[0].is_empty()
        || !parts[0].bytes().all(|byte| byte.is_ascii_uppercase())
        || !parts[1].starts_with('/')
        || parts[1].len() > 2048
        || !parts[1].is_ascii()
        || parts[1].contains(['#', '\r', '\n'])
    {
        return Err(CloudError::BadRequest);
    }
    let mut headers = HashMap::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(CloudError::BadRequest)?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
            || value
                .bytes()
                .any(|byte| byte.is_ascii_control() && byte != b'\t')
        {
            return Err(CloudError::BadRequest);
        }
        if headers
            .insert(name.to_ascii_lowercase(), value.trim().to_owned())
            .is_some()
        {
            return Err(CloudError::BadRequest);
        }
    }
    if headers.get("host").is_none_or(String::is_empty) {
        return Err(CloudError::BadRequest);
    }
    Ok((parts[0].to_owned(), parts[1].to_owned(), headers))
}

async fn route(store: &CloudStore, request: &Request) -> Result<Value, CloudError> {
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid("server clock"))?
            .as_secs(),
    )
    .map_err(|_| invalid("server clock"))?;
    if request.method == "POST" && request.target == "/v1/auth/token" {
        let credentials: DeviceCredentials =
            serde_json::from_slice(&request.body).map_err(|_| CloudError::BadRequest)?;
        return Ok(serde_json::to_value(
            store.issue_token(&credentials, now).await?,
        )?);
    }
    let token = request
        .headers
        .get("authorization")
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, token)| {
            scheme.eq_ignore_ascii_case("bearer") && !token.contains(char::is_whitespace)
        })
        .map(|(_, token)| token)
        .ok_or(CloudError::Unauthorized)?;
    let scope = store.authenticate(token, now).await?;
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((&request.target, ""));
    match (request.method.as_str(), path) {
        ("GET", "/health") if query.is_empty() => {
            sqlx::query("SELECT 1").execute(store.pool()).await?;
            Ok(json!({"status":"ok", "scope":scope}))
        }
        ("POST", "/v1/sync/push") if query.is_empty() => {
            let batch: Incoming =
                serde_json::from_slice(&request.body).map_err(|_| CloudError::BadRequest)?;
            let events = match batch {
                Incoming::Batch(batch) => batch.events,
                Incoming::Many(events) => events,
                Incoming::One(event) => vec![*event],
            };
            Ok(serde_json::to_value(
                store.push(&scope, &events, now).await?,
            )?)
        }
        ("GET", "/v1/sync/pull") => {
            let (after, limit) = pull_bounds(query)?;
            Ok(serde_json::to_value(
                store.pull(&scope, after, limit).await?,
            )?)
        }
        _ => Err(CloudError::NotFound),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Incoming {
    Batch(PushRequest),
    Many(Vec<SyncEvent>),
    One(Box<SyncEvent>),
}

fn pull_bounds(query: &str) -> Result<(i64, i64), CloudError> {
    let mut after = None;
    let mut limit = None;
    if !query.is_empty() {
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').ok_or_else(|| invalid("pull query"))?;
            let slot = match key {
                "after" => &mut after,
                "limit" => &mut limit,
                _ => return Err(invalid("unknown pull query field")),
            };
            if slot.is_some() {
                return Err(invalid("duplicate pull query field"));
            }
            *slot = Some(
                value
                    .parse::<i64>()
                    .map_err(|_| invalid("pull query number"))?,
            );
        }
    }
    Ok((after.unwrap_or(0), limit.unwrap_or(100)))
}
