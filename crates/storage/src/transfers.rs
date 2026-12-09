//! Inter-branch stock transfers.

use std::collections::HashMap;

use dzybills_domain::{
    BusinessDate, InventoryError, Money, Permission, StockLot, StockMovementKind, StockReceipt,
    StockTransferDraft, StockTransferStatus, allocate_fefo, fiscal_year_label, fiscal_year_start,
};
use sqlx::Row;
use uuid::Uuid;

use super::inventory::{Movement, insert_movement, record_audit, upsert_received_batch};
use super::{Database, StorageError, current_timestamp};

/// Which side of a transfer the active branch is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    /// The active branch sent the stock.
    Outgoing,
    /// The active branch is the destination.
    Incoming,
}

impl TransferDirection {
    /// Returns the stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Outgoing => "outgoing",
            Self::Incoming => "incoming",
        }
    }

    /// Returns the display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Outgoing => "Outgoing",
            Self::Incoming => "Incoming",
        }
    }
}

/// A stock transfer visible to the active branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockTransferRecord {
    /// The transfer identity.
    pub id: String,
    /// The source-branch transfer number.
    pub transfer_number: String,
    /// The sending branch name.
    pub from_branch_name: String,
    /// The receiving branch name.
    pub to_branch_name: String,
    /// Which side the active branch is on.
    pub direction: TransferDirection,
    /// The lifecycle status code.
    pub status_code: String,
    /// Number of batch lots on the transfer.
    pub line_count: i64,
    /// Total dispensing units.
    pub total_units: i64,
    /// Optional notes.
    pub notes: Option<String>,
    /// Send timestamp in Unix seconds.
    pub created_at: i64,
    /// Receipt timestamp in Unix seconds, when received.
    pub received_at: Option<i64>,
}

/// One batch lot in a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockTransferItem {
    /// The medicine name snapshotted at send time.
    pub medicine_name: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The batch expiry in `YYYY-MM-DD` form.
    pub expiry: String,
    /// Units moved.
    pub units: i64,
}

impl Database {
    /// Sends stock from the active branch and deducts the selected lots.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without inventory permission, a
    /// transfer validation error, [`StorageError::BranchNotFound`] for an
    /// unknown destination, [`StorageError::MedicineNotFound`], or an inventory
    /// error when a line cannot cover its request.
    #[expect(
        clippy::too_many_lines,
        reason = "a transfer and its FEFO lot deductions form one ordered transaction"
    )]
    pub async fn send_stock_transfer(
        &self,
        draft: &StockTransferDraft,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::ManageInventory)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        if draft.to_branch_id.trim() == context.branch_id {
            return Err(dzybills_domain::TransferError::SameBranch.into());
        }
        let destination_exists: Option<String> =
            sqlx::query_scalar("SELECT name FROM branches WHERE id = ? AND tenant_id = ?")
                .bind(draft.to_branch_id.trim())
                .bind(&context.tenant_id)
                .fetch_optional(&self.pool)
                .await?;
        if destination_exists.is_none() {
            return Err(StorageError::BranchNotFound);
        }

        let today = self.today().await?;
        let now = current_timestamp()?;
        let fiscal_year = fiscal_year_label(fiscal_year_start(today));
        let mut transaction = self.pool.begin().await?;
        let sequence: i64 = sqlx::query_scalar(
            "INSERT INTO stock_transfer_counters (branch_id, fiscal_year, next_sequence)
             VALUES (?, ?, 1)
             ON CONFLICT(branch_id, fiscal_year) DO UPDATE SET next_sequence = next_sequence + 1
             RETURNING next_sequence",
        )
        .bind(&context.branch_id)
        .bind(&fiscal_year)
        .fetch_one(&mut *transaction)
        .await?;
        let transfer_id = Uuid::new_v4().to_string();
        let transfer_number = format!("TR/{fiscal_year}/{sequence:04}");
        sqlx::query(
            "INSERT INTO stock_transfers
                (id, tenant_id, transfer_number, from_branch_id, to_branch_id, status,
                 notes, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, 'in_transit', ?, ?, ?)",
        )
        .bind(&transfer_id)
        .bind(&context.tenant_id)
        .bind(&transfer_number)
        .bind(&context.branch_id)
        .bind(draft.to_branch_id.trim())
        .bind(optional_text(draft.notes.as_deref()))
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        let mut total_units = 0_i64;
        let mut line_count = 0_i64;
        for line in &draft.lines {
            let medicine_id = line.medicine_id.trim();
            let medicine = sqlx::query(
                "SELECT name, generic_name, manufacturer, strength, dosage_form, schedule,
                        hsn_code, gst_rate, units_per_strip, strips_per_box,
                        reorder_level_units, rack, bin
                 FROM medicines
                 WHERE id = ? AND branch_id = ? AND is_active = 1",
            )
            .bind(medicine_id)
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
            let Some(medicine) = medicine else {
                return Err(StorageError::MedicineNotFound);
            };

            let rows = sqlx::query(
                "SELECT id, batch_number, expiry_date, received_on, units_on_hand,
                        cost_per_unit_paise, mrp_per_unit_paise
                 FROM batches
                 WHERE medicine_id = ? AND branch_id = ? AND units_on_hand > 0
                 ORDER BY expiry_date, received_on, id",
            )
            .bind(medicine_id)
            .bind(&context.branch_id)
            .fetch_all(&mut *transaction)
            .await?;
            let mut lots = Vec::with_capacity(rows.len());
            let mut lot_data = HashMap::with_capacity(rows.len());
            for row in &rows {
                let lot_id: String = row.try_get("id")?;
                let expiry_text: String = row.try_get("expiry_date")?;
                lot_data.insert(
                    lot_id.clone(),
                    (
                        row.try_get::<String, _>("batch_number")?,
                        expiry_text.clone(),
                        Money::from_paise(row.try_get("cost_per_unit_paise")?),
                        Money::from_paise(row.try_get("mrp_per_unit_paise")?),
                    ),
                );
                lots.push(StockLot {
                    lot_id,
                    expiry: BusinessDate::parse(&expiry_text)?,
                    received_on: BusinessDate::parse(&row.try_get::<String, _>("received_on")?)?,
                    units_available: row.try_get("units_on_hand")?,
                    cost_per_unit: Money::from_paise(row.try_get("cost_per_unit_paise")?),
                });
            }
            let allocations = allocate_fefo(&lots, line.units, today)?;
            for allocation in allocations {
                let lot = lots
                    .iter()
                    .find(|lot| lot.lot_id == allocation.lot_id)
                    .ok_or(StorageError::InventoryInconsistent)?;
                let units_after = lot
                    .units_available
                    .checked_sub(allocation.units)
                    .ok_or(StorageError::InventoryInconsistent)?;
                let (batch_number, expiry, cost, mrp) = lot_data
                    .get(&allocation.lot_id)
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
                        kind: StockMovementKind::TransferOut,
                        units_delta: -allocation.units,
                        units_after,
                        reference: Some(&transfer_number),
                        actor_user_id,
                    },
                    now,
                )
                .await?;
                sqlx::query(
                    "INSERT INTO stock_transfer_lines
                        (id, stock_transfer_id, source_medicine_id, source_batch_id,
                         medicine_name, generic_name, manufacturer, strength, dosage_form,
                         schedule, hsn_code, gst_rate, units_per_strip, strips_per_box,
                         reorder_level_units, rack, bin, batch_number, expiry_date, units,
                         cost_per_unit_paise, mrp_per_unit_paise, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                             ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&transfer_id)
                .bind(medicine_id)
                .bind(&allocation.lot_id)
                .bind(medicine.try_get::<String, _>("name")?)
                .bind(medicine.try_get::<Option<String>, _>("generic_name")?)
                .bind(medicine.try_get::<Option<String>, _>("manufacturer")?)
                .bind(medicine.try_get::<Option<String>, _>("strength")?)
                .bind(medicine.try_get::<String, _>("dosage_form")?)
                .bind(medicine.try_get::<String, _>("schedule")?)
                .bind(medicine.try_get::<String, _>("hsn_code")?)
                .bind(medicine.try_get::<i64, _>("gst_rate")?)
                .bind(medicine.try_get::<i64, _>("units_per_strip")?)
                .bind(medicine.try_get::<i64, _>("strips_per_box")?)
                .bind(medicine.try_get::<i64, _>("reorder_level_units")?)
                .bind(medicine.try_get::<Option<String>, _>("rack")?)
                .bind(medicine.try_get::<Option<String>, _>("bin")?)
                .bind(batch_number)
                .bind(expiry)
                .bind(allocation.units)
                .bind(cost.paise())
                .bind(mrp.paise())
                .bind(now)
                .execute(&mut *transaction)
                .await?;
                total_units = total_units.saturating_add(allocation.units);
                line_count = line_count.saturating_add(1);
            }
        }

        let payload = serde_json::json!({
            "transfer_number": transfer_number,
            "to_branch_id": draft.to_branch_id.trim(),
            "lines": line_count,
            "units": total_units,
        });
        record_audit(
            &mut *transaction,
            &context,
            "STOCK_TRANSFER_SENT",
            "stock_transfer",
            &transfer_id,
            &payload.to_string(),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(transfer_id)
    }

    /// Receives an in-transit transfer into the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without inventory permission,
    /// [`StorageError::TransferNotFound`], [`StorageError::TransferNotInTransit`],
    /// an expired-batch or database error.
    #[expect(
        clippy::too_many_lines,
        reason = "receipt creates masters, batches, movements and MRP history atomically"
    )]
    pub async fn receive_stock_transfer(
        &self,
        transfer_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::ManageInventory)
            .await?;
        let context = self.branch_context().await?;
        let today = self.today().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let header = sqlx::query(
            "SELECT transfer_number, status FROM stock_transfers
             WHERE id = ? AND to_branch_id = ? AND tenant_id = ?",
        )
        .bind(transfer_id)
        .bind(&context.branch_id)
        .bind(&context.tenant_id)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(header) = header else {
            return Err(StorageError::TransferNotFound);
        };
        let status: String = header.try_get("status")?;
        if StockTransferStatus::from_code(&status) != Some(StockTransferStatus::InTransit) {
            return Err(StorageError::TransferNotInTransit);
        }
        let transfer_number: String = header.try_get("transfer_number")?;
        let lines = sqlx::query(
            "SELECT medicine_name, generic_name, manufacturer, strength, dosage_form,
                    schedule, hsn_code, gst_rate, units_per_strip, strips_per_box,
                    reorder_level_units, rack, bin, batch_number, expiry_date, units,
                    cost_per_unit_paise, mrp_per_unit_paise
             FROM stock_transfer_lines
             WHERE stock_transfer_id = ?
             ORDER BY created_at, id",
        )
        .bind(transfer_id)
        .fetch_all(&mut *transaction)
        .await?;
        let mut received_units = 0_i64;
        for line in &lines {
            let medicine_name: String = line.try_get("medicine_name")?;
            let strength: Option<String> = line.try_get("strength")?;
            let dosage_form: String = line.try_get("dosage_form")?;
            let hsn_code: String = line.try_get("hsn_code")?;
            let manufacturer: Option<String> = line.try_get("manufacturer")?;
            let rack: Option<String> = line.try_get("rack")?;
            let bin: Option<String> = line.try_get("bin")?;
            let existing: Option<String> = sqlx::query_scalar(
                "SELECT id FROM medicines
                 WHERE branch_id = ? AND name = ? AND dosage_form = ? AND hsn_code = ?
                   AND COALESCE(strength, '') = COALESCE(?, '')
                   AND COALESCE(manufacturer, '') = COALESCE(?, '') AND is_active = 1
                 ORDER BY created_at, id LIMIT 1",
            )
            .bind(&context.branch_id)
            .bind(&medicine_name)
            .bind(&dosage_form)
            .bind(&hsn_code)
            .bind(&strength)
            .bind(&manufacturer)
            .fetch_optional(&mut *transaction)
            .await?;
            let medicine_id = if let Some(id) = existing {
                sqlx::query(
                    "UPDATE medicines
                     SET rack = COALESCE(NULLIF(rack, ''), ?),
                         bin = COALESCE(NULLIF(bin, ''), ?),
                         updated_at = ?
                     WHERE id = ? AND branch_id = ?",
                )
                .bind(&rack)
                .bind(&bin)
                .bind(now)
                .bind(&id)
                .bind(&context.branch_id)
                .execute(&mut *transaction)
                .await?;
                id
            } else {
                let id = Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO medicines
                        (id, tenant_id, branch_id, name, generic_name, manufacturer, strength,
                         dosage_form, schedule, hsn_code, gst_rate, units_per_strip,
                         strips_per_box, reorder_level_units, rack, bin, is_active,
                         created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?)",
                )
                .bind(&id)
                .bind(&context.tenant_id)
                .bind(&context.branch_id)
                .bind(&medicine_name)
                .bind(line.try_get::<Option<String>, _>("generic_name")?)
                .bind(&manufacturer)
                .bind(&strength)
                .bind(&dosage_form)
                .bind(line.try_get::<String, _>("schedule")?)
                .bind(&hsn_code)
                .bind(line.try_get::<i64, _>("gst_rate")?)
                .bind(line.try_get::<i64, _>("units_per_strip")?)
                .bind(line.try_get::<i64, _>("strips_per_box")?)
                .bind(line.try_get::<i64, _>("reorder_level_units")?)
                .bind(&rack)
                .bind(&bin)
                .bind(now)
                .bind(now)
                .execute(&mut *transaction)
                .await?;
                id
            };

            let receipt = StockReceipt {
                batch_number: line.try_get("batch_number")?,
                expiry: BusinessDate::parse(&line.try_get::<String, _>("expiry_date")?)?,
                units: line.try_get("units")?,
                cost_per_unit: Money::from_paise(line.try_get("cost_per_unit_paise")?),
                mrp_per_unit: Money::from_paise(line.try_get("mrp_per_unit_paise")?),
            };
            receipt.validate_for(today)?;
            let received = upsert_received_batch(
                &mut transaction,
                &context,
                &medicine_id,
                &receipt,
                today,
                "transfer_in",
                Some(&transfer_number),
                actor_user_id,
                now,
            )
            .await?;
            insert_movement(
                &mut transaction,
                &context,
                &Movement {
                    medicine_id: &medicine_id,
                    batch_id: &received.batch_id,
                    kind: StockMovementKind::TransferIn,
                    units_delta: receipt.units,
                    units_after: received.units_on_hand,
                    reference: Some(&transfer_number),
                    actor_user_id,
                },
                now,
            )
            .await?;
            received_units = received_units.saturating_add(receipt.units);
        }

        sqlx::query(
            "UPDATE stock_transfers
             SET status = 'received', received_by_user_id = ?, received_at = ?
             WHERE id = ? AND status = 'in_transit'",
        )
        .bind(actor_user_id)
        .bind(now)
        .bind(transfer_id)
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({
            "transfer_number": transfer_number,
            "units": received_units,
        });
        record_audit(
            &mut *transaction,
            &context,
            "STOCK_TRANSFER_RECEIVED",
            "stock_transfer",
            transfer_id,
            &payload.to_string(),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Cancels an in-transit transfer at the source and restores its lots.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without inventory permission,
    /// [`StorageError::TransferNotFound`], or
    /// [`StorageError::TransferNotInTransit`].
    pub async fn cancel_stock_transfer(
        &self,
        transfer_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::ManageInventory)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let header = sqlx::query(
            "SELECT transfer_number, status FROM stock_transfers
             WHERE id = ? AND from_branch_id = ? AND tenant_id = ?",
        )
        .bind(transfer_id)
        .bind(&context.branch_id)
        .bind(&context.tenant_id)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(header) = header else {
            return Err(StorageError::TransferNotFound);
        };
        let status: String = header.try_get("status")?;
        if StockTransferStatus::from_code(&status) != Some(StockTransferStatus::InTransit) {
            return Err(StorageError::TransferNotInTransit);
        }
        let transfer_number: String = header.try_get("transfer_number")?;
        let lines = sqlx::query(
            "SELECT source_medicine_id, source_batch_id, units
             FROM stock_transfer_lines WHERE stock_transfer_id = ?",
        )
        .bind(transfer_id)
        .fetch_all(&mut *transaction)
        .await?;
        for line in &lines {
            let medicine_id: String = line.try_get("source_medicine_id")?;
            let batch_id: String = line.try_get("source_batch_id")?;
            let units: i64 = line.try_get("units")?;
            let on_hand: i64 = sqlx::query_scalar(
                "SELECT units_on_hand FROM batches WHERE id = ? AND branch_id = ?",
            )
            .bind(&batch_id)
            .bind(&context.branch_id)
            .fetch_one(&mut *transaction)
            .await?;
            let units_after = on_hand
                .checked_add(units)
                .ok_or(InventoryError::QuantityOverflow)?;
            sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
                .bind(units_after)
                .bind(now)
                .bind(&batch_id)
                .execute(&mut *transaction)
                .await?;
            insert_movement(
                &mut transaction,
                &context,
                &Movement {
                    medicine_id: &medicine_id,
                    batch_id: &batch_id,
                    kind: StockMovementKind::TransferCancel,
                    units_delta: units,
                    units_after,
                    reference: Some(&transfer_number),
                    actor_user_id,
                },
                now,
            )
            .await?;
        }
        sqlx::query(
            "UPDATE stock_transfers SET status = 'cancelled'
             WHERE id = ? AND status = 'in_transit'",
        )
        .bind(transfer_id)
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({ "transfer_number": transfer_number });
        record_audit(
            &mut *transaction,
            &context,
            "STOCK_TRANSFER_CANCELLED",
            "stock_transfer",
            transfer_id,
            &payload.to_string(),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Lists recent transfers sent by or addressed to the active branch.
    ///
    /// # Errors
    ///
    /// Returns a database error when the list cannot be read.
    pub async fn stock_transfers(&self) -> Result<Vec<StockTransferRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT t.id, t.transfer_number, t.from_branch_id, fb.name AS from_name,
                    t.to_branch_id, tb.name AS to_name, t.status, t.notes, t.created_at,
                    t.received_at,
                    (SELECT COUNT(*) FROM stock_transfer_lines l
                        WHERE l.stock_transfer_id = t.id) AS line_count,
                    (SELECT COALESCE(SUM(l.units), 0) FROM stock_transfer_lines l
                        WHERE l.stock_transfer_id = t.id) AS total_units
             FROM stock_transfers t
             JOIN branches fb ON fb.id = t.from_branch_id
             JOIN branches tb ON tb.id = t.to_branch_id
             WHERE t.from_branch_id = ?1 OR t.to_branch_id = ?1
             ORDER BY t.created_at DESC, t.id DESC
             LIMIT 100",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let from_branch_id: String = row.try_get("from_branch_id")?;
                Ok(StockTransferRecord {
                    id: row.try_get("id")?,
                    transfer_number: row.try_get("transfer_number")?,
                    from_branch_name: row.try_get("from_name")?,
                    to_branch_name: row.try_get("to_name")?,
                    direction: if from_branch_id == context.branch_id {
                        TransferDirection::Outgoing
                    } else {
                        TransferDirection::Incoming
                    },
                    status_code: row.try_get("status")?,
                    line_count: row.try_get("line_count")?,
                    total_units: row.try_get("total_units")?,
                    notes: row.try_get("notes")?,
                    created_at: row.try_get("created_at")?,
                    received_at: row.try_get("received_at")?,
                })
            })
            .collect()
    }

    /// Loads the batch lines of one transfer visible to the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::TransferNotFound`] for an unrelated transfer, or a
    /// database error.
    pub async fn stock_transfer_items(
        &self,
        transfer_id: &str,
    ) -> Result<Vec<StockTransferItem>, StorageError> {
        let context = self.branch_context().await?;
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM stock_transfers
             WHERE id = ? AND (from_branch_id = ? OR to_branch_id = ?)",
        )
        .bind(transfer_id)
        .bind(&context.branch_id)
        .bind(&context.branch_id)
        .fetch_optional(&self.pool)
        .await?;
        if exists.is_none() {
            return Err(StorageError::TransferNotFound);
        }
        let rows = sqlx::query(
            "SELECT medicine_name, batch_number, expiry_date, units
             FROM stock_transfer_lines
             WHERE stock_transfer_id = ?
             ORDER BY created_at, id",
        )
        .bind(transfer_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(StockTransferItem {
                    medicine_name: row.try_get("medicine_name")?,
                    batch_number: row.try_get("batch_number")?,
                    expiry: row.try_get("expiry_date")?,
                    units: row.try_get("units")?,
                })
            })
            .collect()
    }
}

fn optional_text(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BranchDraft, BusinessDate, DrugSchedule, MedicineDraft, Money, OnboardingDraft,
        PackConfiguration, StockReceipt, StockTransferDraft, StockTransferLineDraft, TerminalDraft,
    };

    use super::{Database, TransferDirection};
    use crate::StorageError;

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Transfer Test".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    fn medicine() -> MedicineDraft {
        MedicineDraft {
            name: "Paracetamol 500".to_owned(),
            generic_name: None,
            manufacturer: None,
            strength: Some("500 mg".to_owned()),
            dosage_form: "Tablet".to_owned(),
            schedule: DrugSchedule::General,
            hsn_code: "30049099".to_owned(),
            gst_rate_percent: 12,
            pack: PackConfiguration {
                units_per_strip: 10,
                strips_per_box: 10,
            },
            reorder_level_units: 5,
            barcode: None,
        }
    }

    async fn configured() -> (tempfile::TempDir, Database, String, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding()).await.unwrap();
        let medicine_id = database
            .create_medicine_with_location(&medicine(), Some("R-01"), Some("B-02"))
            .await
            .unwrap();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "LOT-1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 10,
                    cost_per_unit: Money::from_paise(100),
                    mrp_per_unit: Money::from_paise(200),
                },
                None,
            )
            .await
            .unwrap();
        let branch = database
            .create_branch(
                &BranchDraft {
                    name: "Second pharmacy".to_owned(),
                    address: "Coimbatore".to_owned(),
                    state: "Tamil Nadu".to_owned(),
                    gstin: None,
                    drug_license_number: None,
                    invoice_prefix: "B2P1".to_owned(),
                },
                &TerminalDraft {
                    name: "POS 02".to_owned(),
                    code: "POS-02".to_owned(),
                },
                None,
            )
            .await
            .unwrap();
        (directory, database, medicine_id, branch.id)
    }

    fn request(to_branch: &str, units: i64) -> StockTransferDraft {
        StockTransferDraft {
            to_branch_id: to_branch.to_owned(),
            notes: Some("Night replenishment".to_owned()),
            lines: vec![StockTransferLineDraft {
                medicine_id: String::new(),
                units,
            }],
        }
    }

    #[tokio::test]
    async fn send_receive_transfers_stock_master_location_and_movements() {
        let (_directory, database, medicine_id, branch_id) = configured().await;
        let mut draft = request(&branch_id, 4);
        draft.lines[0].medicine_id = medicine_id.clone();
        database.send_stock_transfer(&draft, None).await.unwrap();

        let source = database.medicines().await.unwrap();
        assert_eq!(source[0].units_on_hand, 6);
        let outgoing = database.stock_transfers().await.unwrap();
        assert_eq!(outgoing[0].direction, TransferDirection::Outgoing);
        assert_eq!(outgoing[0].total_units, 4);

        database
            .switch_branch(&branch_id, None, None)
            .await
            .unwrap();
        let incoming = database.stock_transfers().await.unwrap();
        assert_eq!(incoming[0].direction, TransferDirection::Incoming);
        database
            .receive_stock_transfer(&incoming[0].id, None)
            .await
            .unwrap();

        let received = database.medicines().await.unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].units_on_hand, 4);
        assert_eq!(received[0].rack.as_deref(), Some("R-01"));
        assert_eq!(received[0].bin.as_deref(), Some("B-02"));
        let history = database.mrp_history(&received[0].id).await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].source, "transfer_in");
        let after = database.stock_transfers().await.unwrap();
        assert_eq!(after[0].status_code, "received");
    }

    #[tokio::test]
    async fn destination_matching_keeps_different_manufacturers_separate() {
        let (_directory, database, medicine_id, branch_id) = configured().await;
        let mut first = request(&branch_id, 1);
        first.lines[0].medicine_id = medicine_id.clone();
        let first_id = database.send_stock_transfer(&first, None).await.unwrap();
        database
            .switch_branch(&branch_id, None, None)
            .await
            .unwrap();
        database
            .receive_stock_transfer(&first_id, None)
            .await
            .unwrap();
        database
            .switch_branch(&medicine_id, None, None)
            .await
            .unwrap_err();
        database
            .switch_branch(
                &database
                    .branches()
                    .await
                    .unwrap()
                    .iter()
                    .find(|branch| branch.id != branch_id)
                    .unwrap()
                    .id,
                None,
                None,
            )
            .await
            .unwrap();

        let mut other = medicine();
        other.manufacturer = Some("Other Labs".to_owned());
        let other_id = database.create_medicine(&other).await.unwrap();
        database
            .receive_stock(
                &other_id,
                &StockReceipt {
                    batch_number: "LOT-2".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 2,
                    cost_per_unit: Money::from_paise(100),
                    mrp_per_unit: Money::from_paise(200),
                },
                None,
            )
            .await
            .unwrap();
        let mut second = request(&branch_id, 1);
        second.lines[0].medicine_id = other_id;
        let second_id = database.send_stock_transfer(&second, None).await.unwrap();
        database
            .switch_branch(&branch_id, None, None)
            .await
            .unwrap();
        database
            .receive_stock_transfer(&second_id, None)
            .await
            .unwrap();
        let received = database.medicines().await.unwrap();
        assert_eq!(received.len(), 2);
        assert!(received.iter().any(|row| row.manufacturer.is_none()));
        assert!(
            received
                .iter()
                .any(|row| row.manufacturer.as_deref() == Some("Other Labs"))
        );
    }

    #[tokio::test]
    async fn cancel_restores_the_source_lot() {
        let (_directory, database, medicine_id, branch_id) = configured().await;
        let mut draft = request(&branch_id, 3);
        draft.lines[0].medicine_id = medicine_id.clone();
        let transfer_id = database.send_stock_transfer(&draft, None).await.unwrap();
        assert_eq!(database.medicines().await.unwrap()[0].units_on_hand, 7);
        database
            .cancel_stock_transfer(&transfer_id, None)
            .await
            .unwrap();
        assert_eq!(database.medicines().await.unwrap()[0].units_on_hand, 10);
        assert!(matches!(
            database.receive_stock_transfer(&transfer_id, None).await,
            Err(StorageError::TransferNotFound)
        ));
        let history = database.mrp_history(&medicine_id).await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].source, "receipt");
    }
}
