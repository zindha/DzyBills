//! Medicine masters, batches, and the stock movement ledger.

use std::collections::HashMap;

use dzybills_domain::{
    BusinessDate, InventoryError, MedicineDraft, Money, Permission, StockAuditDraft, StockLot,
    StockMovementKind, StockReceipt, allocate_fefo, validate_medicine_location,
};
use sqlx::{Row, Sqlite, sqlite::SqliteRow};
use uuid::Uuid;

use super::sync::enqueue_sync_event;
use super::{BranchContext, Database, StorageError, current_timestamp};

const MEDICINE_COLUMNS: &str = "m.id, m.name, m.generic_name, m.manufacturer, m.strength,
    m.dosage_form, m.schedule, m.hsn_code, m.gst_rate, m.units_per_strip, m.strips_per_box,
    m.reorder_level_units, m.rack, m.bin, m.ptr_per_unit_paise,
    (SELECT COALESCE(SUM(b.units_on_hand), 0) FROM batches b WHERE b.medicine_id = m.id)
        AS units_on_hand,
    (SELECT MIN(b.expiry_date) FROM batches b
        WHERE b.medicine_id = m.id AND b.units_on_hand > 0) AS nearest_expiry,
    (SELECT b.mrp_per_unit_paise FROM batches b
        WHERE b.medicine_id = m.id AND b.units_on_hand > 0
        ORDER BY b.expiry_date, b.received_on, b.id LIMIT 1) AS nearest_mrp";

/// A medicine master row ready for the inventory screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicineRecord {
    /// The medicine identity.
    pub id: String,
    /// The brand or label name.
    pub name: String,
    /// The generic or salt name.
    pub generic_name: Option<String>,
    /// The manufacturer shown on the pack.
    pub manufacturer: Option<String>,
    /// The strength such as `500 mg`.
    pub strength: Option<String>,
    /// The dosage form such as `Tablet`.
    pub dosage_form: String,
    /// The stable drug schedule code.
    pub schedule_code: String,
    /// The GST HSN classification.
    pub hsn_code: String,
    /// The GST slab in percent.
    pub gst_rate_percent: i64,
    /// Units in one strip.
    pub units_per_strip: i64,
    /// Strips in one full box.
    pub strips_per_box: i64,
    /// The stock level that triggers replenishment.
    pub reorder_level_units: i64,
    /// The optional rack label.
    pub rack: Option<String>,
    /// The optional bin label.
    pub bin: Option<String>,
    /// The optional GST-inclusive wholesale PTR per dispensing unit.
    pub ptr_per_unit: Option<Money>,
    /// The registered barcodes.
    pub barcodes: Vec<String>,
    /// Total units on hand across all batches.
    pub units_on_hand: i64,
    /// The earliest expiry among batches still on hand.
    pub nearest_expiry: Option<String>,
    /// The MRP of the earliest-expiry batch still on hand.
    pub nearest_mrp: Option<Money>,
}

/// One stored MRP observation for a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MrpHistoryRecord {
    /// The batch identity.
    pub batch_id: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The MRP per dispensing unit at that time.
    pub mrp_per_unit: Money,
    /// The source that set the MRP (`receipt`, `purchase`, or `transfer_in`).
    pub source: String,
    /// The document reference, such as an invoice or transfer number.
    pub reference: Option<String>,
    /// The observation timestamp in Unix seconds.
    pub created_at: i64,
}

/// The outcome of assigning a scanned barcode to a medicine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarcodeRegistration {
    /// The medicine the barcode now resolves to.
    pub medicine_id: String,
    /// The registered barcode, trimmed with leading zeros kept.
    pub barcode: String,
    /// Whether the barcode was already assigned to this medicine.
    pub already_registered: bool,
}

/// One on-hand batch found by its printed batch number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchCandidate {
    /// The medicine identity.
    pub medicine_id: String,
    /// The brand or label name.
    pub medicine_name: String,
    /// The generic or salt name.
    pub generic_name: Option<String>,
    /// The manufacturer shown on the pack.
    pub manufacturer: Option<String>,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The batch expiry in `YYYY-MM-DD` form.
    pub expiry_date: String,
    /// Units on hand in this batch.
    pub units_on_hand: i64,
    /// The batch MRP per dispensing unit.
    pub mrp_per_unit: Money,
    /// The medicine's registered barcodes.
    pub barcodes: Vec<String>,
    /// Units in one strip.
    pub units_per_strip: i64,
    /// Strips in one full box.
    pub strips_per_box: i64,
}

/// The batch that received a stock delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedStock {
    /// The batch identity.
    pub batch_id: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// Units on hand in that batch after the receipt.
    pub units_on_hand: i64,
}

/// The batch that was returned to the supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnedStock {
    /// The batch identity.
    pub batch_id: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// Units on hand in that batch after the return.
    pub units_on_hand: i64,
}

/// A recorded physical stock audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockAuditRecord {
    /// The audit identity.
    pub id: String,
    /// The audit date in `YYYY-MM-DD` form.
    pub audit_date: String,
    /// Optional notes about the audit.
    pub notes: Option<String>,
    /// The number of batches counted.
    pub line_count: i64,
    /// The net unit variance across the counted batches.
    pub total_variance: i64,
    /// The audit timestamp in Unix seconds.
    pub created_at: i64,
}

/// One batch line consumed by a dispensing request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispensedLine {
    /// The batch identity.
    pub batch_id: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The batch expiry in `YYYY-MM-DD` form.
    pub expiry: String,
    /// Units taken from the batch.
    pub units: i64,
    /// The landed cost of one unit in the batch.
    pub cost_per_unit: Money,
}

/// One row of the stock movement ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockMovementRecord {
    /// The movement identity.
    pub id: String,
    /// The stable movement kind code.
    pub kind_code: String,
    /// Units added (positive) or removed (negative).
    pub units_delta: i64,
    /// Units on hand in the batch after the movement.
    pub units_after: i64,
    /// The free-text reference such as a batch number.
    pub reference: Option<String>,
    /// The movement timestamp in Unix seconds.
    pub occurred_at: i64,
    /// The manufacturer's batch number when the movement touched a batch.
    pub batch_number: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Movement<'a> {
    pub(crate) medicine_id: &'a str,
    pub(crate) batch_id: &'a str,
    pub(crate) kind: StockMovementKind,
    pub(crate) units_delta: i64,
    pub(crate) units_after: i64,
    pub(crate) reference: Option<&'a str>,
    pub(crate) actor_user_id: Option<&'a str>,
}

impl Database {
    /// Adds a medicine master record and its optional barcode.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::NotConfigured`] before the
    /// pharmacy setup finishes, [`StorageError::DuplicateBarcode`] when the
    /// barcode belongs to another medicine, or a database error.
    pub async fn create_medicine(&self, draft: &MedicineDraft) -> Result<String, StorageError> {
        self.create_medicine_with_location(draft, None, None).await
    }

    /// Adds a medicine master with an optional rack and bin.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_medicine`] plus a location
    /// validation error.
    pub async fn create_medicine_with_location(
        &self,
        draft: &MedicineDraft,
        rack: Option<&str>,
        bin: Option<&str>,
    ) -> Result<String, StorageError> {
        self.create_medicine_with_terms(draft, rack, bin, None)
            .await
    }

    /// Adds a medicine master with optional rack, bin and wholesale PTR.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_medicine`] plus a location or
    /// non-negative PTR error.
    pub async fn create_medicine_with_terms(
        &self,
        draft: &MedicineDraft,
        rack: Option<&str>,
        bin: Option<&str>,
        ptr_per_unit: Option<Money>,
    ) -> Result<String, StorageError> {
        draft.validate()?;
        validate_medicine_location(rack, bin)?;
        if ptr_per_unit.is_some_and(|value| value.paise() < 0) {
            return Err(InventoryError::InvalidAmount.into());
        }
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let medicine_id = insert_medicine_row(
            &mut transaction,
            &context,
            draft,
            rack,
            bin,
            ptr_per_unit,
            now,
        )
        .await?;
        record_audit(
            &mut *transaction,
            &context,
            "MEDICINE_CREATED",
            "medicine",
            &medicine_id,
            &format!(r#"{{"medicine_id":"{medicine_id}"}}"#),
            None,
            now,
        )
        .await?;
        let payload = medicine_sync_payload(
            &medicine_id,
            draft,
            rack,
            bin,
            ptr_per_unit,
            &draft_barcodes(draft),
            now,
        );
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "medicine",
            &medicine_id,
            "create",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(medicine_id)
    }

    /// Imports medicine masters atomically from parsed CSV rows.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::DuplicateBarcode`] for a
    /// repeated barcode in the file or database, or a database error.
    pub async fn import_medicines(&self, drafts: &[MedicineDraft]) -> Result<usize, StorageError> {
        if drafts.is_empty() {
            return Ok(0);
        }
        for draft in drafts {
            draft.validate()?;
        }

        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        for draft in drafts {
            let medicine_id =
                insert_medicine_row(&mut transaction, &context, draft, None, None, None, now)
                    .await?;
            let payload = medicine_sync_payload(
                &medicine_id,
                draft,
                None,
                None,
                None,
                &draft_barcodes(draft),
                now,
            );
            super::sync::enqueue_sync_event(
                &mut transaction,
                &context,
                "medicine",
                &medicine_id,
                "create",
                &payload,
                now,
            )
            .await?;
        }
        record_audit(
            &mut *transaction,
            &context,
            "MEDICINES_IMPORTED",
            "medicine",
            "import",
            &format!(r#"{{"count":{}}}"#, drafts.len()),
            None,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(drafts.len())
    }

    /// Loads the active medicine masters with their stock position.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the catalog cannot be read.
    pub async fn medicines(&self) -> Result<Vec<MedicineRecord>, StorageError> {
        let context = self.branch_context().await?;
        let barcodes = self.barcodes(&context.branch_id).await?;
        let sql = format!(
            "SELECT {MEDICINE_COLUMNS} FROM medicines m
             WHERE m.branch_id = ? AND m.is_active = 1
             ORDER BY m.name, m.strength"
        );
        let rows = sqlx::query(&sql)
            .bind(&context.branch_id)
            .fetch_all(&self.pool)
            .await?;

        rows.iter()
            .map(|row| medicine_record(row, &barcodes))
            .collect()
    }

    /// Searches active medicines by exact barcode, name prefix, then name text.
    ///
    /// Search is scoped to the active branch and requires billing or inventory
    /// permission for an explicit actor. Barcode text is compared literally, so
    /// leading zeroes are preserved. Results are capped at 30 rows.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor without billing or
    /// inventory access, or a database error when the search cannot run.
    pub async fn search_medicines(
        &self,
        query: &str,
        limit: u32,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<MedicineRecord>, StorageError> {
        self.require_bill_or_inventory(actor_user_id).await?;
        let query = query.trim();
        let limit =
            usize::try_from(limit.min(30)).map_err(|_| StorageError::InventoryInconsistent)?;
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let context = self.branch_context().await?;
        let escaped = escape_like(query);
        let sql = format!(
            "SELECT {MEDICINE_COLUMNS} FROM medicines m
             WHERE m.branch_id = ?1 AND m.is_active = 1
               AND (EXISTS (SELECT 1 FROM medicine_barcodes bc
                    WHERE bc.branch_id = ?1 AND bc.medicine_id = m.id AND bc.barcode = ?2)
                 OR m.name LIKE ?4 ESCAPE '\\' COLLATE NOCASE)
             ORDER BY CASE
                WHEN EXISTS (SELECT 1 FROM medicine_barcodes bc
                    WHERE bc.branch_id = ?1 AND bc.medicine_id = m.id AND bc.barcode = ?2)
                    THEN 0
                WHEN m.name LIKE ?3 ESCAPE '\\' COLLATE NOCASE THEN 1
                ELSE 2 END,
                m.name COLLATE NOCASE, m.strength, m.id
             LIMIT ?5"
        );
        let rows = sqlx::query(&sql)
            .bind(&context.branch_id)
            .bind(query)
            .bind(format!("{escaped}%"))
            .bind(format!("%{escaped}%"))
            .bind(i64::try_from(limit).map_err(|_| StorageError::InventoryInconsistent)?)
            .fetch_all(&self.pool)
            .await?;
        let barcodes = self.barcodes(&context.branch_id).await?;

        rows.iter()
            .map(|row| medicine_record(row, &barcodes))
            .collect()
    }

    /// Finds the medicine assigned to a scannable barcode.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the lookup cannot run.
    pub async fn medicine_by_barcode(
        &self,
        barcode: &str,
    ) -> Result<Option<MedicineRecord>, StorageError> {
        let barcode = barcode.trim();
        if barcode.is_empty() {
            return Ok(None);
        }

        let context = self.branch_context().await?;
        let sql = format!(
            "SELECT {MEDICINE_COLUMNS} FROM medicines m
             JOIN medicine_barcodes bc ON bc.medicine_id = m.id
             WHERE bc.branch_id = ? AND bc.barcode = ? AND m.is_active = 1
             LIMIT 1"
        );
        let row = sqlx::query(&sql)
            .bind(&context.branch_id)
            .bind(barcode)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };

        let barcodes = self.barcodes(&context.branch_id).await?;
        Ok(Some(medicine_record(&row, &barcodes)?))
    }

    /// Assigns a scanned barcode to an existing active medicine.
    ///
    /// This is the unknown-barcode path used when a phone scan matches no
    /// medicine: the operator picks the intended branch master, then the
    /// scanned text becomes one of its registered barcodes. Re-registering
    /// the same pair is idempotent; a barcode owned by another medicine is
    /// [`StorageError::DuplicateBarcode`]. Requires `ManageInventory`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without inventory permission,
    /// [`StorageError::Inventory`] with [`InventoryError::InvalidBarcode`] for
    /// a malformed barcode, [`StorageError::MedicineNotFound`] for an unknown
    /// or inactive medicine, or a database error.
    pub async fn register_barcode(
        &self,
        medicine_id: &str,
        barcode: &str,
        actor_user_id: Option<&str>,
    ) -> Result<BarcodeRegistration, StorageError> {
        self.require_permission(actor_user_id, Permission::ManageInventory)
            .await?;
        let barcode = barcode.trim();
        if !(6..=20).contains(&barcode.len())
            || !barcode.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(InventoryError::InvalidBarcode.into());
        }
        let context = self.branch_context().await?;
        self.ensure_medicine(&context, medicine_id).await?;

        let mut transaction = self.pool.begin().await?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT medicine_id FROM medicine_barcodes
             WHERE branch_id = ? AND barcode = ?",
        )
        .bind(&context.branch_id)
        .bind(barcode)
        .fetch_optional(&mut *transaction)
        .await?;
        if let Some(owner) = existing {
            if owner == medicine_id {
                return Ok(BarcodeRegistration {
                    medicine_id: medicine_id.to_owned(),
                    barcode: barcode.to_owned(),
                    already_registered: true,
                });
            }
            return Err(StorageError::DuplicateBarcode(barcode.to_owned()));
        }

        let now = current_timestamp()?;
        sqlx::query(
            "INSERT INTO medicine_barcodes (branch_id, barcode, medicine_id, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(&context.branch_id)
        .bind(barcode)
        .bind(medicine_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        record_audit(
            &mut *transaction,
            &context,
            "BARCODE_REGISTERED",
            "medicine",
            medicine_id,
            &format!(r#"{{"medicine_id":"{medicine_id}","barcode":"{barcode}"}}"#),
            None,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(BarcodeRegistration {
            medicine_id: medicine_id.to_owned(),
            barcode: barcode.to_owned(),
            already_registered: false,
        })
    }

    /// Finds on-hand batches by their printed batch number.
    ///
    /// Batch numbers are manufacturer-scoped, so the same text can resolve to
    /// several medicines or lots; callers must let the operator choose.
    /// Expired and empty lots are excluded. An empty batch number returns no
    /// candidates. Requires `Bill` or `ManageInventory` for an explicit actor.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for an actor without billing or
    /// inventory access, or a database error when the lookup cannot run.
    pub async fn medicines_by_batch_number(
        &self,
        batch_number: &str,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<BatchCandidate>, StorageError> {
        self.require_bill_or_inventory(actor_user_id).await?;
        let batch_number = batch_number.trim();
        if batch_number.is_empty() {
            return Ok(Vec::new());
        }
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT m.id AS medicine_id, m.name AS medicine_name,
                    m.generic_name, m.manufacturer,
                    m.units_per_strip, m.strips_per_box,
                    b.batch_number, b.expiry_date, b.units_on_hand,
                    b.mrp_per_unit_paise
             FROM batches b
             JOIN medicines m ON m.id = b.medicine_id
             WHERE b.branch_id = ? AND b.batch_number = ?
               AND b.units_on_hand > 0
               AND b.expiry_date >= date('now', 'localtime')
               AND m.is_active = 1
             ORDER BY b.expiry_date, m.name, b.id
             LIMIT 25",
        )
        .bind(&context.branch_id)
        .bind(batch_number)
        .fetch_all(&self.pool)
        .await?;
        let barcodes = self.barcodes(&context.branch_id).await?;

        rows.iter()
            .map(|row| {
                let medicine_id: String = row.try_get("medicine_id")?;
                Ok(BatchCandidate {
                    medicine_id: medicine_id.clone(),
                    medicine_name: row.try_get("medicine_name")?,
                    generic_name: row.try_get("generic_name")?,
                    manufacturer: row.try_get("manufacturer")?,
                    batch_number: row.try_get("batch_number")?,
                    expiry_date: row.try_get("expiry_date")?,
                    units_on_hand: row.try_get("units_on_hand")?,
                    mrp_per_unit: Money::from_paise(row.try_get("mrp_per_unit_paise")?),
                    units_per_strip: row.try_get("units_per_strip")?,
                    strips_per_box: row.try_get("strips_per_box")?,
                    barcodes: barcodes.get(&medicine_id).cloned().unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Receives a batch into stock and records the purchase movement.
    ///
    /// A second receipt of the same batch number and expiry tops up the existing
    /// lot and adopts the latest unit cost.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::MedicineNotFound`] for an
    /// unknown medicine, [`StorageError::NotConfigured`] before onboarding, or a
    /// database error.
    pub async fn receive_stock(
        &self,
        medicine_id: &str,
        receipt: &StockReceipt,
        actor_user_id: Option<&str>,
    ) -> Result<ReceivedStock, StorageError> {
        let context = self.branch_context().await?;
        let today = self.today().await?;
        receipt.validate_for(today)?;
        self.ensure_medicine(&context, medicine_id).await?;

        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let received = upsert_received_batch(
            &mut transaction,
            &context,
            medicine_id,
            receipt,
            today,
            "receipt",
            Some(receipt.batch_number.trim()),
            actor_user_id,
            now,
        )
        .await?;

        insert_movement(
            &mut transaction,
            &context,
            &Movement {
                medicine_id,
                batch_id: &received.batch_id,
                kind: StockMovementKind::Purchase,
                units_delta: receipt.units,
                units_after: received.units_on_hand,
                reference: Some(&received.batch_number),
                actor_user_id,
            },
            now,
        )
        .await?;
        record_audit(
            &mut *transaction,
            &context,
            "STOCK_RECEIVED",
            "medicine",
            medicine_id,
            &format!(
                r#"{{"batch_id":"{}","units":{}}}"#,
                received.batch_id, receipt.units
            ),
            actor_user_id,
            now,
        )
        .await?;
        let receipt_payload = serde_json::json!({
            "medicine_id": medicine_id,
            "batch_id": received.batch_id,
            "batch_number": received.batch_number,
            "expiry": receipt.expiry.to_iso(),
            "received_on": today.to_iso(),
            "units": receipt.units,
            "unit_cost_paise": receipt.cost_per_unit.paise(),
            "mrp_paise": receipt.mrp_per_unit.paise(),
            "units_on_hand": received.units_on_hand,
            "reference": received.batch_number,
            "created_at": now,
        })
        .to_string();
        let receipt_event_id = Uuid::new_v4().to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "stock_receipt",
            &receipt_event_id,
            "create",
            &receipt_payload,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(received)
    }

    /// Allocates and removes stock for a dispensing request using `FEFO`.
    ///
    /// Expired batches are never dispensed. Each touched batch gets a sale
    /// movement in the ledger.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::MedicineNotFound`] for an
    /// unknown medicine, [`StorageError::InsufficientStock`] when non-expired
    /// batches cannot cover the request, or a database error.
    pub async fn dispense_stock(
        &self,
        medicine_id: &str,
        units: i64,
        reference: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<DispensedLine>, StorageError> {
        if units <= 0 {
            return Err(InventoryError::NonPositiveQuantity.into());
        }

        let context = self.branch_context().await?;
        let today = self.today().await?;
        self.ensure_medicine(&context, medicine_id).await?;

        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let rows = sqlx::query(
            "SELECT id, batch_number, expiry_date, received_on, units_on_hand,
                    cost_per_unit_paise
             FROM batches
             WHERE medicine_id = ? AND branch_id = ? AND units_on_hand > 0
             ORDER BY expiry_date, received_on, id",
        )
        .bind(medicine_id)
        .bind(&context.branch_id)
        .fetch_all(&mut *transaction)
        .await?;

        let mut lots = Vec::with_capacity(rows.len());
        let mut batch_info = HashMap::with_capacity(rows.len());
        for row in rows {
            let lot_id: String = row.try_get("id")?;
            let batch_number: String = row.try_get("batch_number")?;
            let expiry_text: String = row.try_get("expiry_date")?;
            let received_on: String = row.try_get("received_on")?;
            batch_info.insert(lot_id.clone(), (batch_number, expiry_text.clone()));
            lots.push(StockLot {
                lot_id,
                expiry: BusinessDate::parse(&expiry_text)?,
                received_on: BusinessDate::parse(&received_on)?,
                units_available: row.try_get("units_on_hand")?,
                cost_per_unit: Money::from_paise(row.try_get("cost_per_unit_paise")?),
            });
        }

        let allocations = allocate_fefo(&lots, units, today)?;
        let mut dispensed = Vec::with_capacity(allocations.len());
        for allocation in allocations {
            let lot = lots
                .iter()
                .find(|lot| lot.lot_id == allocation.lot_id)
                .ok_or(StorageError::InventoryInconsistent)?;
            let units_after = lot
                .units_available
                .checked_sub(allocation.units)
                .ok_or(StorageError::InventoryInconsistent)?;

            sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
                .bind(units_after)
                .bind(now)
                .bind(&allocation.lot_id)
                .execute(&mut *transaction)
                .await?;
            insert_movement(
                &mut transaction,
                &context,
                &Movement {
                    medicine_id,
                    batch_id: &allocation.lot_id,
                    kind: StockMovementKind::Sale,
                    units_delta: -allocation.units,
                    units_after,
                    reference,
                    actor_user_id,
                },
                now,
            )
            .await?;

            let (batch_number, expiry) = batch_info
                .get(&allocation.lot_id)
                .ok_or(StorageError::InventoryInconsistent)?;
            dispensed.push(DispensedLine {
                batch_id: allocation.lot_id,
                batch_number: batch_number.clone(),
                expiry: expiry.clone(),
                units: allocation.units,
                cost_per_unit: allocation.cost_per_unit,
            });
        }

        record_audit(
            &mut *transaction,
            &context,
            "STOCK_DISPENSED",
            "medicine",
            medicine_id,
            &format!(r#"{{"units":{units}}}"#),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(dispensed)
    }

    /// Returns units of one batch to the supplier and records the movement.
    ///
    /// The earliest-expiry batch with the requested batch number is used.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::BatchNotFound`] for an unknown or empty batch,
    /// [`StorageError::Inventory`] when the batch has too few units, or a
    /// database error.
    pub async fn return_to_supplier(
        &self,
        medicine_id: &str,
        batch_number: &str,
        units: i64,
        reason: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<ReturnedStock, StorageError> {
        if units <= 0 {
            return Err(InventoryError::NonPositiveQuantity.into());
        }

        let context = self.branch_context().await?;
        self.ensure_medicine(&context, medicine_id).await?;
        let now = current_timestamp()?;
        let batch_number = batch_number.trim();
        let mut transaction = self.pool.begin().await?;

        let row = sqlx::query(
            "SELECT id, units_on_hand FROM batches
             WHERE medicine_id = ? AND branch_id = ? AND batch_number = ?
               AND units_on_hand > 0
             ORDER BY expiry_date, received_on, id
             LIMIT 1",
        )
        .bind(medicine_id)
        .bind(&context.branch_id)
        .bind(batch_number)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(row) = row else {
            return Err(StorageError::BatchNotFound);
        };
        let batch_id: String = row.try_get("id")?;
        let on_hand: i64 = row.try_get("units_on_hand")?;
        let units_on_hand = on_hand
            .checked_sub(units)
            .filter(|remaining| *remaining >= 0)
            .ok_or(InventoryError::InsufficientStock {
                requested: units,
                available: on_hand,
            })?;

        sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
            .bind(units_on_hand)
            .bind(now)
            .bind(&batch_id)
            .execute(&mut *transaction)
            .await?;
        insert_movement(
            &mut transaction,
            &context,
            &Movement {
                medicine_id,
                batch_id: &batch_id,
                kind: StockMovementKind::PurchaseReturn,
                units_delta: -units,
                units_after: units_on_hand,
                reference: reason,
                actor_user_id,
            },
            now,
        )
        .await?;
        record_audit(
            &mut *transaction,
            &context,
            "STOCK_RETURNED_TO_SUPPLIER",
            "medicine",
            medicine_id,
            &format!(r#"{{"batch_id":"{batch_id}","units":{units}}}"#),
            actor_user_id,
            now,
        )
        .await?;
        let sync_payload = serde_json::json!({
            "medicine_id": medicine_id,
            "batch_id": batch_id,
            "batch_number": batch_number,
            "units": units,
            "units_on_hand": units_on_hand,
            "reason": reason.map(str::trim).filter(|value| !value.is_empty()),
            "created_at": now,
        })
        .to_string();
        enqueue_sync_event(
            &mut transaction,
            &context,
            "supplier_return",
            &Uuid::new_v4().to_string(),
            "update",
            &sync_payload,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(ReturnedStock {
            batch_id,
            batch_number: batch_number.to_owned(),
            units_on_hand,
        })
    }

    /// Records a physical stock audit and adjusts batch stock to the counts.
    ///
    /// Each variance becomes an adjustment movement; a zero variance still
    /// records the count without a movement.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::BatchNotFound`] for an unknown
    /// batch, or a database error.
    #[expect(
        clippy::too_many_lines,
        reason = "an audit is one atomic transaction with ordered stock writes"
    )]
    pub async fn create_stock_audit(
        &self,
        draft: &StockAuditDraft,
        actor_user_id: Option<&str>,
    ) -> Result<StockAuditRecord, StorageError> {
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let audit_id = Uuid::new_v4().to_string();
        let reference = format!("Stock audit {}", draft.date.to_iso());
        let mut transaction = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO stock_audits
                (id, tenant_id, branch_id, audit_date, notes, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&audit_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.date.to_iso())
        .bind(optional_trimmed(draft.notes.as_deref()))
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        let mut total_variance = 0_i64;
        let mut sync_lines = Vec::with_capacity(draft.lines.len());
        for line in &draft.lines {
            let row = sqlx::query(
                "SELECT id, units_on_hand FROM batches
                 WHERE medicine_id = ? AND branch_id = ? AND batch_number = ?
                 ORDER BY expiry_date, received_on, id
                 LIMIT 1",
            )
            .bind(line.medicine_id.trim())
            .bind(&context.branch_id)
            .bind(line.batch_number.trim())
            .fetch_optional(&mut *transaction)
            .await?;
            let Some(row) = row else {
                return Err(StorageError::BatchNotFound);
            };
            let batch_id: String = row.try_get("id")?;
            let system_units: i64 = row.try_get("units_on_hand")?;
            let variance = line
                .counted_units
                .checked_sub(system_units)
                .ok_or(StorageError::InventoryInconsistent)?;
            total_variance = total_variance.saturating_add(variance);
            sync_lines.push(serde_json::json!({
                "medicine_id": line.medicine_id.trim(),
                "batch_id": batch_id,
                "batch_number": line.batch_number.trim(),
                "system_units": system_units,
                "counted_units": line.counted_units,
                "variance": variance,
            }));

            sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
                .bind(line.counted_units)
                .bind(now)
                .bind(&batch_id)
                .execute(&mut *transaction)
                .await?;
            if variance != 0 {
                insert_movement(
                    &mut transaction,
                    &context,
                    &Movement {
                        medicine_id: line.medicine_id.trim(),
                        batch_id: &batch_id,
                        kind: if variance > 0 {
                            StockMovementKind::AdjustmentIncrease
                        } else {
                            StockMovementKind::AdjustmentDecrease
                        },
                        units_delta: variance,
                        units_after: line.counted_units,
                        reference: Some(&reference),
                        actor_user_id,
                    },
                    now,
                )
                .await?;
            }

            sqlx::query(
                "INSERT INTO stock_audit_lines
                    (id, stock_audit_id, batch_id, medicine_id, system_units,
                     counted_units, variance, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&audit_id)
            .bind(&batch_id)
            .bind(line.medicine_id.trim())
            .bind(system_units)
            .bind(line.counted_units)
            .bind(variance)
            .bind(now)
            .execute(&mut *transaction)
            .await?;
        }

        record_audit(
            &mut *transaction,
            &context,
            "STOCK_AUDITED",
            "stock_audit",
            &audit_id,
            &format!(
                r#"{{"lines":{},"variance":{total_variance}}}"#,
                draft.lines.len()
            ),
            actor_user_id,
            now,
        )
        .await?;
        let sync_payload = serde_json::json!({
            "audit_date": draft.date.to_iso(),
            "notes": optional_trimmed(draft.notes.as_deref()),
            "lines": sync_lines,
            "total_variance": total_variance,
            "created_at": now,
        })
        .to_string();
        enqueue_sync_event(
            &mut transaction,
            &context,
            "stock_audit",
            &audit_id,
            "create",
            &sync_payload,
            now,
        )
        .await?;
        transaction.commit().await?;

        let line_count =
            i64::try_from(draft.lines.len()).map_err(|_| StorageError::InventoryInconsistent)?;
        Ok(StockAuditRecord {
            id: audit_id,
            audit_date: draft.date.to_iso(),
            notes: optional_trimmed(draft.notes.as_deref()).map(str::to_owned),
            line_count,
            total_variance,
            created_at: now,
        })
    }

    /// Loads the newest stock audits.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the audits cannot be read.
    pub async fn stock_audits(&self) -> Result<Vec<StockAuditRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT a.id, a.audit_date, a.notes, a.created_at,
                    (SELECT COUNT(*) FROM stock_audit_lines l
                        WHERE l.stock_audit_id = a.id) AS line_count,
                    (SELECT COALESCE(SUM(l.variance), 0) FROM stock_audit_lines l
                        WHERE l.stock_audit_id = a.id) AS total_variance
             FROM stock_audits a
             WHERE a.branch_id = ?
             ORDER BY a.created_at DESC, a.id DESC
             LIMIT 100",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                Ok(StockAuditRecord {
                    id: row.try_get("id")?,
                    audit_date: row.try_get("audit_date")?,
                    notes: row.try_get("notes")?,
                    line_count: row.try_get("line_count")?,
                    total_variance: row.try_get("total_variance")?,
                    created_at: row.try_get("created_at")?,
                })
            })
            .collect()
    }

    /// Reads the newest stock movements for one medicine.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the ledger cannot be read.
    pub async fn stock_movements(
        &self,
        medicine_id: &str,
    ) -> Result<Vec<StockMovementRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT sm.id, sm.kind, sm.units_delta, sm.units_after, sm.reference,
                    sm.occurred_at, b.batch_number
             FROM stock_movements sm
             LEFT JOIN batches b ON b.id = sm.batch_id
             WHERE sm.medicine_id = ? AND sm.branch_id = ?
             ORDER BY sm.occurred_at DESC, sm.id DESC",
        )
        .bind(medicine_id)
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                Ok(StockMovementRecord {
                    id: row.try_get("id")?,
                    kind_code: row.try_get("kind")?,
                    units_delta: row.try_get("units_delta")?,
                    units_after: row.try_get("units_after")?,
                    reference: row.try_get("reference")?,
                    occurred_at: row.try_get("occurred_at")?,
                    batch_number: row.try_get("batch_number")?,
                })
            })
            .collect()
    }

    /// Updates the optional rack and bin labels for one medicine.
    ///
    /// # Errors
    ///
    /// Returns a location validation error, [`StorageError::MedicineNotFound`],
    /// or a database error.
    pub async fn update_medicine_location(
        &self,
        medicine_id: &str,
        rack: Option<&str>,
        bin: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        let context = self.branch_context().await?;
        let ptr: Option<i64> = sqlx::query_scalar(
            "SELECT ptr_per_unit_paise FROM medicines WHERE id = ? AND branch_id = ?",
        )
        .bind(medicine_id)
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::MedicineNotFound)?;
        self.update_medicine_terms(
            medicine_id,
            rack,
            bin,
            ptr.map(Money::from_paise),
            actor_user_id,
        )
        .await
    }

    /// Updates the rack, bin and wholesale PTR for one medicine.
    ///
    /// # Errors
    ///
    /// Returns a location/amount validation error,
    /// [`StorageError::MedicineNotFound`], or a database error.
    pub async fn update_medicine_terms(
        &self,
        medicine_id: &str,
        rack: Option<&str>,
        bin: Option<&str>,
        ptr_per_unit: Option<Money>,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        validate_medicine_location(rack, bin)?;
        if ptr_per_unit.is_some_and(|value| value.paise() < 0) {
            return Err(InventoryError::InvalidAmount.into());
        }
        let context = self.branch_context().await?;
        self.ensure_medicine(&context, medicine_id).await?;
        let existing = self
            .medicines()
            .await?
            .into_iter()
            .find(|medicine| medicine.id == medicine_id)
            .ok_or(StorageError::MedicineNotFound)?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            "UPDATE medicines SET rack = ?, bin = ?, ptr_per_unit_paise = ?, updated_at = ?
             WHERE id = ? AND branch_id = ?",
        )
        .bind(optional_trimmed(rack))
        .bind(optional_trimmed(bin))
        .bind(ptr_per_unit.map(Money::paise))
        .bind(now)
        .bind(medicine_id)
        .bind(&context.branch_id)
        .execute(&mut *transaction)
        .await?;
        record_audit(
            &mut *transaction,
            &context,
            "MEDICINE_LOCATION_CHANGED",
            "medicine",
            medicine_id,
            &format!(
                r#"{{"rack":{},"bin":{}}}"#,
                serde_json::to_string(&optional_trimmed(rack))
                    .map_err(|_| StorageError::InventoryInconsistent)?,
                serde_json::to_string(&optional_trimmed(bin))
                    .map_err(|_| StorageError::InventoryInconsistent)?
            ),
            actor_user_id,
            now,
        )
        .await?;
        let payload = serde_json::json!({
            "medicine_id": medicine_id,
            "name": existing.name,
            "generic_name": existing.generic_name,
            "manufacturer": existing.manufacturer,
            "strength": existing.strength,
            "dosage_form": existing.dosage_form,
            "schedule": existing.schedule_code,
            "hsn_code": existing.hsn_code,
            "gst_rate_percent": existing.gst_rate_percent,
            "units_per_strip": existing.units_per_strip,
            "strips_per_box": existing.strips_per_box,
            "reorder_level_units": existing.reorder_level_units,
            "rack": optional_trimmed(rack),
            "bin": optional_trimmed(bin),
            "ptr_per_unit_paise": ptr_per_unit.map(Money::paise),
            "barcodes": existing.barcodes,
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "medicine",
            medicine_id,
            "update",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Loads the newest MRP observations for one medicine.
    ///
    /// # Errors
    ///
    /// Returns a database error when the history cannot be read.
    pub async fn mrp_history(
        &self,
        medicine_id: &str,
    ) -> Result<Vec<MrpHistoryRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT h.batch_id, b.batch_number, h.mrp_per_unit_paise, h.source,
                    h.reference, h.created_at
             FROM mrp_history h
             JOIN batches b ON b.id = h.batch_id
             WHERE h.medicine_id = ? AND h.branch_id = ?
             ORDER BY h.created_at DESC, h.id DESC
             LIMIT 50",
        )
        .bind(medicine_id)
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(MrpHistoryRecord {
                    batch_id: row.try_get("batch_id")?,
                    batch_number: row.try_get("batch_number")?,
                    mrp_per_unit: Money::from_paise(row.try_get("mrp_per_unit_paise")?),
                    source: row.try_get("source")?,
                    reference: row.try_get("reference")?,
                    created_at: row.try_get("created_at")?,
                })
            })
            .collect()
    }

    async fn barcodes(
        &self,
        branch_id: &str,
    ) -> Result<HashMap<String, Vec<String>>, StorageError> {
        let rows = sqlx::query(
            "SELECT medicine_id, barcode FROM medicine_barcodes
             WHERE branch_id = ? ORDER BY barcode",
        )
        .bind(branch_id)
        .fetch_all(&self.pool)
        .await?;

        let mut barcodes: HashMap<String, Vec<String>> = HashMap::new();
        for row in rows {
            barcodes
                .entry(row.try_get("medicine_id")?)
                .or_default()
                .push(row.try_get("barcode")?);
        }
        Ok(barcodes)
    }

    async fn ensure_medicine(
        &self,
        context: &BranchContext,
        medicine_id: &str,
    ) -> Result<(), StorageError> {
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM medicines WHERE id = ? AND branch_id = ? AND is_active = 1",
        )
        .bind(medicine_id)
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?;

        if exists.is_none() {
            return Err(StorageError::MedicineNotFound);
        }
        Ok(())
    }
}

fn optional_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Creates or tops up a validated receipt inside the caller's transaction.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "stock receipt, provenance and audit identity travel together"
)]
pub(crate) async fn upsert_received_batch(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    medicine_id: &str,
    receipt: &StockReceipt,
    today: BusinessDate,
    source: &str,
    reference: Option<&str>,
    actor_user_id: Option<&str>,
    now: i64,
) -> Result<ReceivedStock, StorageError> {
    let batch_number = receipt.batch_number.trim();
    let expiry = receipt.expiry.to_iso();
    let existing = sqlx::query(
        "SELECT id, units_received, units_on_hand FROM batches
         WHERE branch_id = ? AND medicine_id = ? AND batch_number = ? AND expiry_date = ?
         LIMIT 1",
    )
    .bind(&context.branch_id)
    .bind(medicine_id)
    .bind(batch_number)
    .bind(&expiry)
    .fetch_optional(&mut **transaction)
    .await?;

    let was_existing = existing.is_some();
    let (batch_id, units_on_hand, units_received_total) = if let Some(row) = existing {
        let batch_id: String = row.try_get("id")?;
        let current: i64 = row.try_get("units_on_hand")?;
        let received: i64 = row.try_get("units_received")?;
        let units_on_hand = current
            .checked_add(receipt.units)
            .ok_or(InventoryError::QuantityOverflow)?;
        let units_received = received
            .checked_add(receipt.units)
            .ok_or(InventoryError::QuantityOverflow)?;
        sqlx::query(
            "UPDATE batches
             SET units_received = ?, units_on_hand = ?, cost_per_unit_paise = ?,
                 mrp_per_unit_paise = ?, updated_at = ? WHERE id = ?",
        )
        .bind(units_received)
        .bind(units_on_hand)
        .bind(receipt.cost_per_unit.paise())
        .bind(receipt.mrp_per_unit.paise())
        .bind(now)
        .bind(&batch_id)
        .execute(&mut **transaction)
        .await?;
        (batch_id, units_on_hand, units_received)
    } else {
        let batch_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO batches
                (id, branch_id, medicine_id, batch_number, expiry_date, received_on,
                 units_received, units_on_hand, cost_per_unit_paise, mrp_per_unit_paise,
                 created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&batch_id)
        .bind(&context.branch_id)
        .bind(medicine_id)
        .bind(batch_number)
        .bind(&expiry)
        .bind(today.to_iso())
        .bind(receipt.units)
        .bind(receipt.units)
        .bind(receipt.cost_per_unit.paise())
        .bind(receipt.mrp_per_unit.paise())
        .bind(now)
        .bind(now)
        .execute(&mut **transaction)
        .await?;
        (batch_id, receipt.units, receipt.units)
    };
    insert_mrp_history(
        transaction,
        context,
        medicine_id,
        &batch_id,
        receipt.mrp_per_unit,
        source,
        reference,
        actor_user_id,
        now,
    )
    .await?;
    let batch_payload = serde_json::json!({
        "batch_id": batch_id,
        "medicine_id": medicine_id,
        "batch_number": batch_number,
        "expiry": expiry,
        "received_on": today.to_iso(),
        "units_received": units_received_total,
        "unit_cost_paise": receipt.cost_per_unit.paise(),
        "mrp_per_unit_paise": receipt.mrp_per_unit.paise(),
        "created_at": now,
    })
    .to_string();
    super::sync::enqueue_sync_event(
        transaction,
        context,
        "batch",
        &batch_id,
        if was_existing { "update" } else { "create" },
        &batch_payload,
        now,
    )
    .await?;
    Ok(ReceivedStock {
        batch_id,
        batch_number: batch_number.to_owned(),
        units_on_hand,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "MRP observations carry stock, provenance and audit identity"
)]
async fn insert_mrp_history(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    medicine_id: &str,
    batch_id: &str,
    mrp_per_unit: Money,
    source: &str,
    reference: Option<&str>,
    actor_user_id: Option<&str>,
    now: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO mrp_history
            (id, tenant_id, branch_id, medicine_id, batch_id, mrp_per_unit_paise,
             source, reference, created_by_user_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(medicine_id)
    .bind(batch_id)
    .bind(mrp_per_unit.paise())
    .bind(source)
    .bind(reference)
    .bind(actor_user_id)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn medicine_record(
    row: &SqliteRow,
    barcodes: &HashMap<String, Vec<String>>,
) -> Result<MedicineRecord, StorageError> {
    let id: String = row.try_get("id")?;
    Ok(MedicineRecord {
        barcodes: barcodes.get(&id).cloned().unwrap_or_default(),
        id,
        name: row.try_get("name")?,
        generic_name: row.try_get("generic_name")?,
        manufacturer: row.try_get("manufacturer")?,
        strength: row.try_get("strength")?,
        dosage_form: row.try_get("dosage_form")?,
        schedule_code: row.try_get("schedule")?,
        hsn_code: row.try_get("hsn_code")?,
        gst_rate_percent: row.try_get("gst_rate")?,
        units_per_strip: row.try_get("units_per_strip")?,
        strips_per_box: row.try_get("strips_per_box")?,
        reorder_level_units: row.try_get("reorder_level_units")?,
        rack: row.try_get("rack")?,
        bin: row.try_get("bin")?,
        ptr_per_unit: row
            .try_get::<Option<i64>, _>("ptr_per_unit_paise")?
            .map(Money::from_paise),
        units_on_hand: row.try_get("units_on_hand")?,
        nearest_expiry: row.try_get("nearest_expiry")?,
        nearest_mrp: row
            .try_get::<Option<i64>, _>("nearest_mrp")?
            .map(Money::from_paise),
    })
}

fn medicine_sync_payload(
    medicine_id: &str,
    draft: &MedicineDraft,
    rack: Option<&str>,
    bin: Option<&str>,
    ptr_per_unit: Option<Money>,
    barcodes: &[String],
    now: i64,
) -> String {
    serde_json::json!({
        "medicine_id": medicine_id,
        "name": draft.name.trim(),
        "generic_name": optional_trimmed(draft.generic_name.as_deref()),
        "manufacturer": optional_trimmed(draft.manufacturer.as_deref()),
        "strength": optional_trimmed(draft.strength.as_deref()),
        "dosage_form": draft.dosage_form.trim(),
        "schedule": draft.schedule.code(),
        "hsn_code": draft.hsn_code.trim(),
        "gst_rate_percent": draft.gst_rate_percent,
        "units_per_strip": draft.pack.units_per_strip,
        "strips_per_box": draft.pack.strips_per_box,
        "reorder_level_units": draft.reorder_level_units,
        "rack": optional_trimmed(rack),
        "bin": optional_trimmed(bin),
        "ptr_per_unit_paise": ptr_per_unit.map(Money::paise),
        "barcodes": barcodes,
        "created_at": now,
    })
    .to_string()
}

fn draft_barcodes(draft: &MedicineDraft) -> Vec<String> {
    draft
        .barcode
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| vec![value.to_owned()])
        .unwrap_or_default()
}

async fn insert_medicine_row(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    draft: &MedicineDraft,
    rack: Option<&str>,
    bin: Option<&str>,
    ptr_per_unit: Option<Money>,
    now: i64,
) -> Result<String, StorageError> {
    let medicine_id = Uuid::new_v4().to_string();
    let barcode = draft.barcode.as_deref().map(str::trim);
    if let Some(barcode) = barcode {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT medicine_id FROM medicine_barcodes
             WHERE branch_id = ? AND barcode = ?",
        )
        .bind(&context.branch_id)
        .bind(barcode)
        .fetch_optional(&mut **transaction)
        .await?;
        if existing.is_some() {
            return Err(StorageError::DuplicateBarcode(barcode.to_owned()));
        }
    }

    sqlx::query(
        "INSERT INTO medicines
            (id, tenant_id, branch_id, name, generic_name, manufacturer, strength,
             dosage_form, schedule, hsn_code, gst_rate, units_per_strip, strips_per_box,
             reorder_level_units, rack, bin, ptr_per_unit_paise, is_active, created_at,
             updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)",
    )
    .bind(&medicine_id)
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(draft.name.trim())
    .bind(optional_trimmed(draft.generic_name.as_deref()))
    .bind(optional_trimmed(draft.manufacturer.as_deref()))
    .bind(optional_trimmed(draft.strength.as_deref()))
    .bind(draft.dosage_form.trim())
    .bind(draft.schedule.code())
    .bind(draft.hsn_code.trim())
    .bind(i64::from(draft.gst_rate_percent))
    .bind(draft.pack.units_per_strip)
    .bind(draft.pack.strips_per_box)
    .bind(draft.reorder_level_units)
    .bind(optional_trimmed(rack))
    .bind(optional_trimmed(bin))
    .bind(ptr_per_unit.map(Money::paise))
    .bind(now)
    .bind(now)
    .execute(&mut **transaction)
    .await?;

    if let Some(barcode) = barcode {
        sqlx::query(
            "INSERT INTO medicine_barcodes (branch_id, barcode, medicine_id, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(&context.branch_id)
        .bind(barcode)
        .bind(&medicine_id)
        .bind(now)
        .execute(&mut **transaction)
        .await?;
    }

    Ok(medicine_id)
}

#[expect(
    clippy::too_many_arguments,
    reason = "audit rows carry full event context"
)]
pub(crate) async fn record_audit(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    context: &BranchContext,
    event_type: &str,
    entity_type: &str,
    entity_id: &str,
    payload_json: &str,
    actor_user_id: Option<&str>,
    occurred_at: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO audit_logs
            (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
             entity_type, entity_id, occurred_at, payload_json)
         VALUES (?, ?, ?, NULL, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(actor_user_id)
    .bind(event_type)
    .bind(entity_type)
    .bind(entity_id)
    .bind(occurred_at)
    .bind(payload_json)
    .execute(executor)
    .await?;
    Ok(())
}

pub(crate) async fn insert_movement(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    movement: &Movement<'_>,
    occurred_at: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO stock_movements
            (id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
             reference, actor_user_id, occurred_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&context.branch_id)
    .bind(movement.medicine_id)
    .bind(movement.batch_id)
    .bind(movement.kind.code())
    .bind(movement.units_delta)
    .bind(movement.units_after)
    .bind(movement.reference)
    .bind(movement.actor_user_id)
    .bind(occurred_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DrugSchedule, InventoryError, MedicineDraft, Money, PackConfiguration,
        StockAuditDraft, StockAuditLineDraft, StockReceipt,
    };

    use super::{Database, StorageError};
    use crate::OnboardingDraft;

    fn onboarding_draft() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Dzy Pharmacy".to_owned(),
            proprietor_name: "Kumar".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: Some("TN-12345".to_owned()),
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn medicine_draft(barcode: Option<&str>) -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol 500".to_owned(),
            generic_name: Some("Paracetamol".to_owned()),
            manufacturer: Some("Dzy Labs".to_owned()),
            strength: Some("500 mg".to_owned()),
            dosage_form: "Tablet".to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 20,
            barcode: barcode.map(str::to_owned),
        }
    }

    fn receipt(batch_number: &str, expiry: &str, units: i64) -> StockReceipt {
        StockReceipt {
            batch_number: batch_number.to_owned(),
            expiry: BusinessDate::parse(expiry).unwrap(),
            units,
            cost_per_unit: Money::from_paise(125),
            mrp_per_unit: Money::from_paise(200),
        }
    }

    async fn configured_database() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        (directory, database)
    }

    #[tokio::test]
    async fn medicine_master_and_barcode_are_persisted() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(Some("8901234567890")))
            .await
            .unwrap();

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines.len(), 1);
        assert_eq!(medicines[0].id, medicine_id);
        assert_eq!(medicines[0].name, "Paracetamol 500");
        assert_eq!(medicines[0].barcodes, ["8901234567890"]);
        assert_eq!(medicines[0].units_on_hand, 0);

        let found = database
            .medicine_by_barcode(" 8901234567890 ")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.id, medicine_id);
        assert!(
            database
                .medicine_by_barcode("0000000000000")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn medicine_search_prioritizes_barcode_prefix_and_contains_matches() {
        let (_directory, database) = configured_database().await;
        let mut prefix = medicine_draft(Some("001234567890"));
        prefix.name = "Aspirin 75".to_owned();
        database.create_medicine(&prefix).await.unwrap();
        let mut contains = medicine_draft(Some("009876543210"));
        contains.name = "Pain Relief".to_owned();
        database.create_medicine(&contains).await.unwrap();
        let mut another = medicine_draft(Some("000111222333"));
        another.name = "Aspirin Plus".to_owned();
        database.create_medicine(&another).await.unwrap();

        let exact = database
            .search_medicines(" 001234567890 ", 30, None)
            .await
            .unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].name, "Aspirin 75");

        let prefix_matches = database
            .search_medicines("aspirin", 30, None)
            .await
            .unwrap();
        assert_eq!(
            prefix_matches
                .iter()
                .map(|medicine| medicine.name.as_str())
                .collect::<Vec<_>>(),
            ["Aspirin 75", "Aspirin Plus"]
        );

        let contains_matches = database.search_medicines("relief", 30, None).await.unwrap();
        assert_eq!(contains_matches[0].name, "Pain Relief");

        assert!(
            database
                .search_medicines("   ", 30, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            database.search_medicines("a", 1, None).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn medicine_search_requires_bill_or_inventory_permission() {
        let (_directory, database) = configured_database().await;
        let auditor = database
            .create_user(
                &dzybills_domain::UserDraft {
                    username: "auditor.one".to_owned(),
                    display_name: "Auditor".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![dzybills_domain::Role::Auditor.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();

        assert!(matches!(
            database
                .search_medicines("para", 30, Some(&auditor.id))
                .await,
            Err(StorageError::Forbidden)
        ));
        assert!(matches!(
            database.search_medicines("", 0, Some(&auditor.id)).await,
            Err(StorageError::Forbidden)
        ));
        let cashier = database
            .create_user(
                &dzybills_domain::UserDraft {
                    username: "cashier.search".to_owned(),
                    display_name: "Cashier".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![dzybills_domain::Role::Cashier.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        assert_eq!(
            database
                .search_medicines("para", 30, Some(&cashier.id))
                .await
                .unwrap()
                .len(),
            1
        );
        sqlx::query("UPDATE users SET is_active = 0 WHERE id = ?")
            .bind(&cashier.id)
            .execute(&database.pool)
            .await
            .unwrap();
        assert!(matches!(
            database
                .search_medicines("para", 30, Some(&cashier.id))
                .await,
            Err(StorageError::Forbidden)
        ));
    }

    #[tokio::test]
    async fn register_barcode_links_an_unknown_scan_and_is_idempotent() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();

        let registered = database
            .register_barcode(&medicine_id, " 890555123456 ", None)
            .await
            .unwrap();
        assert_eq!(registered.medicine_id, medicine_id);
        assert_eq!(registered.barcode, "890555123456");
        assert!(!registered.already_registered);
        assert_eq!(
            database
                .medicine_by_barcode("890555123456")
                .await
                .unwrap()
                .unwrap()
                .id,
            medicine_id
        );

        let again = database
            .register_barcode(&medicine_id, "890555123456", None)
            .await
            .unwrap();
        assert!(again.already_registered);
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].barcodes, ["890555123456"]);
    }

    #[tokio::test]
    async fn register_barcode_rejects_other_owner_invalid_and_forbidden() {
        let (_directory, database) = configured_database().await;
        let first = database
            .create_medicine(&medicine_draft(Some("890555123456")))
            .await
            .unwrap();
        let mut second_draft = medicine_draft(None);
        second_draft.name = "Ibuprofen 200".to_owned();
        let second = database.create_medicine(&second_draft).await.unwrap();

        assert!(matches!(
            database
                .register_barcode(&second, "890555123456", None)
                .await,
            Err(StorageError::DuplicateBarcode(_))
        ));
        for invalid in ["123", "has space1", "123456789012345678901"] {
            assert!(
                matches!(
                    database.register_barcode(&first, invalid, None).await,
                    Err(StorageError::Inventory(InventoryError::InvalidBarcode))
                ),
                "{invalid} must be rejected"
            );
        }
        assert!(matches!(
            database
                .register_barcode("missing-medicine", "890555999999", None)
                .await,
            Err(StorageError::MedicineNotFound)
        ));

        let cashier = database
            .create_user(
                &dzybills_domain::UserDraft {
                    username: "cashier.register".to_owned(),
                    display_name: "Cashier".to_owned(),
                    password: "correct-horse".to_owned(),
                    role_codes: vec![dzybills_domain::Role::Cashier.code().to_owned()],
                },
                None,
            )
            .await
            .unwrap();
        assert!(matches!(
            database
                .register_barcode(&second, "890555777777", Some(&cashier.id))
                .await,
            Err(StorageError::Forbidden)
        ));
    }

    #[tokio::test]
    async fn medicines_by_batch_number_returns_only_unexpired_on_hand_candidates() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(Some("890555123456")))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("AB1234", "2999-12-31", 10), None)
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("AB1234", "2999-06-30", 5), None)
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("ZZ9999", "2999-12-31", 3), None)
            .await
            .unwrap();

        let candidates = database
            .medicines_by_batch_number(" AB1234 ", None)
            .await
            .unwrap();
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].expiry_date, "2999-06-30");
        assert_eq!(candidates[0].medicine_id, medicine_id);
        assert_eq!(candidates[0].units_on_hand, 5);
        assert_eq!(candidates[0].mrp_per_unit, Money::from_paise(200));
        assert_eq!(candidates[0].barcodes, ["890555123456"]);
        assert!(
            database
                .medicines_by_batch_number("NOPE00", None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            database
                .medicines_by_batch_number("  ", None)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn medicine_search_orders_barcode_before_prefix_before_contains() {
        let (_directory, database) = configured_database().await;
        let mut barcode = medicine_draft(Some("001234"));
        barcode.name = "Zinc".to_owned();
        let barcode_id = database.create_medicine(&barcode).await.unwrap();
        let mut prefix = medicine_draft(None);
        prefix.name = "001234 tablets".to_owned();
        database.create_medicine(&prefix).await.unwrap();
        let mut contains = medicine_draft(None);
        contains.name = "A 001234 tablets".to_owned();
        database.create_medicine(&contains).await.unwrap();

        let matches = database
            .search_medicines(" 001234 ", 30, None)
            .await
            .unwrap();
        assert_eq!(
            matches
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Zinc", "001234 tablets", "A 001234 tablets"]
        );
        assert_eq!(matches[0].barcodes, ["001234"]);
        let shortened = database.search_medicines("1234", 30, None).await.unwrap();
        assert!(shortened.iter().all(|record| record.id != barcode_id));
        assert_eq!(
            database.search_medicines("001234", 1, None).await.unwrap()[0].id,
            barcode_id
        );
    }

    #[tokio::test]
    async fn medicine_search_caps_results_and_escapes_literal_search_characters() {
        let (_directory, database) = configured_database().await;
        let drafts = (0..35)
            .map(|index| {
                let mut draft = medicine_draft(None);
                draft.name = format!("Search medicine {index:02}");
                draft
            })
            .collect::<Vec<_>>();
        database.import_medicines(&drafts).await.unwrap();

        let found = database
            .search_medicines("sEaRcH", 1_000, None)
            .await
            .unwrap();
        assert_eq!(found.len(), 30);
        assert_eq!(found[0].name, "Search medicine 00");
        assert_eq!(found[29].name, "Search medicine 29");
        assert!(
            database
                .search_medicines("search", 0, None)
                .await
                .unwrap()
                .is_empty()
        );
        for query in ["%", "_", "\\", "  "] {
            assert!(
                database
                    .search_medicines(query, 30, None)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
        let mut literal = medicine_draft(None);
        literal.name = "A_5%\\ lotion".to_owned();
        let id = database.create_medicine(&literal).await.unwrap();
        assert_eq!(
            database.search_medicines("_5%\\", 30, None).await.unwrap()[0].id,
            id
        );
    }

    #[tokio::test]
    async fn medicine_search_is_branch_scoped_and_excludes_inactive_medicines() {
        let (_directory, database) = configured_database().await;
        let mut draft = medicine_draft(Some("000123456789"));
        draft.name = "Branch medicine".to_owned();
        let local_id = database.create_medicine(&draft).await.unwrap();
        let branch = database
            .create_branch(
                &dzybills_domain::BranchDraft {
                    name: "Second branch".to_owned(),
                    address: "Madurai".to_owned(),
                    state: "Tamil Nadu".to_owned(),
                    gstin: None,
                    drug_license_number: None,
                    invoice_prefix: "B2".to_owned(),
                },
                &dzybills_domain::TerminalDraft {
                    name: "Counter".to_owned(),
                    code: "POS1".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        let terminal: String = sqlx::query_scalar("SELECT id FROM terminals WHERE branch_id = ?")
            .bind(&branch.id)
            .fetch_one(&database.pool)
            .await
            .unwrap();
        let other = database
            .scoped_to_branch(&branch.id, &terminal)
            .await
            .unwrap();
        let remote_id = other.create_medicine(&draft).await.unwrap();

        for query in ["branch", "000123456789"] {
            let local = database.search_medicines(query, 30, None).await.unwrap();
            let remote = other.search_medicines(query, 30, None).await.unwrap();
            assert_eq!(local.len(), 1);
            assert_eq!(local[0].id, local_id);
            assert_eq!(remote.len(), 1);
            assert_eq!(remote[0].id, remote_id);
        }
        sqlx::query("UPDATE medicines SET is_active = 0 WHERE id = ?")
            .bind(&remote_id)
            .execute(&database.pool)
            .await
            .unwrap();
        for query in ["branch", "000123456789"] {
            assert!(
                other
                    .search_medicines(query, 30, None)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[tokio::test]
    async fn barcodes_are_unique_within_the_branch() {
        let (_directory, database) = configured_database().await;
        database
            .create_medicine(&medicine_draft(Some("8901234567890")))
            .await
            .unwrap();

        let result = database
            .create_medicine(&medicine_draft(Some("8901234567890")))
            .await;

        assert!(matches!(result, Err(StorageError::DuplicateBarcode(_))));
    }

    #[tokio::test]
    async fn receiving_stock_creates_a_batch_and_purchase_movement() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(Some("8901234567890")))
            .await
            .unwrap();

        let received = database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 40), None)
            .await
            .unwrap();

        assert_eq!(received.batch_number, "B-001");
        assert_eq!(received.units_on_hand, 40);

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 40);
        assert_eq!(medicines[0].nearest_expiry.as_deref(), Some("2999-12-31"));

        let movements = database.stock_movements(&medicine_id).await.unwrap();
        assert_eq!(movements.len(), 1);
        assert_eq!(movements[0].kind_code, "purchase");
        assert_eq!(movements[0].units_delta, 40);
        assert_eq!(movements[0].units_after, 40);
        assert_eq!(movements[0].batch_number.as_deref(), Some("B-001"));
    }

    #[tokio::test]
    async fn receiving_the_same_batch_tops_up_the_lot() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();

        database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 20), None)
            .await
            .unwrap();
        let received = database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 5), None)
            .await
            .unwrap();

        assert_eq!(received.units_on_hand, 25);
        let movements = database.stock_movements(&medicine_id).await.unwrap();
        assert_eq!(movements.len(), 2);
    }

    #[tokio::test]
    async fn expired_batches_cannot_be_received() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();

        let result = database
            .receive_stock(&medicine_id, &receipt("B-OLD", "2000-01-31", 10), None)
            .await;

        assert!(matches!(
            result,
            Err(StorageError::Inventory(InventoryError::ExpiredBatch { .. }))
        ));
    }

    #[tokio::test]
    async fn dispensing_follows_the_earliest_expiry_first() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-LATE", "2999-12-31", 40), None)
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-EARLY", "2998-06-30", 10), None)
            .await
            .unwrap();

        let dispensed = database
            .dispense_stock(&medicine_id, 25, Some("INV-1"), None)
            .await
            .unwrap();

        assert_eq!(dispensed.len(), 2);
        assert_eq!(dispensed[0].batch_number, "B-EARLY");
        assert_eq!(dispensed[0].units, 10);
        assert_eq!(dispensed[1].batch_number, "B-LATE");
        assert_eq!(dispensed[1].units, 15);

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 25);

        let movements = database.stock_movements(&medicine_id).await.unwrap();
        let sales = movements
            .iter()
            .filter(|movement| movement.kind_code == "sale")
            .collect::<Vec<_>>();
        assert_eq!(sales.len(), 2);
        assert!(sales.iter().all(|movement| movement.units_delta < 0));
    }

    #[tokio::test]
    async fn dispensing_more_than_the_stock_is_rejected() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 5), None)
            .await
            .unwrap();

        let result = database.dispense_stock(&medicine_id, 6, None, None).await;

        assert!(matches!(
            result,
            Err(StorageError::Inventory(
                InventoryError::InsufficientStock { .. }
            ))
        ));
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 5);
    }

    #[tokio::test]
    async fn returning_stock_to_the_supplier_records_a_movement() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 40), None)
            .await
            .unwrap();

        let returned = database
            .return_to_supplier(&medicine_id, "B-001", 15, Some("Damaged strips"), None)
            .await
            .unwrap();

        assert_eq!(returned.batch_number, "B-001");
        assert_eq!(returned.units_on_hand, 25);
        let sync_events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'supplier_return'",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(sync_events, 1);
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 25);

        let movements = database.stock_movements(&medicine_id).await.unwrap();
        let purchase_return = movements
            .iter()
            .find(|movement| movement.kind_code == "purchase_return")
            .unwrap();
        assert_eq!(purchase_return.units_delta, -15);
        assert_eq!(purchase_return.units_after, 25);
        assert_eq!(purchase_return.reference.as_deref(), Some("Damaged strips"));
    }

    #[tokio::test]
    async fn returning_more_than_the_batch_holds_is_rejected() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 5), None)
            .await
            .unwrap();

        let result = database
            .return_to_supplier(&medicine_id, "B-001", 6, None, None)
            .await;

        assert!(matches!(
            result,
            Err(StorageError::Inventory(
                InventoryError::InsufficientStock { .. }
            ))
        ));
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 5);
    }

    #[tokio::test]
    async fn returning_an_unknown_batch_is_rejected() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();

        let result = database
            .return_to_supplier(&medicine_id, "B-MISSING", 1, None, None)
            .await;

        assert!(matches!(result, Err(StorageError::BatchNotFound)));
    }

    #[tokio::test]
    async fn medicine_mutations_need_a_finished_setup() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();

        assert!(matches!(
            database.create_medicine(&medicine_draft(None)).await,
            Err(StorageError::NotConfigured)
        ));
        assert!(matches!(
            database.medicines().await,
            Err(StorageError::NotConfigured)
        ));
    }

    #[tokio::test]
    async fn a_stock_audit_adjusts_batches_and_records_movements() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 40), None)
            .await
            .unwrap();

        let audit = database
            .create_stock_audit(
                &StockAuditDraft {
                    date: BusinessDate::parse("2026-11-28").unwrap(),
                    notes: Some("Monthly count".to_owned()),
                    lines: vec![StockAuditLineDraft {
                        medicine_id: medicine_id.clone(),
                        batch_number: "B-001".to_owned(),
                        counted_units: 37,
                    }],
                },
                None,
            )
            .await
            .unwrap();

        assert_eq!(audit.line_count, 1);
        assert_eq!(audit.total_variance, -3);
        assert_eq!(audit.notes.as_deref(), Some("Monthly count"));
        let sync_events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'stock_audit'",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(sync_events, 1);

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 37);
        let movements = database.stock_movements(&medicine_id).await.unwrap();
        let adjustment = movements
            .iter()
            .find(|movement| movement.kind_code == "adjustment_decrease")
            .unwrap();
        assert_eq!(adjustment.units_delta, -3);
        assert_eq!(adjustment.units_after, 37);
        assert!(
            adjustment
                .reference
                .as_deref()
                .unwrap()
                .starts_with("Stock audit")
        );

        let audits = database.stock_audits().await.unwrap();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].total_variance, -3);
    }

    #[tokio::test]
    async fn an_audit_of_an_unknown_batch_is_rejected() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();

        let result = database
            .create_stock_audit(
                &StockAuditDraft {
                    date: BusinessDate::parse("2026-11-28").unwrap(),
                    notes: None,
                    lines: vec![StockAuditLineDraft {
                        medicine_id,
                        batch_number: "B-MISSING".to_owned(),
                        counted_units: 1,
                    }],
                },
                None,
            )
            .await;

        assert!(matches!(result, Err(StorageError::BatchNotFound)));
        assert!(database.stock_audits().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_stock_audit_rolls_back_all_rows_when_a_later_batch_is_missing() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft(None))
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-001", "2999-12-31", 40), None)
            .await
            .unwrap();
        database
            .receive_stock(&medicine_id, &receipt("B-002", "2999-12-31", 10), None)
            .await
            .unwrap();

        let result = database
            .create_stock_audit(
                &StockAuditDraft {
                    date: database.business_date().await.unwrap(),
                    notes: Some("Should roll back".to_owned()),
                    lines: vec![
                        StockAuditLineDraft {
                            medicine_id: medicine_id.clone(),
                            batch_number: "B-001".to_owned(),
                            counted_units: 30,
                        },
                        StockAuditLineDraft {
                            medicine_id: medicine_id.clone(),
                            batch_number: "B-MISSING".to_owned(),
                            counted_units: 1,
                        },
                    ],
                },
                None,
            )
            .await;

        assert!(matches!(result, Err(StorageError::BatchNotFound)));
        assert_eq!(database.medicines().await.unwrap()[0].units_on_hand, 50);
        assert_eq!(
            database.stock_movements(&medicine_id).await.unwrap().len(),
            2
        );
        assert!(database.stock_audits().await.unwrap().is_empty());
        let audit_line_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stock_audit_lines")
            .fetch_one(&database.pool)
            .await
            .unwrap();
        let sync_event_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'stock_audit'",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(audit_line_count, 0);
        assert_eq!(sync_event_count, 0);
    }

    #[tokio::test]
    async fn medicines_are_imported_atomically() {
        let (_directory, database) = configured_database().await;
        let mut second = medicine_draft(Some("8901234567891"));
        second.name = "Amoxicillin 500".to_owned();

        let count = database
            .import_medicines(&[medicine_draft(Some("8901234567890")), second])
            .await
            .unwrap();

        assert_eq!(count, 2);
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines.len(), 2);
        assert!(
            medicines
                .iter()
                .any(|medicine| medicine.name == "Amoxicillin 500")
        );
    }

    #[tokio::test]
    async fn a_duplicate_barcode_aborts_the_whole_import() {
        let (_directory, database) = configured_database().await;

        let result = database
            .import_medicines(&[
                medicine_draft(Some("8901234567890")),
                medicine_draft(Some("8901234567890")),
            ])
            .await;

        assert!(matches!(result, Err(StorageError::DuplicateBarcode(_))));
        assert!(database.medicines().await.unwrap().is_empty());
    }
}
