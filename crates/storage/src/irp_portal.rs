//! Configurable IRP/GSP adapter for e-invoice submission.

use std::time::Duration;

use dzybills_domain::{Permission, generate_einvoice};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde_json::Value;
use sqlx::Row;

use super::portal_retry::PortalRetryKind;
use super::{BranchContext, Database, StorageError, current_timestamp};

/// One branch's IRP/GSP adapter configuration.
#[derive(Clone)]
pub struct IrpPortalConfig {
    /// GSP/middleware endpoint accepting the INV-01 payload.
    pub endpoint: String,
    /// Bearer token for the adapter. Never log or display this value.
    pub token: String,
}

impl IrpPortalConfig {
    /// Validates the endpoint and token.
    ///
    /// # Errors
    ///
    /// Returns a configuration error for unsafe URLs or unusable tokens.
    pub fn validate(&self) -> Result<(), StorageError> {
        let url = reqwest::Url::parse(self.endpoint.trim())
            .map_err(|_| configuration("enter a valid IRP URL"))?;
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
                "use an HTTPS IRP URL; HTTP is allowed only on loopback",
            ));
        }
        if !(8..=512).contains(&self.token.len()) || self.token.chars().any(char::is_control) {
            return Err(configuration("IRP token must be 8 to 512 bytes"));
        }
        Ok(())
    }
}

/// The latest IRP submission result for one invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrpSubmission {
    /// `submitted` or `failed`.
    pub status: String,
    /// The IRP invoice reference number.
    pub irn: Option<String>,
    /// IRP acknowledgement number.
    pub ack_no: Option<String>,
    /// IRP acknowledgement date.
    pub ack_date: Option<String>,
    /// The IRP-signed QR payload.
    pub signed_qr: Option<String>,
    /// Human-readable portal message or adapter failure.
    pub message: Option<String>,
    /// The raw response body, when one was received.
    pub response_json: Option<String>,
}

impl Database {
    /// Saves the active branch's IRP endpoint and bearer token.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without administer access, a
    /// validation error, or a database error.
    pub async fn save_irp_portal_config(
        &self,
        config: &IrpPortalConfig,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        config.validate()?;
        let context = self.branch_context().await?;
        sqlx::query(
            "INSERT INTO irp_portal_settings (branch_id, endpoint, token, updated_at)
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

    /// Loads the active branch's IRP configuration.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without administer access or a
    /// database error.
    pub async fn irp_portal_config(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Option<IrpPortalConfig>, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        self.irp_portal_config_internal().await
    }

    async fn irp_portal_config_internal(&self) -> Result<Option<IrpPortalConfig>, StorageError> {
        let context = self.branch_context().await?;
        let row =
            sqlx::query("SELECT endpoint, token FROM irp_portal_settings WHERE branch_id = ?")
                .bind(&context.branch_id)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|row| {
            Ok(IrpPortalConfig {
                endpoint: row.try_get("endpoint")?,
                token: row.try_get("token")?,
            })
        })
        .transpose()
    }

    /// Loads the latest IRP submission for one invoice.
    ///
    /// # Errors
    ///
    /// Returns a database error when the row cannot be read.
    pub async fn irp_submission(
        &self,
        invoice_number: &str,
    ) -> Result<Option<IrpSubmission>, StorageError> {
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT s.status, s.irn, s.ack_no, s.ack_date, s.signed_qr,
                    s.response_json, s.error
             FROM irp_submissions s
             JOIN invoices i ON i.id = s.invoice_id
             WHERE s.branch_id = ? AND i.invoice_number = ?",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(IrpSubmission {
            status: row.try_get("status")?,
            irn: row.try_get("irn")?,
            ack_no: row.try_get("ack_no")?,
            ack_date: row.try_get("ack_date")?,
            signed_qr: row.try_get("signed_qr")?,
            message: row.try_get("error")?,
            response_json: row.try_get("response_json")?,
        }))
    }

    /// Submits one completed B2B invoice to the configured IRP/GSP adapter.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without report access,
    /// [`StorageError::IrpPortalNotConfigured`],
    /// [`StorageError::InvoiceNotFound`], or a database or e-invoice error.
    pub async fn submit_einvoice(
        &self,
        invoice_number: &str,
        actor_user_id: Option<&str>,
    ) -> Result<IrpSubmission, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let config = self
            .irp_portal_config_internal()
            .await?
            .ok_or(StorageError::IrpPortalNotConfigured)?;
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
        let data = self
            .einvoice_data(invoice_number)
            .await?
            .ok_or(StorageError::InvoiceNotFound)?;
        let generated = generate_einvoice(&data)?;
        let payload: Value = serde_json::from_str(&generated.json).map_err(|_| {
            StorageError::IrpPortal("generated e-invoice payload is invalid".to_owned())
        })?;
        let request_json = serde_json::json!({
            "gstin": data.seller_gstin,
            "invoice_number": data.invoice_number,
            "einvoice": payload,
        })
        .to_string();
        let now = current_timestamp()?;
        let post = post_irp_request(&config, &request_json, Some(&data.seller_gstin)).await?;
        let (status, irn, ack_no, ack_date, signed_qr, message, response_json) =
            match (post.body, post.failure) {
                (Some(body), _) => parse_response(post.http_success, &body),
                (_, failure) => ("failed".to_owned(), None, None, None, None, failure, None),
            };
        sqlx::query(
            "INSERT INTO irp_submissions
                (branch_id, invoice_id, status, irn, ack_no, ack_date, signed_qr,
                 request_json, response_json, error, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(branch_id, invoice_id) DO UPDATE SET
                status = excluded.status, irn = excluded.irn, ack_no = excluded.ack_no,
                ack_date = excluded.ack_date, signed_qr = excluded.signed_qr,
                request_json = excluded.request_json, response_json = excluded.response_json,
                error = excluded.error, updated_at = excluded.updated_at",
        )
        .bind(&context.branch_id)
        .bind(&invoice_id)
        .bind(&status)
        .bind(&irn)
        .bind(&ack_no)
        .bind(&ack_date)
        .bind(&signed_qr)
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
                PortalRetryKind::IrpSubmit,
                now,
            )
            .await?;
        } else {
            self.enqueue_portal_retry(
                &context,
                &invoice_id,
                PortalRetryKind::IrpSubmit,
                &request_json,
                message.as_deref(),
                now,
            )
            .await?;
        }
        Ok(IrpSubmission {
            status,
            irn,
            ack_no,
            ack_date,
            signed_qr,
            message,
            response_json,
        })
    }

    /// Cancels an IRN through the configured IRP/GSP adapter.
    ///
    /// # Errors
    ///
    /// Returns configuration, invoice/submission, validation or database errors.
    pub async fn cancel_einvoice(
        &self,
        invoice_number: &str,
        reason_code: i64,
        remark: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        if !(1..=4).contains(&reason_code) {
            return Err(configuration("cancel reason code must be between 1 and 4"));
        }
        let remark = remark.unwrap_or("").trim();
        if remark.chars().count() > 500 || remark.contains(char::is_control) {
            return Err(configuration(
                "cancel remark must be at most 500 printable characters",
            ));
        }
        let config = self
            .irp_portal_config_internal()
            .await?
            .ok_or(StorageError::IrpPortalNotConfigured)?;
        config.validate()?;
        let context = self.branch_context().await?;
        let row = sqlx::query(
            "SELECT i.id, b.gstin, s.irn
             FROM invoices i
             JOIN branches b ON b.id = i.branch_id
             JOIN irp_submissions s ON s.invoice_id = i.id AND s.branch_id = i.branch_id
             WHERE i.branch_id = ? AND i.invoice_number = ? AND i.status = 'completed'
               AND s.status = 'submitted'",
        )
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(configuration("submit the e-invoice before cancelling it"));
        };
        let invoice_id: String = row.try_get("id")?;
        let gstin: Option<String> = row.try_get("gstin")?;
        let irn: Option<String> = row.try_get("irn")?;
        let request_json = serde_json::json!({
            "gstin": gstin.unwrap_or_default(),
            "action": "CANCEL",
            "irn": irn.unwrap_or_default(),
            "reason_code": reason_code,
            "remark": remark,
        })
        .to_string();
        let now = current_timestamp()?;
        let post = post_irp_request(&config, &request_json, None).await?;
        let (status, message, response_json) = match (post.body, post.failure) {
            (Some(body), _) => parse_irp_action_response(post.http_success, &body),
            (_, failure) => ("failed".to_owned(), failure, None),
        };
        sqlx::query(
            "INSERT INTO irp_actions
                (id, branch_id, invoice_id, action, status, request_json, response_json, error, created_at)
             VALUES (?, ?, ?, 'cancel', ?, ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&context.branch_id)
        .bind(&invoice_id)
        .bind(&status)
        .bind(&request_json)
        .bind(&response_json)
        .bind(&message)
        .bind(now)
        .execute(&self.pool)
        .await?;
        if status == "submitted" {
            self.mark_portal_retry_submitted(
                &context,
                &invoice_id,
                PortalRetryKind::IrpCancel,
                now,
            )
            .await?;
            Ok("E-invoice cancelled.".to_owned())
        } else {
            self.enqueue_portal_retry(
                &context,
                &invoice_id,
                PortalRetryKind::IrpCancel,
                &request_json,
                message.as_deref(),
                now,
            )
            .await?;
            Err(StorageError::IrpPortal(message.unwrap_or_default()))
        }
    }
}

struct IrpPost {
    http_success: bool,
    body: Option<String>,
    failure: Option<String>,
}

async fn post_irp_request(
    config: &IrpPortalConfig,
    request_json: &str,
    gstin: Option<&str>,
) -> Result<IrpPost, StorageError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| StorageError::IrpPortal(error.to_string()))?;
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
                Ok(IrpPost {
                    http_success: false,
                    body: None,
                    failure: Some("IRP response was too large".to_owned()),
                })
            } else {
                Ok(IrpPost {
                    http_success,
                    body: Some(body),
                    failure: None,
                })
            }
        }
        Err(error) => Ok(IrpPost {
            http_success: false,
            body: None,
            failure: Some(format!("IRP request failed: {error}")),
        }),
    }
}

fn parse_irp_action_response(
    http_success: bool,
    body: &str,
) -> (String, Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return (
            "failed".to_owned(),
            Some("IRP returned non-JSON".to_owned()),
            Some(body.to_owned()),
        );
    };
    let success = value
        .get("status")
        .and_then(|value| {
            value
                .as_str()
                .map(|text| text == "1")
                .or_else(|| value.as_i64().map(|number| number == 1))
        })
        .unwrap_or(http_success);
    let message = text_any(&value, &["message", "info", "error"]);
    (
        if success { "submitted" } else { "failed" }.to_owned(),
        message,
        Some(body.to_owned()),
    )
}

fn request_gstin(request_json: &str) -> Option<String> {
    serde_json::from_str::<Value>(request_json)
        .ok()
        .and_then(|value| value.get("gstin")?.as_str().map(str::to_owned))
}

impl Database {
    /// Retries one queued IRP operation and records its portal result.
    #[expect(
        clippy::too_many_lines,
        reason = "retry loads the config, verifies the invoice, posts and records the portal outcome"
    )]
    pub(crate) async fn retry_irp_queued(
        &self,
        context: &BranchContext,
        invoice_id: &str,
        kind: PortalRetryKind,
        request_json: &str,
    ) -> Result<Result<(), String>, StorageError> {
        let Some(config) = self.irp_portal_config_internal().await? else {
            return Ok(Err("configure the IRP endpoint and token first".to_owned()));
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
            PortalRetryKind::IrpSubmit => {
                let post = post_irp_request(
                    &config,
                    request_json,
                    request_gstin(request_json).as_deref(),
                )
                .await?;
                let (status, irn, ack_no, ack_date, signed_qr, message, response_json) =
                    match (post.body, post.failure) {
                        (Some(body), _) => parse_response(post.http_success, &body),
                        (_, failure) => {
                            ("failed".to_owned(), None, None, None, None, failure, None)
                        }
                    };
                sqlx::query(
                    "INSERT INTO irp_submissions
                        (branch_id, invoice_id, status, irn, ack_no, ack_date, signed_qr,
                         request_json, response_json, error, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(branch_id, invoice_id) DO UPDATE SET
                        status = excluded.status, irn = excluded.irn, ack_no = excluded.ack_no,
                        ack_date = excluded.ack_date, signed_qr = excluded.signed_qr,
                        request_json = excluded.request_json, response_json = excluded.response_json,
                        error = excluded.error, updated_at = excluded.updated_at",
                )
                .bind(&context.branch_id)
                .bind(invoice_id)
                .bind(&status)
                .bind(&irn)
                .bind(&ack_no)
                .bind(&ack_date)
                .bind(&signed_qr)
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
                        "IRP rejected the e-invoice submission".to_owned()
                    })))
                }
            }
            PortalRetryKind::IrpCancel => {
                let submitted: Option<String> = sqlx::query_scalar(
                    "SELECT irn FROM irp_submissions
                     WHERE branch_id = ? AND invoice_id = ? AND status = 'submitted'",
                )
                .bind(&context.branch_id)
                .bind(invoice_id)
                .fetch_optional(&self.pool)
                .await?;
                if submitted.is_none() {
                    return Ok(Err("the e-invoice is not submitted locally".to_owned()));
                }
                let post = post_irp_request(&config, request_json, None).await?;
                let (status, message, response_json) = match (post.body, post.failure) {
                    (Some(body), _) => parse_irp_action_response(post.http_success, &body),
                    (_, failure) => ("failed".to_owned(), failure, None),
                };
                sqlx::query(
                    "INSERT INTO irp_actions
                        (id, branch_id, invoice_id, action, status, request_json, response_json, error, created_at)
                     VALUES (?, ?, ?, 'cancel', ?, ?, ?, ?, ?)",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&context.branch_id)
                .bind(invoice_id)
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
                        "IRP rejected the cancellation".to_owned()
                    })))
                }
            }
            _ => Ok(Err("unsupported IRP retry".to_owned())),
        }
    }
}

type SubmissionResult = (
    String,
    Option<String>,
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
            None,
            Some("IRP returned non-JSON".to_owned()),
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
    let irn = text_any(data, &["Irn", "irn", "IRN"]);
    let ack_no = text_any(data, &["AckNo", "ack_no", "Ack_No"]);
    let ack_date = text_any(data, &["AckDt", "ack_date", "AckDate"]);
    let signed_qr = text_any(data, &["SignedQRCode", "signed_qr", "SignedQrCode"]);
    let message = text_any(&value, &["message", "info", "error"])
        .or_else(|| text_any(data, &["message", "info", "error"]));
    let status = if success && irn.is_some() {
        "submitted"
    } else {
        "failed"
    };
    (
        status.to_owned(),
        irn,
        ack_no,
        ack_date,
        signed_qr,
        message,
        Some(body.to_owned()),
    )
}

fn text_any(value: &Value, keys: &[&str]) -> Option<String> {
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
    StorageError::IrpPortal(message.to_owned())
}
