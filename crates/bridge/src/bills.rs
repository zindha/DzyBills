use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use dzybills_domain::Permission;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::{BridgeError, MAX_PAGE_BYTES, State, invalid, now, parser, routes::map_storage};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BillRequest {
    supplier_hint: Option<String>,
    invoice_no_hint: Option<String>,
    /// Stable phone-generated identity so a retried upload is not duplicated.
    client_upload_id: Option<String>,
    pages: Vec<Page>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    image_b64: String,
    mime: String,
    ocr_text: String,
    blocks: Vec<Block>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Block {
    text: String,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

struct ValidPage {
    image: Vec<u8>,
    text: String,
    blocks: String,
}

impl State {
    pub(crate) async fn upload_bill(
        &self,
        device: &str,
        request: BillRequest,
    ) -> Result<Value, BridgeError> {
        self.authorize_actor(Some(Permission::Purchase)).await?;
        // Validate all pages before writing any files or queue records.
        let supplier = hint(request.supplier_hint)?;
        let invoice = hint(request.invoice_no_hint)?;
        let client_upload_id = client_id(request.client_upload_id)?;
        if let Some(client_id) = client_upload_id.as_deref() {
            if let Some(existing) = self
                .database
                .mobile_bill_upload_by_client_id(device, client_id, &self.actor)
                .await
                .map_err(map_storage)?
            {
                // A retry returns the original evidence; never store a duplicate.
                return Ok(json!({"upload_id":existing.id,"status":existing.status}));
            }
        }
        let pages = tokio::task::spawn_blocking(move || validate_pages(request.pages)).await??;
        let texts: Vec<_> = pages.iter().map(|p| p.text.as_str()).collect();
        let lines = parser::parse_lines(self, &texts).await?;
        let id = Uuid::new_v4().to_string();
        let directory = safe_upload_dir(&self.root, &id)?;
        // create_dir (not create_dir_all) and create_new never follow a preexisting upload path.
        tokio::fs::create_dir(&directory).await?;
        let saved = self
            .save_upload(
                device,
                &id,
                &directory,
                &pages,
                &lines,
                supplier.as_deref(),
                invoice.as_deref(),
                client_upload_id.as_deref(),
            )
            .await;
        if let Err(error) = saved {
            if tokio::fs::remove_dir_all(&directory).await.is_err() {
                eprintln!("mobile bridge could not clean an incomplete upload directory");
            }
            return Err(error);
        }
        Ok(json!({"upload_id":id,"status":"needs_review"}))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "upload persistence carries its validated evidence and hints together"
    )]
    async fn save_upload(
        &self,
        device: &str,
        id: &str,
        directory: &Path,
        pages: &[ValidPage],
        lines: &[dzybills_storage::MobileBillDraftLine],
        supplier: Option<&str>,
        invoice: Option<&str>,
        client_upload_id: Option<&str>,
    ) -> Result<(), BridgeError> {
        for (index, page) in pages.iter().enumerate() {
            let path = directory.join(format!("page-{}.jpg", index + 1));
            let mut file = tokio::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .await?;
            file.write_all(&page.image).await?;
            file.sync_all().await?;
        }
        let c = &self.scope;
        let time = now()?;
        let mut tx = self.database.pool().begin().await?;
        sqlx::query("INSERT INTO mobile_bill_uploads(id,tenant_id,branch_id,terminal_id,device_id,supplier_hint,invoice_hint,client_upload_id,message,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(device).bind(supplier).bind(invoice).bind(client_upload_id).bind("Review supplier, invoice, medicine mapping, units, prices, batches, expiry and tax on the desktop").bind(time).bind(time).execute(&mut *tx).await?;
        for (index, page) in pages.iter().enumerate() {
            let number =
                i64::try_from(index + 1).map_err(|_| BridgeError::TooLarge("too many pages"))?;
            sqlx::query("INSERT INTO mobile_bill_pages(upload_id,tenant_id,branch_id,terminal_id,page_no,image_path,mime,ocr_text,blocks_json) VALUES(?,?,?,?,?,?,'image/jpeg',?,?)")
                .bind(id).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(number).bind(directory.join(format!("page-{number}.jpg")).to_string_lossy().as_ref()).bind(&page.text).bind(&page.blocks).execute(&mut *tx).await?;
        }
        for line in lines {
            sqlx::query("INSERT INTO mobile_bill_draft_lines(id,tenant_id,branch_id,terminal_id,upload_id,line_no,raw_text,medicine_id,name,qty,free_units,discount_bp,pack_units,qty_basis,gst_rate_percent,tax_basis,unit_cost_paise,mrp_paise,batch_number,expiry_date,confidence,needs_review) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
                .bind(&line.id).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(id).bind(line.line_no).bind(&line.raw_text).bind(&line.medicine_id).bind(&line.name).bind(line.qty).bind(line.free_units).bind(line.discount_bp).bind(line.pack_units).bind(&line.qty_basis).bind(line.gst_rate_percent).bind(&line.tax_basis).bind(line.unit_cost_paise).bind(line.mrp_paise).bind(&line.batch_number).bind(&line.expiry_date).bind(line.confidence).bind(line.needs_review).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn bill_status(&self, device: &str, id: &str) -> Result<Value, BridgeError> {
        self.authorize_actor(Some(Permission::Purchase)).await?;
        safe_upload_dir(&self.root, id)?;
        let bill = self
            .database
            .mobile_bill_upload(id, &self.actor)
            .await
            .map_err(map_storage)?
            .filter(|b| b.device_id == device)
            .ok_or_else(|| invalid("upload is not available for this device"))?;
        Ok(
            json!({"upload_id":bill.id,"status":bill.status,"message":bill.message,"draft_lines":bill.draft_lines}),
        )
    }
}

fn client_id(value: Option<String>) -> Result<Option<String>, BridgeError> {
    match value {
        Some(text)
            if text.len() > 128
                || !text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) =>
        {
            Err(invalid(
                "client upload ID must be 1-128 ASCII letters, digits, hyphens or underscores",
            ))
        }
        Some(text) if text.is_empty() => Err(invalid("client upload ID must not be empty")),
        Some(text) => Ok(Some(text)),
        None => Ok(None),
    }
}

fn hint(value: Option<String>) -> Result<Option<String>, BridgeError> {
    match value {
        Some(text) if text.chars().count() > 200 || text.contains(char::is_control) => Err(
            invalid("bill hints must be at most 200 characters without control characters"),
        ),
        Some(text) if !text.trim().is_empty() => Ok(Some(text.trim().to_owned())),
        _ => Ok(None),
    }
}

fn validate_pages(pages: Vec<Page>) -> Result<Vec<ValidPage>, BridgeError> {
    if pages.is_empty() {
        return Err(invalid("include at least one JPEG page"));
    }
    if pages.len() > 5 {
        return Err(BridgeError::TooLarge(
            "a bill may contain at most five pages",
        ));
    }
    let mut valid = Vec::with_capacity(pages.len());
    for page in pages {
        if page.mime != "image/jpeg" {
            return Err(invalid("only image/jpeg pages are accepted"));
        }
        if page.image_b64.len() > MAX_PAGE_BYTES.div_ceil(3) * 4 {
            return Err(BridgeError::TooLarge(
                "each decoded JPEG must be at most 750 KiB",
            ));
        }
        let bytes = STANDARD
            .decode(&page.image_b64)
            .map_err(|_| invalid("page image must be valid standard base64 without whitespace"))?;
        if bytes.len() > MAX_PAGE_BYTES {
            return Err(BridgeError::TooLarge(
                "each decoded JPEG must be at most 750 KiB",
            ));
        }
        if !bytes.starts_with(&[0xff, 0xd8, 0xff]) || !bytes.ends_with(&[0xff, 0xd9]) {
            return Err(invalid("page image must be a complete JPEG"));
        }
        let mut limits = image::io::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(32 * 1024 * 1024);
        let mut reader =
            image::io::Reader::with_format(Cursor::new(&bytes), image::ImageFormat::Jpeg);
        reader.limits(limits);
        let image = reader.decode().map_err(|_| {
            invalid("page JPEG is corrupt or exceeds 4096 pixels/32 MiB decoded memory")
        })?;
        let width = i64::from(image.width());
        let height = i64::from(image.height());
        if page.ocr_text.len() > 64 * 1024 || page.blocks.len() > 1000 {
            return Err(BridgeError::TooLarge(
                "page OCR exceeds 64 KiB or 1000 blocks",
            ));
        }
        for block in &page.blocks {
            if block.text.len() > 4096
                || block.x < 0
                || block.y < 0
                || block.w < 0
                || block.h < 0
                || block
                    .x
                    .checked_add(block.w)
                    .is_none_or(|right| right > width)
                || block
                    .y
                    .checked_add(block.h)
                    .is_none_or(|bottom| bottom > height)
            {
                return Err(invalid(
                    "OCR blocks must have bounded text and rectangles within the JPEG",
                ));
            }
        }
        let blocks = serde_json::to_string(&page.blocks).map_err(|_| BridgeError::BadRequest)?;
        valid.push(ValidPage {
            image: bytes,
            text: page.ocr_text,
            blocks,
        });
    }
    Ok(valid)
}

fn safe_upload_dir(root: &Path, id: &str) -> Result<PathBuf, BridgeError> {
    let uuid = Uuid::parse_str(id).map_err(|_| invalid("upload ID must be a canonical UUID"))?;
    if uuid.to_string() != id {
        return Err(invalid("upload ID must be a canonical UUID"));
    }
    Ok(root.join(id))
}

#[cfg(test)]
mod tests {
    use super::safe_upload_dir;
    use std::path::Path;
    #[test]
    fn upload_paths_accept_only_canonical_uuid_components() {
        let root = Path::new("bills");
        for bad in [
            "../outside",
            "..\\outside",
            "C:\\outside",
            "%2e%2e%2f",
            "00000000000000000000000000000000",
            "00000000-0000-0000-0000-000000000000/extra",
        ] {
            assert!(safe_upload_dir(root, bad).is_err());
        }
        assert_eq!(
            safe_upload_dir(root, "00000000-0000-0000-0000-000000000000")
                .unwrap()
                .parent(),
            Some(root)
        );
    }
}
