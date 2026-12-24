//! Bounded one-request HTTP/1.1 transport, following the cloud server's framing pattern.

use std::{collections::HashMap, net::IpAddr, sync::Arc, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinSet,
    time::timeout,
};

use crate::{BridgeError, MAX_BODY_BYTES, State, routes};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

const MAX_HEADER: usize = 16 * 1024;
const SMALL_BODY: usize = 16 * 1024;

pub(crate) struct Request {
    pub method: String,
    pub target: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub(crate) async fn serve(
    listener: TcpListener,
    tls: TlsAcceptor,
    state: Arc<State>,
    mut stop: oneshot::Receiver<()>,
) -> Result<(), BridgeError> {
    let mut tasks = JoinSet::new();
    let result = loop {
        tokio::select! {
            _ = &mut stop => break Ok(()),
            accepted=listener.accept(), if tasks.len()<8 => {
                match accepted {
                    Ok((stream,peer)) => {
                        let state=Arc::clone(&state);
                        if !is_lan_peer(peer.ip()) { continue; }
                        let tls = tls.clone();
                        tasks.spawn(async move {
                            if let Ok(Ok(stream)) = timeout(Duration::from_secs(5), tls.accept(stream)).await {
                                if handle(stream, peer.ip(), &state).await.is_err() {
                                    eprintln!("mobile bridge connection closed before response completed");
                                }
                            }
                        });
                    }
                    Err(e)=>break Err(e.into()),
                }
            }
            Some(joined)=tasks.join_next(),if !tasks.is_empty()=> { if joined.is_err() { eprintln!("mobile bridge connection worker failed"); } }
        }
    };
    drop(listener);
    // Drain writes rather than cancelling a receipt or leaving an upload halfway through.
    while let Some(joined) = tasks.join_next().await {
        if joined.is_err() {
            eprintln!("mobile bridge connection worker failed during shutdown");
        }
    }
    result
}

async fn handle(
    mut stream: TlsStream<TcpStream>,
    peer: IpAddr,
    state: &State,
) -> Result<(), BridgeError> {
    let request = timeout(Duration::from_secs(15), read_request(&mut stream))
        .await
        .unwrap_or(Err(BridgeError::BadRequest));
    let result = match request {
        Ok(request) => routes::route(state, peer, &request).await,
        Err(e) => Err(e),
    };
    let (status, body) = match result {
        Ok(body) => (200, body),
        Err(e) => e.response(),
    };
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        _ => "Internal Server Error",
    };
    let body = body.to_string();
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\r\n{body}",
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

fn is_lan_peer(peer: IpAddr) -> bool {
    match peer {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

async fn read_request(stream: &mut TlsStream<TcpStream>) -> Result<Request, BridgeError> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    let end = loop {
        let count = stream.read(&mut buffer).await?;
        if count == 0 {
            return Err(BridgeError::BadRequest);
        }
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            if end > MAX_HEADER {
                return Err(BridgeError::TooLarge("HTTP headers exceed 16 KiB"));
            }
            break end + 4;
        }
        if bytes.len() > MAX_HEADER {
            return Err(BridgeError::TooLarge("HTTP headers exceed 16 KiB"));
        }
    };
    let head = std::str::from_utf8(&bytes[..end - 4]).map_err(|_| BridgeError::BadRequest)?;
    let mut request = parse_head(head)?;
    if request.headers.contains_key("transfer-encoding") || request.headers.contains_key("expect") {
        return Err(BridgeError::BadRequest);
    }
    let length = match request.headers.get("content-length") {
        Some(text) if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => text
            .parse::<usize>()
            .map_err(|_| BridgeError::TooLarge("request body is too large"))?,
        None if request.method == "GET" || request.method == "DELETE" => 0,
        _ => return Err(BridgeError::BadRequest),
    };
    let limit = if request.method == "POST" && request.target == "/v1/bills" {
        MAX_BODY_BYTES
    } else {
        SMALL_BODY
    };
    if length > limit {
        return Err(BridgeError::TooLarge("request body exceeds endpoint limit"));
    }
    if (request.method == "GET" || request.method == "DELETE") && length != 0 {
        return Err(BridgeError::BadRequest);
    }
    if request.method == "POST"
        && !request.headers.get("content-type").is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return Err(BridgeError::BadRequest);
    }
    let expected = end + length;
    if bytes.len() > expected {
        return Err(BridgeError::BadRequest);
    }
    while bytes.len() < expected {
        let remaining = (expected - bytes.len()).min(buffer.len());
        let count = stream.read(&mut buffer[..remaining]).await?;
        if count == 0 {
            return Err(BridgeError::BadRequest);
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    request.body = bytes.split_off(end);
    Ok(request)
}

fn parse_head(head: &str) -> Result<Request, BridgeError> {
    let mut lines = head.split("\r\n");
    let parts: Vec<_> = lines
        .next()
        .ok_or(BridgeError::BadRequest)?
        .split(' ')
        .collect();
    if parts.len() != 3
        || parts[2] != "HTTP/1.1"
        || !matches!(parts[0], "GET" | "POST" | "DELETE")
        || !parts[1].starts_with('/')
        || parts[1].len() > 2048
        || !parts[1].is_ascii()
        || parts[1].bytes().any(|b| b.is_ascii_control() || b == b'#')
    {
        return Err(BridgeError::BadRequest);
    }
    let mut headers = HashMap::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(BridgeError::BadRequest)?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
        {
            return Err(BridgeError::BadRequest);
        }
        if headers
            .insert(name.to_ascii_lowercase(), value.trim().to_owned())
            .is_some()
        {
            return Err(BridgeError::BadRequest);
        }
    }
    if headers.get("host").is_none_or(String::is_empty) {
        return Err(BridgeError::BadRequest);
    }
    Ok(Request {
        method: parts[0].to_owned(),
        target: parts[1].to_owned(),
        headers,
        body: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::is_lan_peer;

    #[test]
    fn public_peer_addresses_cannot_use_the_lan_bridge() {
        for allowed in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.5.6",
            "192.168.1.7",
            "169.254.1.2",
            "::1",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(is_lan_peer(allowed.parse().unwrap()), "{allowed}");
        }
        for denied in [
            "8.8.8.8",
            "172.32.0.1",
            "192.169.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "2001:4860:4860::8888",
        ] {
            assert!(!is_lan_peer(denied.parse().unwrap()), "{denied}");
        }
    }
}
