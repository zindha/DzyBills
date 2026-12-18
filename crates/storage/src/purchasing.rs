//! Suppliers, purchase orders, and direct bills that receive stock on posting.

use dzybills_domain::{
    BusinessDate, Money, Permission, PurchaseBillDraft, PurchaseOrderDraft, PurchaseOrderStatus,
    StockMovementKind, StockReceipt, SupplierDraft, SupplierPaymentDraft, fiscal_year_label,
    fiscal_year_start, format_purchase_order_number,
};
use sqlx::{Row, Sqlite};
use uuid::Uuid;

use super::inventory::{Movement, insert_movement, upsert_received_batch};
use super::sync::enqueue_sync_event;
use super::{BranchContext, Database, StorageError, current_timestamp};

/// An immutable receipt line on a posted supplier bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseBillLineRecord {
    /// The receipt line identity.
    pub id: String,
    /// The branch medicine identity.
    pub medicine_id: String,
    /// The current medicine master name.
    pub medicine_name: String,
    /// Total quantity received in dispensing units, including scheme free units.
    pub units: i64,
    /// Scheme free units received but not charged on the invoice.
    pub free_units: i64,
    /// Landed cost of one dispensing unit at posting.
    pub unit_cost: Money,
    /// Printed maximum retail price at posting.
    pub mrp: Money,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The expiry date in `YYYY-MM-DD` form.
    pub expiry: String,
    /// GST-inclusive goods total.
    pub line_total: Money,
    /// GST slab on the supplier invoice.
    pub gst_rate_percent: u8,
    /// Whether the supplier invoice is inter-state.
    pub inter_state: bool,
    /// Taxable value of the line.
    pub taxable: Money,
    /// Input CGST.
    pub cgst: Money,
    /// Input SGST.
    pub sgst: Money,
    /// Input IGST.
    pub igst: Money,
    /// The posting timestamp in Unix seconds.
    pub created_at: i64,
}

/// A posted supplier invoice and all of its immutable stock receipt lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseBillRecord {
    /// The bill identity.
    pub id: String,
    /// The owning tenant identity.
    pub tenant_id: String,
    /// The branch that received the stock.
    pub branch_id: String,
    /// The branch supplier identity.
    pub supplier_id: String,
    /// The current supplier trading name.
    pub supplier_name: String,
    /// The supplier's invoice number.
    pub invoice_number: String,
    /// The supplier's invoice date in `YYYY-MM-DD` form.
    pub invoice_date: String,
    /// Optional notes entered at posting.
    pub notes: Option<String>,
    /// Sum of pre-GST line totals in integer paise.
    pub total: Money,
    /// Sum of input tax.
    pub tax: Money,
    /// Taxable goods total plus input tax.
    pub grand_total: Money,
    /// The posting user, or `None` for trusted system work.
    pub created_by_user_id: Option<String>,
    /// The posting timestamp in Unix seconds.
    pub created_at: i64,
    /// The original posting timestamp; posted bills have no update API.
    pub updated_at: i64,
    /// Receipt lines in invoice entry order.
    pub lines: Vec<PurchaseBillLineRecord>,
}

/// A supplier in the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierRecord {
    /// The supplier identity.
    pub id: String,
    /// The supplier trading name.
    pub name: String,
    /// The optional contact phone.
    pub phone: Option<String>,
    /// The optional supplier GSTIN.
    pub gstin: Option<String>,
}

/// One medicine ordered on a purchase order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrderLineRecord {
    /// The medicine identity.
    pub medicine_id: String,
    /// The medicine name.
    pub medicine_name: String,
    /// Units ordered in dispensing units.
    pub units: i64,
    /// The landed cost of one dispensing unit.
    pub unit_cost: Money,
    /// The tax-exclusive order line total.
    pub line_total: Money,
}

/// A purchase order with its lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseOrderRecord {
    /// The purchase order identity.
    pub id: String,
    /// The branch purchase order number.
    pub po_number: String,
    /// The supplier identity.
    pub supplier_id: String,
    /// The supplier trading name.
    pub supplier_name: String,
    /// The stable status code.
    pub status_code: String,
    /// The optional expected delivery date in `YYYY-MM-DD` form.
    pub expected_on: Option<String>,
    /// Optional delivery instructions.
    pub notes: Option<String>,
    /// The tax-exclusive order total.
    pub total: Money,
    /// The order timestamp in Unix seconds.
    pub created_at: i64,
    /// The ordered medicines.
    pub lines: Vec<PurchaseOrderLineRecord>,
}

/// A recorded payment to a supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierPaymentRecord {
    /// The payment identity.
    pub id: String,
    /// The supplier trading name.
    pub supplier_name: String,
    /// The optional purchase order number the payment settles.
    pub po_number: Option<String>,
    /// The amount paid.
    pub amount: Money,
    /// The stable payment mode code.
    pub mode_code: String,
    /// The optional bank or UPI reference.
    pub reference: Option<String>,
    /// The payment date in `YYYY-MM-DD` form.
    pub paid_on: String,
    /// Optional notes about the payment.
    pub notes: Option<String>,
    /// The record timestamp in Unix seconds.
    pub created_at: i64,
}

impl Database {
    /// Posts a supplier invoice and receives all its stock in one transaction.
    ///
    /// Requires [`Permission::Purchase`] for an explicit actor. `None` is the
    /// trusted system context, following existing storage conventions.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] for unauthorized actors,
    /// [`StorageError::PurchaseBill`] for invalid fields or totals,
    /// [`StorageError::SupplierNotFound`] or [`StorageError::MedicineNotFound`]
    /// for foreign/missing references, [`StorageError::DuplicatePurchaseInvoice`]
    /// for a posted invoice, or an inventory/database error. Every failure rolls
    /// back bill, lines, batches, movements, audit, and the sync outbox.
    #[expect(
        clippy::too_many_lines,
        reason = "a direct purchase bill and all stock receipts form one ordered transaction"
    )]
    pub async fn post_purchase_bill(
        &self,
        draft: &PurchaseBillDraft,
        actor_user_id: Option<&str>,
    ) -> Result<PurchaseBillRecord, StorageError> {
        self.require_permission(actor_user_id, Permission::Purchase)
            .await?;
        let context = self.branch_context().await?;
        let today = self.today().await?;
        draft.validate_for(today)?;
        let total = draft.total()?;
        let tax = draft.tax_total()?;
        let grand_total = draft.grand_total()?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        if let Some(actor) = actor_user_id {
            let allowed: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND tenant_id = ? AND is_active = 1)",
            )
            .bind(actor)
            .bind(&context.tenant_id)
            .fetch_one(&mut *transaction)
            .await?;
            if !allowed {
                return Err(StorageError::Forbidden);
            }
        }
        let supplier = sqlx::query(
            "SELECT name, gstin FROM suppliers WHERE id = ? AND tenant_id = ? AND branch_id = ?",
        )
        .bind(draft.supplier_id.trim())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(supplier) = supplier else {
            return Err(StorageError::SupplierNotFound);
        };
        let supplier_name: String = supplier.try_get("name")?;
        let supplier_gstin: Option<String> = supplier.try_get("gstin")?;
        let bill_id = Uuid::new_v4().to_string();
        let inserted = sqlx::query(
            "INSERT INTO purchase_bills
                (id, tenant_id, branch_id, supplier_id, supplier_gstin, invoice_number,
                 invoice_date, total_paise, tax_paise, grand_total_paise, notes,
                 created_by_user_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(branch_id, supplier_id, invoice_number) DO NOTHING",
        )
        .bind(&bill_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.supplier_id.trim())
        .bind(supplier_gstin.as_deref())
        .bind(draft.invoice_number.trim())
        .bind(draft.invoice_date.to_iso())
        .bind(total.paise())
        .bind(tax.paise())
        .bind(grand_total.paise())
        .bind(optional_trimmed(draft.notes.as_deref()))
        .bind(actor_user_id)
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(StorageError::DuplicatePurchaseInvoice);
        }

        let mut lines = Vec::with_capacity(draft.lines.len());
        let mut sync_lines = Vec::with_capacity(draft.lines.len());
        for line in &draft.lines {
            let medicine_name: Option<String> = sqlx::query_scalar(
                "SELECT name FROM medicines
                 WHERE id = ? AND tenant_id = ? AND branch_id = ? AND is_active = 1",
            )
            .bind(line.medicine_id.trim())
            .bind(&context.tenant_id)
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
            let medicine_name = medicine_name.ok_or(StorageError::MedicineNotFound)?;
            let receipt = StockReceipt::from(line);
            let received = upsert_received_batch(
                &mut transaction,
                &context,
                line.medicine_id.trim(),
                &receipt,
                today,
                "purchase",
                Some(draft.invoice_number.trim()),
                actor_user_id,
                now,
            )
            .await?;
            insert_movement(
                &mut transaction,
                &context,
                &Movement {
                    medicine_id: line.medicine_id.trim(),
                    batch_id: &received.batch_id,
                    kind: StockMovementKind::Purchase,
                    units_delta: line.units,
                    units_after: received.units_on_hand,
                    reference: Some(draft.invoice_number.trim()),
                    actor_user_id,
                },
                now,
            )
            .await?;
            let (taxable, cgst, sgst, igst) = line.tax_breakdown()?;
            let record = PurchaseBillLineRecord {
                id: Uuid::new_v4().to_string(),
                medicine_id: line.medicine_id.trim().to_owned(),
                medicine_name,
                units: line.units,
                free_units: line.free_units,
                unit_cost: line.unit_cost,
                mrp: line.mrp,
                batch_number: received.batch_number,
                expiry: line.expiry.to_iso(),
                line_total: line.line_total()?,
                gst_rate_percent: line.gst_rate_percent,
                inter_state: line.inter_state,
                taxable,
                cgst,
                sgst,
                igst,
                created_at: now,
            };
            sqlx::query(
                "INSERT INTO purchase_bill_lines
                    (id, purchase_bill_id, medicine_id, units, free_units, unit_cost_paise, mrp_paise,
                     batch_number, expiry_date, line_total_paise, gst_rate, inter_state,
                     taxable_paise, cgst_paise, sgst_paise, igst_paise, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&record.id)
            .bind(&bill_id)
            .bind(&record.medicine_id)
            .bind(record.units)
            .bind(record.free_units)
            .bind(record.unit_cost.paise())
            .bind(record.mrp.paise())
            .bind(&record.batch_number)
            .bind(&record.expiry)
            .bind(record.line_total.paise())
            .bind(i64::from(record.gst_rate_percent))
            .bind(i64::from(record.inter_state))
            .bind(record.taxable.paise())
            .bind(record.cgst.paise())
            .bind(record.sgst.paise())
            .bind(record.igst.paise())
            .bind(now)
            .execute(&mut *transaction)
            .await?;
            sync_lines.push(serde_json::json!({
                "id": record.id, "medicine_id": record.medicine_id,
                "medicine_name": record.medicine_name, "batch_id": received.batch_id,
                "batch_number": record.batch_number, "expiry": record.expiry,
                "units": record.units, "free_units": record.free_units,
                "units_on_hand": received.units_on_hand,
                "unit_cost_paise": record.unit_cost.paise(), "mrp_paise": record.mrp.paise(),
                "line_total_paise": record.line_total.paise(),
                "gst_rate": record.gst_rate_percent,
                "inter_state": record.inter_state,
                "taxable_paise": record.taxable.paise(),
                "cgst_paise": record.cgst.paise(),
                "sgst_paise": record.sgst.paise(),
                "igst_paise": record.igst.paise(),
            }));
            lines.push(record);
        }
        let payload = serde_json::json!({
            "invoice_number": draft.invoice_number.trim(),
            "invoice_date": draft.invoice_date.to_iso(),
            "supplier_id": draft.supplier_id.trim(), "supplier_name": supplier_name,
            "notes": optional_trimmed(draft.notes.as_deref()), "total_paise": total.paise(),
            "tax_paise": tax.paise(), "grand_total_paise": grand_total.paise(),
            "created_by_user_id": actor_user_id, "created_at": now,
            "finalized": true, "lines": sync_lines,
        })
        .to_string();
        super::inventory::record_audit(
            &mut *transaction,
            &context,
            "PURCHASE_BILL_POSTED",
            "purchase_bill",
            &bill_id,
            &payload,
            actor_user_id,
            now,
        )
        .await?;
        enqueue_sync_event(
            &mut transaction,
            &context,
            "purchase_bill",
            &bill_id,
            "create",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(PurchaseBillRecord {
            id: bill_id,
            tenant_id: context.tenant_id,
            branch_id: context.branch_id,
            supplier_id: draft.supplier_id.trim().to_owned(),
            supplier_name,
            invoice_number: draft.invoice_number.trim().to_owned(),
            invoice_date: draft.invoice_date.to_iso(),
            notes: optional_trimmed(draft.notes.as_deref()),
            total,
            tax,
            grand_total,
            created_by_user_id: actor_user_id.map(str::to_owned),
            created_at: now,
            updated_at: now,
            lines,
        })
    }

    /// Loads the newest posted bills and their lines in the active branch.
    ///
    /// `limit` is clamped to 1–100. Equal timestamps use insertion order, newest
    /// first; receipt lines retain invoice entry order.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding, or a database
    /// error when bill history cannot be read.
    pub async fn purchase_bills(
        &self,
        limit: i64,
    ) -> Result<Vec<PurchaseBillRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT b.*, s.name AS supplier_name FROM purchase_bills b
             JOIN suppliers s ON s.id = b.supplier_id AND s.tenant_id = b.tenant_id
                 AND s.branch_id = b.branch_id
             WHERE b.tenant_id = ? AND b.branch_id = ?
             ORDER BY b.created_at DESC, b.rowid DESC LIMIT ?",
        )
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await?;
        let mut bills = Vec::with_capacity(rows.len());
        for row in rows {
            let bill_id: String = row.try_get("id")?;
            let line_rows = sqlx::query(
                "SELECT l.*, m.name AS medicine_name FROM purchase_bill_lines l
                 JOIN medicines m ON m.id = l.medicine_id AND m.tenant_id = ? AND m.branch_id = ?
                 WHERE l.purchase_bill_id = ? ORDER BY l.rowid",
            )
            .bind(&context.tenant_id)
            .bind(&context.branch_id)
            .bind(&bill_id)
            .fetch_all(&self.pool)
            .await?;
            let lines = line_rows
                .iter()
                .map(|line| {
                    Ok(PurchaseBillLineRecord {
                        id: line.try_get("id")?,
                        medicine_id: line.try_get("medicine_id")?,
                        medicine_name: line.try_get("medicine_name")?,
                        units: line.try_get("units")?,
                        free_units: line.try_get("free_units")?,
                        unit_cost: Money::from_paise(line.try_get("unit_cost_paise")?),
                        mrp: Money::from_paise(line.try_get("mrp_paise")?),
                        batch_number: line.try_get("batch_number")?,
                        expiry: line.try_get("expiry_date")?,
                        line_total: Money::from_paise(line.try_get("line_total_paise")?),
                        gst_rate_percent: u8::try_from(line.try_get::<i64, _>("gst_rate")?)
                            .map_err(|_| StorageError::InventoryInconsistent)?,
                        inter_state: line.try_get::<i64, _>("inter_state")? == 1,
                        taxable: Money::from_paise(line.try_get("taxable_paise")?),
                        cgst: Money::from_paise(line.try_get("cgst_paise")?),
                        sgst: Money::from_paise(line.try_get("sgst_paise")?),
                        igst: Money::from_paise(line.try_get("igst_paise")?),
                        created_at: line.try_get("created_at")?,
                    })
                })
                .collect::<Result<Vec<_>, StorageError>>()?;
            bills.push(PurchaseBillRecord {
                id: bill_id,
                tenant_id: row.try_get("tenant_id")?,
                branch_id: row.try_get("branch_id")?,
                supplier_id: row.try_get("supplier_id")?,
                supplier_name: row.try_get("supplier_name")?,
                invoice_number: row.try_get("invoice_number")?,
                invoice_date: row.try_get("invoice_date")?,
                notes: row.try_get("notes")?,
                total: Money::from_paise(row.try_get("total_paise")?),
                tax: Money::from_paise(row.try_get("tax_paise")?),
                grand_total: Money::from_paise(row.try_get("grand_total_paise")?),
                created_by_user_id: row.try_get("created_by_user_id")?,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
                lines,
            });
        }
        Ok(bills)
    }

    /// Adds a supplier to the branch.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::NotConfigured`] before
    /// onboarding, or a database error.
    pub async fn create_supplier(&self, draft: &SupplierDraft) -> Result<String, StorageError> {
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let supplier_id = Uuid::new_v4().to_string();
        let mut transaction = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO suppliers
                (id, tenant_id, branch_id, name, phone, gstin, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&supplier_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.name.trim())
        .bind(optional_trimmed(draft.phone.as_deref()))
        .bind(optional_trimmed(draft.gstin.as_deref()))
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        let payload = serde_json::json!({
            "supplier_id": supplier_id,
            "name": draft.name.trim(),
            "phone": optional_trimmed(draft.phone.as_deref()),
            "gstin": optional_trimmed(draft.gstin.as_deref()),
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "supplier",
            &supplier_id,
            "create",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;

        record_audit(
            &self.pool,
            &context,
            "SUPPLIER_CREATED",
            "supplier",
            &supplier_id,
            &format!(r#"{{"supplier_id":"{supplier_id}"}}"#),
            None,
            now,
        )
        .await?;

        Ok(supplier_id)
    }

    /// Loads the active suppliers in the branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the suppliers cannot be read.
    pub async fn suppliers(&self) -> Result<Vec<SupplierRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT id, name, phone, gstin FROM suppliers
             WHERE branch_id = ?
             ORDER BY name, id",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                Ok(SupplierRecord {
                    id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    phone: row.try_get("phone")?,
                    gstin: row.try_get("gstin")?,
                })
            })
            .collect()
    }

    /// Creates a purchase order with its lines.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::SupplierNotFound`] for an
    /// unknown supplier, [`StorageError::MedicineNotFound`] for an unknown
    /// medicine, or a database error.
    #[expect(
        clippy::too_many_lines,
        reason = "a purchase order is one atomic transaction with ordered writes"
    )]
    pub async fn create_purchase_order(
        &self,
        draft: &PurchaseOrderDraft,
        actor_user_id: Option<&str>,
    ) -> Result<PurchaseOrderRecord, StorageError> {
        draft.validate()?;
        let context = self.branch_context().await?;
        let today = self.today().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let supplier = sqlx::query("SELECT name FROM suppliers WHERE id = ? AND branch_id = ?")
            .bind(draft.supplier_id.trim())
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
        let Some(supplier) = supplier else {
            return Err(StorageError::SupplierNotFound);
        };
        let supplier_name: String = supplier.try_get("name")?;

        let mut line_records = Vec::with_capacity(draft.lines.len());
        let mut total_paise = 0_i64;
        for line in &draft.lines {
            let medicine = sqlx::query(
                "SELECT name FROM medicines
                 WHERE id = ? AND branch_id = ? AND is_active = 1",
            )
            .bind(line.medicine_id.trim())
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
            let Some(medicine) = medicine else {
                return Err(StorageError::MedicineNotFound);
            };
            let line_total = line
                .units
                .checked_mul(line.unit_cost.paise())
                .ok_or(StorageError::InventoryInconsistent)?;
            total_paise = total_paise
                .checked_add(line_total)
                .ok_or(StorageError::InventoryInconsistent)?;
            line_records.push(PurchaseOrderLineRecord {
                medicine_id: line.medicine_id.trim().to_owned(),
                medicine_name: medicine.try_get("name")?,
                units: line.units,
                unit_cost: line.unit_cost,
                line_total: Money::from_paise(line_total),
            });
        }

        let fiscal_year = fiscal_year_label(fiscal_year_start(today));
        let sequence: i64 = sqlx::query_scalar(
            "INSERT INTO purchase_counters (branch_id, fiscal_year, next_sequence)
             VALUES (?, ?, 1)
             ON CONFLICT(branch_id, fiscal_year) DO UPDATE SET next_sequence = next_sequence + 1
             RETURNING next_sequence",
        )
        .bind(&context.branch_id)
        .bind(&fiscal_year)
        .fetch_one(&mut *transaction)
        .await?;
        let po_number = format_purchase_order_number(today, sequence)?;

        let order_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO purchase_orders
                (id, tenant_id, branch_id, supplier_id, po_number, fiscal_year, status,
                 expected_on, notes, created_by_user_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 'open', ?, ?, ?, ?, ?)",
        )
        .bind(&order_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.supplier_id.trim())
        .bind(&po_number)
        .bind(&fiscal_year)
        .bind(draft.expected_on.map(BusinessDate::to_iso))
        .bind(optional_trimmed(draft.notes.as_deref()))
        .bind(actor_user_id)
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        for line in &line_records {
            sqlx::query(
                "INSERT INTO purchase_order_lines
                    (id, purchase_order_id, medicine_id, units, unit_cost_paise, created_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&order_id)
            .bind(&line.medicine_id)
            .bind(line.units)
            .bind(line.unit_cost.paise())
            .bind(now)
            .execute(&mut *transaction)
            .await?;
        }

        record_audit(
            &mut *transaction,
            &context,
            "PURCHASE_ORDER_CREATED",
            "purchase_order",
            &order_id,
            &format!(r#"{{"po_number":"{po_number}"}}"#),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(PurchaseOrderRecord {
            id: order_id,
            po_number,
            supplier_id: draft.supplier_id.trim().to_owned(),
            supplier_name,
            status_code: PurchaseOrderStatus::Open.code().to_owned(),
            expected_on: draft.expected_on.map(BusinessDate::to_iso),
            notes: optional_trimmed(draft.notes.as_deref()),
            total: Money::from_paise(total_paise),
            created_at: now,
            lines: line_records,
        })
    }

    /// Loads the newest purchase orders with their lines.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the orders cannot be read.
    pub async fn purchase_orders(&self) -> Result<Vec<PurchaseOrderRecord>, StorageError> {
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT o.id, o.po_number, o.supplier_id, s.name AS supplier_name, o.status,
                    o.expected_on, o.notes, o.created_at
             FROM purchase_orders o
             JOIN suppliers s ON s.id = o.supplier_id
             WHERE o.branch_id = ?
             ORDER BY o.created_at DESC, o.po_number DESC
             LIMIT 100",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;

        let mut orders = Vec::with_capacity(rows.len());
        for row in rows {
            let order_id: String = row.try_get("id")?;
            let lines = self.purchase_order_lines(&order_id).await?;
            let total = lines.iter().fold(0_i64, |sum, line| {
                sum.saturating_add(line.line_total.paise())
            });
            orders.push(PurchaseOrderRecord {
                id: order_id,
                po_number: row.try_get("po_number")?,
                supplier_id: row.try_get("supplier_id")?,
                supplier_name: row.try_get("supplier_name")?,
                status_code: row.try_get("status")?,
                expected_on: row.try_get("expected_on")?,
                notes: row.try_get("notes")?,
                total: Money::from_paise(total),
                created_at: row.try_get("created_at")?,
                lines,
            });
        }

        Ok(orders)
    }

    /// Marks an open purchase order as received.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::PurchaseOrderNotFound`] for an unknown order and
    /// [`StorageError::PurchaseOrderClosed`] when it is no longer open.
    pub async fn close_purchase_order(
        &self,
        purchase_order_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.set_purchase_order_status(
            purchase_order_id,
            PurchaseOrderStatus::Received,
            "PURCHASE_ORDER_RECEIVED",
            actor_user_id,
        )
        .await
    }

    /// Cancels an open purchase order.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::PurchaseOrderNotFound`] for an unknown order and
    /// [`StorageError::PurchaseOrderClosed`] when it is no longer open.
    pub async fn cancel_purchase_order(
        &self,
        purchase_order_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.set_purchase_order_status(
            purchase_order_id,
            PurchaseOrderStatus::Cancelled,
            "PURCHASE_ORDER_CANCELLED",
            actor_user_id,
        )
        .await
    }

    async fn set_purchase_order_status(
        &self,
        purchase_order_id: &str,
        status: PurchaseOrderStatus,
        event_type: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let row = sqlx::query(
            "SELECT status FROM purchase_orders WHERE id = ? AND branch_id = ? LIMIT 1",
        )
        .bind(purchase_order_id)
        .bind(&context.branch_id)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(row) = row else {
            return Err(StorageError::PurchaseOrderNotFound);
        };
        let current: String = row.try_get("status")?;
        if current != PurchaseOrderStatus::Open.code() {
            return Err(StorageError::PurchaseOrderClosed);
        }

        sqlx::query("UPDATE purchase_orders SET status = ?, updated_at = ? WHERE id = ?")
            .bind(status.code())
            .bind(now)
            .bind(purchase_order_id)
            .execute(&mut *transaction)
            .await?;
        record_audit(
            &mut *transaction,
            &context,
            event_type,
            "purchase_order",
            purchase_order_id,
            &format!(r#"{{"status":"{}"}}"#, status.code()),
            actor_user_id,
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(())
    }

    /// Records a payment to a supplier, optionally against a purchase order.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::SupplierNotFound`] for an
    /// unknown supplier, [`StorageError::PurchaseOrderNotFound`] for an unknown
    /// order, or a database error.
    pub async fn record_supplier_payment(
        &self,
        draft: &SupplierPaymentDraft,
        actor_user_id: Option<&str>,
    ) -> Result<SupplierPaymentRecord, StorageError> {
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let supplier = sqlx::query("SELECT name FROM suppliers WHERE id = ? AND branch_id = ?")
            .bind(draft.supplier_id.trim())
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
        let Some(supplier) = supplier else {
            return Err(StorageError::SupplierNotFound);
        };
        let supplier_name: String = supplier.try_get("name")?;

        let po_number = supplier_payment_po_number(&mut transaction, &context, draft).await?;

        let payment_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO supplier_payments
                (id, tenant_id, branch_id, supplier_id, purchase_order_id, amount_paise,
                 mode, reference, paid_on, notes, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&payment_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.supplier_id.trim())
        .bind(
            draft
                .purchase_order_id
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty()),
        )
        .bind(draft.amount.paise())
        .bind(draft.mode.code())
        .bind(optional_trimmed(draft.reference.as_deref()))
        .bind(draft.paid_on.to_iso())
        .bind(optional_trimmed(draft.notes.as_deref()))
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        record_audit(
            &mut *transaction,
            &context,
            "SUPPLIER_PAYMENT_RECORDED",
            "supplier_payment",
            &payment_id,
            &format!(
                r#"{{"amount_paise":{},"mode":"{}"}}"#,
                draft.amount.paise(),
                draft.mode.code()
            ),
            actor_user_id,
            now,
        )
        .await?;
        enqueue_supplier_payment(
            &mut transaction,
            &context,
            draft,
            &payment_id,
            po_number.as_deref(),
            now,
        )
        .await?;
        transaction.commit().await?;

        Ok(SupplierPaymentRecord {
            id: payment_id,
            supplier_name,
            po_number,
            amount: draft.amount,
            mode_code: draft.mode.code().to_owned(),
            reference: optional_trimmed(draft.reference.as_deref()),
            paid_on: draft.paid_on.to_iso(),
            notes: optional_trimmed(draft.notes.as_deref()),
            created_at: now,
        })
    }

    /// Loads the newest supplier payments.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the payments cannot be read.
    pub async fn supplier_payments(
        &self,
        limit: i64,
    ) -> Result<Vec<SupplierPaymentRecord>, StorageError> {
        let context = self.branch_context().await?;
        let limit = limit.clamp(1, 100);
        let rows = sqlx::query(
            "SELECT p.id, s.name AS supplier_name, o.po_number, p.amount_paise, p.mode,
                    p.reference, p.paid_on, p.notes, p.created_at
             FROM supplier_payments p
             JOIN suppliers s ON s.id = p.supplier_id
             LEFT JOIN purchase_orders o ON o.id = p.purchase_order_id
             WHERE p.branch_id = ?
             ORDER BY p.created_at DESC, p.id DESC
             LIMIT ?",
        )
        .bind(&context.branch_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                Ok(SupplierPaymentRecord {
                    id: row.try_get("id")?,
                    supplier_name: row.try_get("supplier_name")?,
                    po_number: row.try_get("po_number")?,
                    amount: Money::from_paise(row.try_get("amount_paise")?),
                    mode_code: row.try_get("mode")?,
                    reference: row.try_get("reference")?,
                    paid_on: row.try_get("paid_on")?,
                    notes: row.try_get("notes")?,
                    created_at: row.try_get("created_at")?,
                })
            })
            .collect()
    }

    async fn purchase_order_lines(
        &self,
        purchase_order_id: &str,
    ) -> Result<Vec<PurchaseOrderLineRecord>, StorageError> {
        let rows = sqlx::query(
            "SELECT l.medicine_id, m.name AS medicine_name, l.units, l.unit_cost_paise
             FROM purchase_order_lines l
             JOIN medicines m ON m.id = l.medicine_id
             WHERE l.purchase_order_id = ?
             ORDER BY m.name, l.id",
        )
        .bind(purchase_order_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| {
                let units: i64 = row.try_get("units")?;
                let unit_cost = Money::from_paise(row.try_get("unit_cost_paise")?);
                Ok(PurchaseOrderLineRecord {
                    medicine_id: row.try_get("medicine_id")?,
                    medicine_name: row.try_get("medicine_name")?,
                    units,
                    unit_cost,
                    line_total: Money::from_paise(
                        units
                            .checked_mul(unit_cost.paise())
                            .ok_or(StorageError::InventoryInconsistent)?,
                    ),
                })
            })
            .collect()
    }
}

async fn supplier_payment_po_number(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    draft: &SupplierPaymentDraft,
) -> Result<Option<String>, StorageError> {
    let Some(purchase_order_id) = draft
        .purchase_order_id
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Ok(None);
    };
    let row = sqlx::query(
        "SELECT po_number FROM purchase_orders
         WHERE id = ? AND branch_id = ? AND supplier_id = ?
         LIMIT 1",
    )
    .bind(purchase_order_id)
    .bind(&context.branch_id)
    .bind(draft.supplier_id.trim())
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(row) = row else {
        return Err(StorageError::PurchaseOrderNotFound);
    };
    Ok(Some(row.try_get::<String, _>("po_number")?))
}

async fn enqueue_supplier_payment(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    draft: &SupplierPaymentDraft,
    payment_id: &str,
    po_number: Option<&str>,
    now: i64,
) -> Result<(), StorageError> {
    let payload = serde_json::json!({
        "supplier_id": draft.supplier_id.trim(),
        "purchase_order_id": draft.purchase_order_id.as_deref().map(str::trim).filter(|value| !value.is_empty()),
        "po_number": po_number,
        "amount_paise": draft.amount.paise(),
        "mode": draft.mode.code(),
        "reference": optional_trimmed(draft.reference.as_deref()),
        "paid_on": draft.paid_on.to_iso(),
        "notes": optional_trimmed(draft.notes.as_deref()),
        "created_at": now,
    })
    .to_string();
    enqueue_sync_event(
        transaction,
        context,
        "supplier_payment",
        payment_id,
        "create",
        &payload,
        now,
    )
    .await
}

fn optional_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
#[expect(
    clippy::items_after_test_module,
    reason = "shared audit helper stays next to its callers"
)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DrugSchedule, MedicineDraft, Money, PackConfiguration, PurchaseOrderDraft,
        PurchaseOrderLineDraft, SupplierDraft, SupplierPaymentDraft, SupplierPaymentMode,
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

    fn medicine_draft(name: &str, barcode: &str) -> MedicineDraft {
        MedicineDraft {
            name: name.to_owned(),
            generic_name: Some(name.to_owned()),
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
            barcode: Some(barcode.to_owned()),
        }
    }

    fn supplier_draft() -> SupplierDraft {
        SupplierDraft {
            name: "Chennai Pharma Distributors".to_owned(),
            phone: Some("9876543210".to_owned()),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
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
    async fn suppliers_are_created_and_listed() {
        let (_directory, database) = configured_database().await;

        let supplier_id = database.create_supplier(&supplier_draft()).await.unwrap();
        let suppliers = database.suppliers().await.unwrap();

        assert_eq!(suppliers.len(), 1);
        assert_eq!(suppliers[0].id, supplier_id);
        assert_eq!(suppliers[0].name, "Chennai Pharma Distributors");
        assert_eq!(suppliers[0].phone.as_deref(), Some("9876543210"));
    }

    #[tokio::test]
    async fn purchase_bill_schema_is_migrated() {
        let (_directory, database) = configured_database().await;
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
             AND name IN ('purchase_bills', 'purchase_bill_lines')",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn purchase_orders_record_lines_and_number_sequentially() {
        let (_directory, database) = configured_database().await;
        let supplier_id = database.create_supplier(&supplier_draft()).await.unwrap();
        let medicine_id = database
            .create_medicine(&medicine_draft("Paracetamol 500", "8901234567890"))
            .await
            .unwrap();
        let draft = PurchaseOrderDraft {
            supplier_id: supplier_id.clone(),
            expected_on: Some(BusinessDate::parse("2999-12-05").unwrap()),
            notes: Some("Deliver before noon".to_owned()),
            lines: vec![PurchaseOrderLineDraft {
                medicine_id: medicine_id.clone(),
                units: 100,
                unit_cost: Money::from_paise(12_500),
            }],
        };

        let first = database.create_purchase_order(&draft, None).await.unwrap();
        let second = database.create_purchase_order(&draft, None).await.unwrap();

        assert!(first.po_number.starts_with("PO/"));
        assert!(first.po_number.ends_with("/0001"));
        assert!(second.po_number.ends_with("/0002"));
        assert_eq!(first.supplier_name, "Chennai Pharma Distributors");
        assert_eq!(first.status_code, "open");
        assert_eq!(first.total, Money::from_paise(1_250_000));
        assert_eq!(first.lines.len(), 1);
        assert_eq!(first.lines[0].medicine_id, medicine_id);
        assert_eq!(first.lines[0].units, 100);
        assert_eq!(first.lines[0].line_total, Money::from_paise(1_250_000));

        let orders = database.purchase_orders().await.unwrap();
        assert_eq!(orders.len(), 2);
        assert_eq!(orders[0].po_number, second.po_number);
    }

    #[tokio::test]
    async fn purchase_orders_close_once() {
        let (_directory, database) = configured_database().await;
        let supplier_id = database.create_supplier(&supplier_draft()).await.unwrap();
        let medicine_id = database
            .create_medicine(&medicine_draft("Paracetamol 500", "8901234567890"))
            .await
            .unwrap();
        let draft = PurchaseOrderDraft {
            supplier_id,
            expected_on: None,
            notes: None,
            lines: vec![PurchaseOrderLineDraft {
                medicine_id,
                units: 10,
                unit_cost: Money::from_paise(500),
            }],
        };
        let order = database.create_purchase_order(&draft, None).await.unwrap();

        database
            .close_purchase_order(&order.id, None)
            .await
            .unwrap();
        let orders = database.purchase_orders().await.unwrap();
        assert_eq!(orders[0].status_code, "received");

        let second_close = database.close_purchase_order(&order.id, None).await;
        assert!(matches!(
            second_close,
            Err(StorageError::PurchaseOrderClosed)
        ));
    }

    #[tokio::test]
    async fn purchase_orders_can_be_cancelled() {
        let (_directory, database) = configured_database().await;
        let supplier_id = database.create_supplier(&supplier_draft()).await.unwrap();
        let medicine_id = database
            .create_medicine(&medicine_draft("Paracetamol 500", "8901234567890"))
            .await
            .unwrap();
        let draft = PurchaseOrderDraft {
            supplier_id,
            expected_on: None,
            notes: None,
            lines: vec![PurchaseOrderLineDraft {
                medicine_id,
                units: 10,
                unit_cost: Money::from_paise(500),
            }],
        };
        let order = database.create_purchase_order(&draft, None).await.unwrap();

        database
            .cancel_purchase_order(&order.id, None)
            .await
            .unwrap();

        let orders = database.purchase_orders().await.unwrap();
        assert_eq!(orders[0].status_code, "cancelled");
    }

    #[tokio::test]
    async fn an_unknown_supplier_is_rejected() {
        let (_directory, database) = configured_database().await;
        let medicine_id = database
            .create_medicine(&medicine_draft("Paracetamol 500", "8901234567890"))
            .await
            .unwrap();
        let draft = PurchaseOrderDraft {
            supplier_id: "missing-supplier".to_owned(),
            expected_on: None,
            notes: None,
            lines: vec![PurchaseOrderLineDraft {
                medicine_id,
                units: 10,
                unit_cost: Money::from_paise(500),
            }],
        };

        let result = database.create_purchase_order(&draft, None).await;

        assert!(matches!(result, Err(StorageError::SupplierNotFound)));
    }

    #[tokio::test]
    async fn supplier_payments_are_recorded_against_orders() {
        let (_directory, database) = configured_database().await;
        let supplier_id = database.create_supplier(&supplier_draft()).await.unwrap();
        let medicine_id = database
            .create_medicine(&medicine_draft("Paracetamol 500", "8901234567890"))
            .await
            .unwrap();
        let order = database
            .create_purchase_order(
                &PurchaseOrderDraft {
                    supplier_id: supplier_id.clone(),
                    expected_on: None,
                    notes: None,
                    lines: vec![PurchaseOrderLineDraft {
                        medicine_id,
                        units: 100,
                        unit_cost: Money::from_paise(12_500),
                    }],
                },
                None,
            )
            .await
            .unwrap();

        let payment = database
            .record_supplier_payment(
                &SupplierPaymentDraft {
                    supplier_id,
                    purchase_order_id: Some(order.id.clone()),
                    amount: Money::from_paise(1_250_000),
                    mode: SupplierPaymentMode::Bank,
                    reference: Some("NEFT-8821".to_owned()),
                    paid_on: BusinessDate::parse("2026-11-28").unwrap(),
                    notes: None,
                },
                None,
            )
            .await
            .unwrap();

        assert_eq!(payment.po_number.as_deref(), Some(order.po_number.as_str()));
        assert_eq!(payment.amount, Money::from_paise(1_250_000));
        assert_eq!(payment.mode_code, "bank");
        assert_eq!(payment.reference.as_deref(), Some("NEFT-8821"));

        let payments = database.supplier_payments(10).await.unwrap();
        assert_eq!(payments.len(), 1);
        assert_eq!(payments[0].supplier_name, "Chennai Pharma Distributors");
    }

    #[tokio::test]
    async fn payments_to_unknown_suppliers_are_rejected() {
        let (_directory, database) = configured_database().await;

        let result = database
            .record_supplier_payment(
                &SupplierPaymentDraft {
                    supplier_id: "missing-supplier".to_owned(),
                    purchase_order_id: None,
                    amount: Money::from_paise(500),
                    mode: SupplierPaymentMode::Cash,
                    reference: None,
                    paid_on: BusinessDate::parse("2026-11-28").unwrap(),
                    notes: None,
                },
                None,
            )
            .await;

        assert!(matches!(result, Err(StorageError::SupplierNotFound)));
        assert!(database.supplier_payments(10).await.unwrap().is_empty());
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "audit rows carry the full event context"
)]
async fn record_audit(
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
    .bind(payload_json)
    .bind(occurred_at)
    .execute(executor)
    .await?;
    Ok(())
}
