use std::{io::Read, sync::Mutex, time::Duration};

use dzybills_domain::{
    DeviceCredentials, PullResponse, PushRequest, PushResponse, SyncEvent, SyncScope, TokenResponse,
};
use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder, Response},
};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::{RemoteSyncConfig, SyncTransport};

const MAX_RESPONSE: u64 = 16 * 1024 * 1024;

/// Blocking authenticated remote transport. Construct, use, and drop it on a
/// worker thread outside an async runtime. Tokens live only in this instance.
pub struct RemoteTransport {
    client: Client,
    endpoint: String,
    credentials: DeviceCredentials,
    token: Mutex<Option<String>>,
}

impl RemoteTransport {
    /// Creates a transport without contacting the server.
    ///
    /// # Errors
    /// Returns a configuration or HTTP-client setup error.
    pub fn new(config: &RemoteSyncConfig, scope: &SyncScope) -> Result<Self, String> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err("Remote transport requires a blocking worker thread.".into());
        }
        config.validate().map_err(|error| error.to_string())?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| "Could not create the remote HTTP client.".to_owned())?;
        Ok(Self {
            client,
            endpoint: config.endpoint.trim().trim_end_matches('/').to_owned(),
            credentials: DeviceCredentials {
                device_id: config.device_id.trim().to_owned(),
                secret: config.secret.clone(),
                scope: scope.clone(),
            },
            token: Mutex::new(None),
        })
    }

    /// Authenticates and verifies cloud health and the returned scope.
    ///
    /// # Errors
    /// Returns an authentication, network, or mismatched-health-response error.
    pub fn test_connection(&self) -> Result<(), String> {
        let response: Health =
            self.request(|| self.client.get(format!("{}/health", self.endpoint)))?;
        if response.status != "ok" || response.scope != self.credentials.scope {
            return Err("Cloud health returned a different device scope.".into());
        }
        Ok(())
    }

    /// Reads and validates one tenant-scoped cursor page.
    ///
    /// # Errors
    /// Returns a network error or rejects nonmonotonic and foreign-tenant events.
    pub fn pull(&self, after: i64, limit: i64) -> Result<PullResponse, String> {
        if after < 0 || !(1..=1000).contains(&limit) {
            return Err("Invalid pull cursor or limit.".into());
        }
        let response: PullResponse = self.request(|| {
            self.client.get(format!(
                "{}/v1/sync/pull?after={after}&limit={limit}",
                self.endpoint
            ))
        })?;
        let mut cursor = after;
        if i64::try_from(response.events.len()).unwrap_or(i64::MAX) > limit {
            return Err("Cloud pull exceeded the requested page size.".into());
        }
        for item in &response.events {
            if item.cursor <= cursor
                || item.event.tenant_id != self.credentials.scope.tenant_id
                || item.event.validate().is_err()
            {
                return Err("Cloud pull returned an invalid cursor or event scope.".into());
            }
            cursor = item.cursor;
        }
        if response.next_cursor != cursor {
            return Err("Cloud pull cursor did not match its events.".into());
        }
        Ok(response)
    }

    fn access_token(&self) -> Result<String, String> {
        if let Some(token) = self
            .token
            .lock()
            .map_err(|_| "Remote session is unavailable.")?
            .clone()
        {
            return Ok(token);
        }
        let response = self
            .client
            .post(format!("{}/v1/auth/token", self.endpoint))
            .json(&self.credentials)
            .send()
            .map_err(|_| {
                "Cloud authentication request failed; check the endpoint and connection.".to_owned()
            })?;
        let token: TokenResponse = decode(response)?;
        if token.access_token.is_empty() || token.access_token.len() > 256 || token.expires_in <= 0
        {
            return Err("Cloud returned an invalid session.".into());
        }
        *self
            .token
            .lock()
            .map_err(|_| "Remote session is unavailable.")? = Some(token.access_token.clone());
        Ok(token.access_token)
    }

    fn request<T: DeserializeOwned>(
        &self,
        build: impl Fn() -> RequestBuilder,
    ) -> Result<T, String> {
        for attempt in 0..2 {
            let token = self.access_token()?;
            let response = build().bearer_auth(token).send().map_err(|_| {
                "Cloud request failed; check the endpoint and connection.".to_owned()
            })?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                *self
                    .token
                    .lock()
                    .map_err(|_| "Remote session is unavailable.")? = None;
                continue;
            }
            return decode(response);
        }
        Err("Cloud authentication failed.".into())
    }
}

impl SyncTransport for RemoteTransport {
    fn send(&self, event: &SyncEvent) -> Result<(), String> {
        if event.tenant_id != self.credentials.scope.tenant_id
            || event.branch_id != self.credentials.scope.branch_id
            || event.terminal_id.as_deref() != Some(self.credentials.scope.terminal_id.as_str())
        {
            return Err("Event does not match the provisioned device scope.".into());
        }
        let request = PushRequest {
            events: vec![event.clone()],
        };
        let response: PushResponse = self.request(|| {
            self.client
                .post(format!("{}/v1/sync/push", self.endpoint))
                .json(&request)
        })?;
        if response.outcomes.len() != 1 || response.outcomes[0].event_id != event.event_id {
            return Err("Cloud did not acknowledge the submitted event.".into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Health {
    status: String,
    scope: SyncScope,
}

fn decode<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    if response.status() != StatusCode::OK {
        return Err(match response.status() {
            StatusCode::UNAUTHORIZED => {
                "Cloud returned HTTP 401: device authentication failed.".to_owned()
            }
            StatusCode::FORBIDDEN => {
                "Cloud returned HTTP 403: device scope was rejected.".to_owned()
            }
            StatusCode::CONFLICT => {
                "Cloud returned HTTP 409: finalized entity conflict; cloud review required."
                    .to_owned()
            }
            status => format!("Cloud returned HTTP {}.", status.as_u16()),
        });
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the cloud response.".to_owned())?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_RESPONSE {
        return Err("Cloud response exceeded the size limit.".into());
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "Cloud returned an invalid JSON response.".to_owned())
}
