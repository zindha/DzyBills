//! Configurable e-way bill portal adapter.
//!
//! The adapter posts the generated NIC-style payload to a GSP/middleware
//! endpoint. Direct NIC authentication uses RSA/AES exchange and is not
//! embedded here; the endpoint must perform that exchange and return an
//! e-way bill number.

use std::time::Duration;

use dzybills_domain::{Permission, generate_eway_bill};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde_json::Value;
use sqlx::Row;

use super::portal_retry::PortalRetryKind;
use super::{BranchContext, Database, StorageError, current_timestamp};

/// One branch's e-way portal adapter configuration.
#[derive(Clone)]
pub struct EwayPortalConfig {
    /// GSP/middleware endpoint that accepts the NIC-style payload.
    pub endpoint: String,
    /// Bearer token for the adapter. Never log or display this value.
    pub token: String,
}

impl EwayPortalConfig {
    /// Validates the endpoint and token.
    ///
    /// # Errors
    ///
    /// Returns a configuration error for unsafe URLs or unusable tokens.
    pub fn validate(&self) -> Result<(), StorageError> {
        let url = reqwest::Url::parse(self.endpoint.trim())
            .map_err(|_| configuration("enter a valid portal URL"))?;
        let loopback = matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
        );
        if url.host_str().is_none()
            || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(configuration(
                "use an HTTPS portal URL; HTTP is allowed only on loopback",
            ));
        }
        if !(8..=512).contains(&self.token.len()) || self.token.chars().any(char::is_control) {
            return Err(configuration("portal token must be 8 to 512 bytes"));
        }
        Ok(())
    }
}

/// One e-way portal action result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EwayAction {
    /// `cancel` or `update_partb`.
    pub action: String,
    /// `submitted` or `failed`.
    pub status: String,
    /// Portal message, when supplied.
    pub message: Option<String>,
}

/// The latest portal submission result for one invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EwaySubmission {
    /// `submitted` or `failed`.
    pub status: String,
    /// The portal e-way bill number, when accepted.
    pub eway_bill_no: Option<String>,
    /// The portal e-way bill date, when accepted.
    pub eway_bill_date: Option<String>,
    /// The portal validity timestamp, when accepted.
    pub valid_upto: Option<String>,
    /// Human-readable portal message or adapter failure.
    pub message: Option<String>,
    /// The raw response body, when one was received.
    pub response_json: Option<String>,
}

impl Database {
    /// Saves the active branch's portal endpoint and bearer token.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without administer access, a
    /// validation error, or a database error.
    pub async fn save_eway_portal_config(
        &self,
        config: &EwayPortalConfig,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        config.validate()?;
        let context = self.branch_context().await?;
        sqlx::query(
            "INSERT INTO eway_portal_settings (branch_id, endpoint, token, updated_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(branch_id) DO UPDATE SET
                endpoint = excluded.endpoint, token = excluded.token,
                updated_at = excluded.updated_at",
        )
        .bind(&context.branch_id)
        .bind(config.endpoint.trim())
        .bind(config.token.trim())
        .bind(current_timestamp()?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Loads the active branch's portal configuration.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without administer access or a
    /// database error.
    pub async fn eway_portal_config(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Option<EwayPortalConfig>, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        self.eway_portal_config_internal().await
    }

    async fn eway_portal_config_internal(&self) -> Result<Option<EwayPortalConfig>, StorageError> {
        let context = self.branch_context().await?;
        let row =
            sqlx::query("SELECT endpoint, token FROM eway_portal_settings WHERE branch_id = ?")
                .bind(&context.branch_id)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|row| {
            Ok(EwayPortalConfig {
                endpoint: row.try_get("endpoint")?,
                token: row.try_get("token")?,
            })
        })
        .transpose()
    }

    /// Submits the saved Part B transport and generated e-way payload to the
    /// configured GSP/middleware endpoint.
    ///
    /// Transport must already be saved with [`Self::save_eway_transport`].
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access,
    /// [`StorageError::EwayPortalNotConfigured`],
    /// [`StorageError::EwayTransportRequired`],
    /// [`StorageError::InvoiceNotFound`], or a database/validation error.
    pub async fn submit_eway_bill(
        &self,
        invoice_number: &str,
        actor_user_id: Option<&str>,
    ) -> Result<EwaySubmission, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let config = self
            .eway_portal_config_internal()
            .await?
            .ok_or(StorageError::EwayPortalNotConfigured)?;
        config.validate()?;
        let context = self.branch_context().await?;
        let invoice_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM invoices
             WHERE branch_id = ? AND invoice_number = ? AND status = 'completed'",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(invoice_id) = invoice_id else {
            return Err(StorageError::InvoiceNotFound);
        };
        let transport = self
            .eway_transport(invoice_number)
            .await?
            .ok_or(StorageError::EwayTransportRequired)?;
        let data = self
            .einvoice_data(invoice_number)
            .await?
            .ok_or(StorageError::InvoiceNotFound)?;
        let generated = generate_eway_bill(&data, Some(&transport))?;
        let payload: Value = serde_json::from_str(&generated.json).map_err(|_| {
            StorageError::GstReturn(dzybills_domain::GstReturnError::MissingField {
                field: "e-way payload",
            })
        })?;
        let request_json = serde_json::json!({
            "gstin": data.seller_gstin,
            "invoice_number": data.invoice_number,
            "eway": payload,
        })
        .to_string();
        let now = current_timestamp()?;
        let post = post_eway_request(&config, &request_json, Some(&data.seller_gstin)).await?;
        let (status, eway_bill_no, eway_bill_date, valid_upto, message, response_json) =
            match (post.body, post.failure) {
                (Some(body), _) => parse_response(post.http_success, &body),
                (_, failure) => ("failed".to_owned(), None, None, None, failure, None),
            };
        sqlx::query(
            "INSERT INTO eway_submissions
                (branch_id, invoice_id, status, eway_bill_no, eway_bill_date, valid_upto,
                 request_json, response_json, error, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(branch_id, invoice_id) DO UPDATE SET
                status = excluded.status, eway_bill_no = excluded.eway_bill_no,
                eway_bill_date = excluded.eway_bill_date, valid_upto = excluded.valid_upto,
                request_json = excluded.request_json, response_json = excluded.response_json,
                error = excluded.error, updated_at = excluded.updated_at",
        )
        .bind(&context.branch_id)
        .bind(&invoice_id)
        .bind(&status)
        .bind(&eway_bill_no)
        .bind(&eway_bill_date)
        .bind(&valid_upto)
        .bind(&request_json)
        .bind(&response_json)
        .bind(&message)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        if status == "submitted" {
            self.mark_portal_retry_submitted(
                &context,
                &invoice_id,
                PortalRetryKind::EwaySubmit,
                now,
            )
            .await?;
        } else {
            self.enqueue_portal_retry(
                &context,
                &invoice_id,
                PortalRetryKind::EwaySubmit,
                &request_json,
                message.as_deref(),
                now,
            )
            .await?;
        }
        Ok(EwaySubmission {
            status,
            eway_bill_no,
            eway_bill_date,
            valid_upto,
            message,
            response_json,
        })
    }

    /// Cancels an active e-way bill through the configured adapter.
    ///
    /// # Errors
    ///
    /// Returns configuration, invoice/submission, validation or database errors.
    pub async fn cancel_eway_bill(
        &self,
        invoice_number: &str,
        reason_code: i64,
        remark: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<EwayAction, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        if !(1..=4).contains(&reason_code) {
            return Err(StorageError::EwayPortal(
                "cancel reason code must be between 1 and 4".to_owned(),
            ));
        }
        let remark = remark.unwrap_or("").trim();
        if remark.chars().count() > 500 || remark.contains(char::is_control) {
            return Err(StorageError::EwayPortal(
                "cancel remark must be at most 500 printable characters".to_owned(),
            ));
        }
        let (config, invoice_id, gstin, eway_bill_no) =
            self.eway_action_context(invoice_number).await?;
        let request_json = serde_json::json!({
            "gstin": gstin,
            "action": "CANCEL",
            "eway_bill_no": eway_bill_no,
            "reason_code": reason_code,
            "remark": remark,
        })
        .to_string();
        self.post_eway_action(&config, &invoice_id, "cancel", &request_json)
            .await
    }

    /// Updates Part B vehicle details for an active e-way bill.
    ///
    /// # Errors
    ///
    /// Returns configuration, invoice/submission, validation or database errors.
    pub async fn update_eway_vehicle(
        &self,
        invoice_number: &str,
        actor_user_id: Option<&str>,
    ) -> Result<EwayAction, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let (config, invoice_id, gstin, eway_bill_no) =
            self.eway_action_context(invoice_number).await?;
        let transport = self
            .eway_transport(invoice_number)
            .await?
            .ok_or(StorageError::EwayTransportRequired)?;
        let request_json = serde_json::json!({
            "gstin": gstin,
            "action": "UPDATE_PARTB",
            "eway_bill_no": eway_bill_no,
            "vehicleNo": normalize_vehicle(&transport.vehicle_number),
            "transDistance": transport.distance_km.to_string(),
            "transporterId": transport.transporter_id,
            "transDocNo": transport.transport_document_number,
            "transDocDate": transport.transport_document_date.map(|date| {
                let iso = date.to_iso();
                format!("{}/{}/{}", &iso[8..10], &iso[5..7], &iso[0..4])
            }),
        })
        .to_string();
        self.post_eway_action(&config, &invoice_id, "update_partb", &request_json)
            .await
    }

    async fn eway_action_context(
        &self,
        invoice_number: &str,
    ) -> Result<(EwayPortalConfig, String, String, String), StorageError> {
        let config = self
            .eway_portal_config_internal()
            .await?
            .ok_or(StorageError::EwayPortalNotConfigured)?;
        config.validate()?;
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT i.id, b.gstin, s.eway_bill_no
             FROM invoices i
             JOIN branches b ON b.id = i.branch_id
             JOIN eway_submissions s ON s.invoice_id = i.id AND s.branch_id = i.branch_id
             WHERE i.branch_id = ? AND i.invoice_number = ? AND i.status = 'completed'
               AND s.status = 'submitted'",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(StorageError::EwayPortal(
                "submit the e-way bill before cancelling or updating it".to_owned(),
            ));
        };
        let gstin: Option<String> = row.try_get("gstin")?;
        let eway_bill_no: Option<String> = row.try_get("eway_bill_no")?;
        Ok((
            config,
            row.try_get("id")?,
            gstin.unwrap_or_default(),
            eway_bill_no.unwrap_or_default(),
        ))
    }

    async fn post_eway_action(
        &self,
        config: &EwayPortalConfig,
        invoice_id: &str,
        action: &str,
        request_json: &str,
    ) -> Result<EwayAction, StorageError> {
        let context = self.branch_context().await?;
        let post = post_eway_request(config, request_json, None).await?;
        let now = current_timestamp()?;
        let (status, message, response_json) = match (post.body, post.failure) {
            (Some(body), _) => parse_action_response(post.http_success, &body),
            (_, failure) => ("failed".to_owned(), failure, None),
        };
        sqlx::query(
            "INSERT INTO eway_actions
                (id, branch_id, invoice_id, action, status, request_json, response_json, error, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&context.branch_id)
        .bind(invoice_id)
        .bind(action)
        .bind(&status)
        .bind(request_json)
        .bind(&response_json)
        .bind(&message)
        .bind(now)
        .execute(&self.pool)
        .await?;
        let kind = if action == "cancel" {
            PortalRetryKind::EwayCancel
        } else {
            PortalRetryKind::EwayUpdatePartb
        };
        if status == "submitted" {
            self.mark_portal_retry_submitted(&context, invoice_id, kind, now)
                .await?;
        } else {
            self.enqueue_portal_retry(
                &context,
                invoice_id,
                kind,
                request_json,
                message.as_deref(),
                now,
            )
            .await?;
        }
        Ok(EwayAction {
            action: action.to_owned(),
            status,
            message,
        })
    }
}

struct EwayPost {
    http_success: bool,
    body: Option<String>,
    failure: Option<String>,
}

async fn post_eway_request(
    config: &EwayPortalConfig,
    request_json: &str,
    gstin: Option<&str>,
) -> Result<EwayPost, StorageError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| StorageError::EwayPortal(error.to_string()))?;
    let mut request = client
        .post(config.endpoint.trim())
        .header(AUTHORIZATION, format!("Bearer {}", config.token.trim()))
        .header(CONTENT_TYPE, "application/json")
        .body(request_json.to_owned());
    if let Some(gstin) = gstin {
        request = request.header("Gstin", gstin);
    }
    match request.send().await {
        Ok(response) => {
            let http_success = response.status().is_success();
            let body = response.text().await.unwrap_or_default();
            if body.len() > 512 * 1024 {
                Ok(EwayPost {
                    http_success: false,
                    body: None,
                    failure: Some("portal response was too large".to_owned()),
                })
            } else {
                Ok(EwayPost {
                    http_success,
                    body: Some(body),
                    failure: None,
                })
            }
        }
        Err(error) => Ok(EwayPost {
            http_success: false,
            body: None,
            failure: Some(format!("portal request failed: {error}")),
        }),
    }
}

fn request_gstin(request_json: &str) -> Option<String> {
    serde_json::from_str::<Value>(request_json)
        .ok()
        .and_then(|value| value.get("gstin")?.as_str().map(str::to_owned))
}

impl Database {
    /// Retries one queued e-way operation and records its portal result.
    #[expect(
        clippy::too_many_lines,
        reason = "retry loads the config, verifies the invoice, posts and records the portal outcome"
    )]
    pub(crate) async fn retry_eway_queued(
        &self,
        context: &BranchContext,
        invoice_id: &str,
        kind: PortalRetryKind,
        request_json: &str,
    ) -> Result<Result<(), String>, StorageError> {
        let Some(config) = self.eway_portal_config_internal().await? else {
            return Ok(Err(
                "configure the e-way portal endpoint and token first".to_owned()
            ));
        };
        if let Err(error) = config.validate() {
            return Ok(Err(error.to_string()));
        }
        let invoice: Option<String> = sqlx::query_scalar(
            "SELECT id FROM invoices
             WHERE id = ? AND branch_id = ? AND status = 'completed'",
        )
        .bind(invoice_id)
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?;
        if invoice.is_none() {
            return Ok(Err(
                "the invoice for this portal retry no longer exists".to_owned()
            ));
        }
        let now = current_timestamp()?;
        match kind {
            PortalRetryKind::EwaySubmit => {
                let post = post_eway_request(
                    &config,
                    request_json,
                    request_gstin(request_json).as_deref(),
                )
                .await?;
                let (status, eway_bill_no, eway_bill_date, valid_upto, message, response_json) =
                    match (post.body, post.failure) {
                        (Some(body), _) => parse_response(post.http_success, &body),
                        (_, failure) => ("failed".to_owned(), None, None, None, failure, None),
                    };
                sqlx::query(
                    "INSERT INTO eway_submissions
                        (branch_id, invoice_id, status, eway_bill_no, eway_bill_date, valid_upto,
                         request_json, response_json, error, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(branch_id, invoice_id) DO UPDATE SET
                        status = excluded.status, eway_bill_no = excluded.eway_bill_no,
                        eway_bill_date = excluded.eway_bill_date, valid_upto = excluded.valid_upto,
                        request_json = excluded.request_json, response_json = excluded.response_json,
                        error = excluded.error, updated_at = excluded.updated_at",
                )
                .bind(&context.branch_id)
                .bind(invoice_id)
                .bind(&status)
                .bind(&eway_bill_no)
                .bind(&eway_bill_date)
                .bind(&valid_upto)
                .bind(request_json)
                .bind(&response_json)
                .bind(&message)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await?;
                if status == "submitted" {
                    Ok(Ok(()))
                } else {
                    Ok(Err(message.unwrap_or_else(|| {
                        "portal rejected the e-way submission".to_owned()
                    })))
                }
            }
            PortalRetryKind::EwayCancel | PortalRetryKind::EwayUpdatePartb => {
                let submitted: Option<String> = sqlx::query_scalar(
                    "SELECT eway_bill_no FROM eway_submissions
                     WHERE branch_id = ? AND invoice_id = ? AND status = 'submitted'",
                )
                .bind(&context.branch_id)
                .bind(invoice_id)
                .fetch_optional(&self.pool)
                .await?;
                if submitted.is_none() {
                    return Ok(Err("the e-way bill is not submitted locally".to_owned()));
                }
                let action = if kind == PortalRetryKind::EwayCancel {
                    "cancel"
                } else {
                    "update_partb"
                };
                let post = post_eway_request(&config, request_json, None).await?;
                let (status, message, response_json) = match (post.body, post.failure) {
                    (Some(body), _) => parse_action_response(post.http_success, &body),
                    (_, failure) => ("failed".to_owned(), failure, None),
                };
                sqlx::query(
                    "INSERT INTO eway_actions
                        (id, branch_id, invoice_id, action, status, request_json, response_json, error, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&context.branch_id)
                .bind(invoice_id)
                .bind(action)
                .bind(&status)
                .bind(request_json)
                .bind(&response_json)
                .bind(&message)
                .bind(now)
                .execute(&self.pool)
                .await?;
                if status == "submitted" {
                    Ok(Ok(()))
                } else {
                    Ok(Err(message.unwrap_or_else(|| {
                        "portal rejected the e-way action".to_owned()
                    })))
                }
            }
            _ => Ok(Err("unsupported e-way retry".to_owned())),
        }
    }
}

fn normalize_vehicle(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .flat_map(char::to_uppercase)
        .collect()
}

fn parse_action_response(
    http_success: bool,
    body: &str,
) -> (String, Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return (
            "failed".to_owned(),
            Some("portal returned non-JSON".to_owned()),
            Some(body.to_owned()),
        );
    };
    let status_value = value.get("status");
    let success = status_value
        .and_then(|value| {
            value
                .as_str()
                .map(|text| text == "1")
                .or_else(|| value.as_i64().map(|number| number == 1))
        })
        .unwrap_or(http_success);
    let message = text_field(&value, &["message", "info", "error"]);
    (
        if success { "submitted" } else { "failed" }.to_owned(),
        message,
        Some(body.to_owned()),
    )
}

#[allow(clippy::type_complexity)]
type SubmissionResult = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn parse_response(http_success: bool, body: &str) -> SubmissionResult {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return (
            "failed".to_owned(),
            None,
            None,
            None,
            Some("portal returned non-JSON".to_owned()),
            Some(body.to_owned()),
        );
    };
    let data = value
        .get("data")
        .filter(|value| value.is_object())
        .unwrap_or(&value);
    let status_value = value.get("status").or_else(|| data.get("status"));
    let success = status_value
        .and_then(|value| {
            value
                .as_str()
                .map(|text| text == "1")
                .or_else(|| value.as_i64().map(|number| number == 1))
        })
        .unwrap_or(http_success);
    let eway_bill_no = text_field(data, &["ewb_no", "ewayBillNo", "eway_bill_no"]);
    let eway_bill_date = text_field(data, &["ewb_date", "ewayBillDate", "eway_bill_date"]);
    let valid_upto = text_field(data, &["valid_upto", "validUpto", "valid_upto"]);
    let message = text_field(&value, &["message", "info", "error"])
        .or_else(|| text_field(data, &["message", "info", "error"]));
    let status = if success && eway_bill_no.is_some() {
        "submitted"
    } else {
        "failed"
    };
    (
        status.to_owned(),
        eway_bill_no,
        eway_bill_date,
        valid_upto,
        message,
        Some(body.to_owned()),
    )
}

fn text_field(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    })
}

fn configuration(message: &str) -> StorageError {
    StorageError::EwayPortal(message.to_owned())
}
