//! Customer returns and credit notes against completed bills.

use dzybills_domain::{
    BillingError, GstSplit, LineTotals, Money, StockMovementKind, SupplyType,
    format_credit_note_number, invoice_totals, tax_inclusive_line_with_split,
};
use sqlx::Row;
use uuid::Uuid;

use super::billing::{InvoiceRecord, tender_share_cumulative};
use super::inventory::{Movement, insert_movement};
use super::sync::enqueue_sync_event;
use super::{Database, StorageError, current_timestamp};

/// One bill line with its remaining returnable quantity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceDetailLine {
    /// The invoice line identity used for returns.
    pub id: String,
    /// The medicine name captured on the bill.
    pub medicine_name: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The batch expiry in `YYYY-MM-DD` form.
    pub expiry: String,
    /// Units sold on the line.
    pub sold_units: i64,
    /// Units already returned from the line.
    pub returned_units: i64,
    /// Units that can still be returned.
    pub returnable_units: i64,
    /// The unit price charged.
    pub unit_price: Money,
    /// The original discount in basis points.
    pub discount_bp: u16,
    /// The discount amount on the original allocated line.
    pub discount: Money,
    /// The GST slab in percent.
    pub gst_rate_percent: i64,
    /// The integrated GST stored on the original line.
    pub igst: Money,
    /// The line total.
    pub total: Money,
}

/// A completed bill with the lines available for return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceDetail {
    /// The invoice header.
    pub invoice: InvoiceRecord,
    /// The bill lines and their return state.
    pub lines: Vec<InvoiceDetailLine>,
}

/// A recorded customer return with its refund totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesReturnRecord {
    /// The credit note number.
    pub credit_note_number: String,
    /// The bill the return belongs to.
    pub invoice_number: String,
    /// The medicine returned.
    pub medicine_name: String,
    /// Units returned.
    pub units: i64,
    /// The taxable value refunded.
    pub taxable: Money,
    /// The central GST refunded.
    pub cgst: Money,
    /// The state GST refunded.
    pub sgst: Money,
    /// The integrated GST refunded.
    pub igst: Money,
    /// The whole-rupee adjustment on the refund.
    pub round_off: Money,
    /// The refund payable to the customer.
    pub total: Money,
}

impl Database {
    /// Loads a bill by its invoice number with the returnable line quantities.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the bill cannot be read.
    pub async fn invoice_by_number(
        &self,
        invoice_number: &str,
    ) -> Result<Option<InvoiceDetail>, StorageError> {
        let context = self.branch_context().await?;
        let invoice_number = invoice_number.trim();
        let row = sqlx::query(
            "SELECT i.id, i.invoice_number, i.customer_name, i.doctor_name, i.payment_mode,
                    i.taxable_paise, i.cgst_paise, i.sgst_paise, i.igst_paise,
                    i.round_off_paise, i.total_paise, i.created_at, i.discount_bp, i.discount_paise,
                    i.loyalty_points_earned, i.loyalty_points_redeemed,
                    i.loyalty_discount_paise,
                    (SELECT COUNT(*) FROM invoice_lines l WHERE l.invoice_id = i.id) AS line_count
             FROM invoices i
             WHERE i.branch_id = ? AND i.invoice_number = ?
             LIMIT 1",
        )
        .bind(&context.branch_id)
        .bind(invoice_number)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };

        let mut invoice = InvoiceRecord {
            id: row.try_get("id")?,
            invoice_number: row.try_get("invoice_number")?,
            customer_name: row.try_get("customer_name")?,
            doctor_name: row.try_get("doctor_name")?,
            payment_mode_code: row.try_get("payment_mode")?,
            taxable: Money::from_paise(row.try_get("taxable_paise")?),
            gross: Money::from_paise(
                row.try_get::<i64, _>("total_paise")?
                    + row.try_get::<i64, _>("loyalty_discount_paise")?
                    - row.try_get::<i64, _>("round_off_paise")?
                    + row.try_get::<i64, _>("discount_paise")?,
            ),
            discount: Money::from_paise(row.try_get("discount_paise")?),
            discount_bp: u16::try_from(row.try_get::<i64, _>("discount_bp")?)
                .map_err(|_| StorageError::InventoryInconsistent)?,
            cgst: Money::from_paise(row.try_get("cgst_paise")?),
            sgst: Money::from_paise(row.try_get("sgst_paise")?),
            igst: Money::from_paise(row.try_get("igst_paise")?),
            round_off: Money::from_paise(row.try_get("round_off_paise")?),
            total: Money::from_paise(row.try_get("total_paise")?),
            loyalty_points_earned: row.try_get("loyalty_points_earned")?,
            loyalty_points_redeemed: row.try_get("loyalty_points_redeemed")?,
            loyalty_discount: Money::from_paise(row.try_get("loyalty_discount_paise")?),
            created_at: row.try_get("created_at")?,
            line_count: row.try_get("line_count")?,
            tenders: Vec::new(),
        };
        invoice.tenders = super::billing::tenders_for_invoice(&self.pool, &invoice.id).await?;

        let line_rows = sqlx::query(
            "SELECT l.id, l.medicine_name, l.batch_number, l.expiry_date, l.units,
                    l.free_units, l.unit_price_paise, l.gst_rate, l.line_total_paise,
                    l.igst_paise, l.discount_bp, l.discount_paise,
                    COALESCE((SELECT SUM(rl.units) FROM sales_return_lines rl
                              WHERE rl.invoice_line_id = l.id), 0) AS returned_units
             FROM invoice_lines l
             WHERE l.invoice_id = ?
             ORDER BY l.medicine_name, l.batch_number",
        )
        .bind(&invoice.id)
        .fetch_all(&self.pool)
        .await?;

        let lines = line_rows
            .iter()
            .map(|row| {
                let sold_units: i64 =
                    row.try_get::<i64, _>("units")? - row.try_get::<i64, _>("free_units")?;
                let returned_units: i64 = row.try_get("returned_units")?;
                Ok(InvoiceDetailLine {
                    id: row.try_get("id")?,
                    medicine_name: row.try_get("medicine_name")?,
                    batch_number: row.try_get("batch_number")?,
                    expiry: row.try_get("expiry_date")?,
                    sold_units,
                    returned_units,
                    returnable_units: sold_units.saturating_sub(returned_units),
                    unit_price: Money::from_paise(row.try_get("unit_price_paise")?),
                    discount_bp: u16::try_from(row.try_get::<i64, _>("discount_bp")?)
                        .map_err(|_| StorageError::InventoryInconsistent)?,
                    discount: Money::from_paise(row.try_get("discount_paise")?),
                    gst_rate_percent: row.try_get("gst_rate")?,
                    igst: Money::from_paise(row.try_get("igst_paise")?),
                    total: Money::from_paise(row.try_get("line_total_paise")?),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;

        Ok(Some(InvoiceDetail { invoice, lines }))
    }

    /// Records a customer return, restores stock, and issues a credit note.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvoiceLineNotFound`] for an unknown bill line,
    /// [`StorageError::Billing`] when the quantity exceeds what remains
    /// returnable, or a database error.
    #[expect(
        clippy::too_many_lines,
        reason = "a return is one atomic transaction with ordered stock writes"
    )]
    pub async fn create_sales_return(
        &self,
        invoice_number: &str,
        invoice_line_id: &str,
        units: i64,
        reason: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<SalesReturnRecord, StorageError> {
        if units <= 0 {
            return Err(BillingError::InvalidQuantity.into());
        }

        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;

        let row = sqlx::query(
            "SELECT l.invoice_id, l.medicine_id, l.batch_id, l.medicine_name, l.units,
                    l.free_units, l.unit_price_paise, l.gst_rate, i.invoice_number, l.discount_bp,
                    l.line_total_paise, l.igst_paise, l.discount_paise AS line_discount_paise,
                    i.discount_paise AS invoice_discount_paise,
                    i.customer_id, i.payment_mode, i.total_paise, i.supply_type,
                    i.loyalty_discount_paise, i.loyalty_points_earned,
                    i.loyalty_points_redeemed,
                    COALESCE((SELECT SUM(sr.total_paise) FROM sales_returns sr
                              WHERE sr.invoice_id = i.id), 0) AS refunded_paise,
                    COALESCE((SELECT SUM(rl.line_total_paise) FROM sales_return_lines rl
                              JOIN sales_returns sr ON sr.id = rl.sales_return_id
                              WHERE sr.invoice_id = i.id), 0) AS returned_net_paise,
                    COALESCE((SELECT SUM(rl.units) FROM sales_return_lines rl
                              WHERE rl.invoice_line_id = l.id), 0) AS returned_units
             FROM invoice_lines l
             JOIN invoices i ON i.id = l.invoice_id
             WHERE l.id = ? AND i.branch_id = ? AND i.invoice_number = ?
             LIMIT 1",
        )
        .bind(invoice_line_id)
        .bind(&context.branch_id)
        .bind(invoice_number.trim())
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(row) = row else {
            return Err(StorageError::InvoiceLineNotFound);
        };

        let invoice_id: String = row.try_get("invoice_id")?;
        let medicine_id: String = row.try_get("medicine_id")?;
        let batch_id: String = row.try_get("batch_id")?;
        let medicine_name: String = row.try_get("medicine_name")?;
        let sold_units: i64 =
            row.try_get::<i64, _>("units")? - row.try_get::<i64, _>("free_units")?;
        let returned_units: i64 = row.try_get("returned_units")?;
        let unit_price = Money::from_paise(row.try_get("unit_price_paise")?);
        let gst_rate: i64 = row.try_get("gst_rate")?;
        let gst_rate_percent =
            u8::try_from(gst_rate).map_err(|_| StorageError::InventoryInconsistent)?;
        let supply_type: String = row.try_get("supply_type")?;
        let zero_rated = SupplyType::from_code(&supply_type).is_some_and(SupplyType::is_zero_rated);
        let inter_state: i64 = row.try_get("igst_paise")?;
        let split_kind = if zero_rated {
            GstSplit::ZeroRated
        } else if inter_state > 0 {
            GstSplit::InterState
        } else {
            GstSplit::IntraState
        };
        let returnable_units = sold_units.saturating_sub(returned_units);
        if units > returnable_units {
            return Err(BillingError::ReturnExceedsSold {
                requested: units,
                available: returnable_units,
            }
            .into());
        }

        let discount_bp = u16::try_from(row.try_get::<i64, _>("discount_bp")?)
            .map_err(|_| StorageError::InventoryInconsistent)?;
        let line_totals = if discount_bp == 0 && row.try_get::<i64, _>("line_discount_paise")? == 0
        {
            tax_inclusive_line_with_split(units, unit_price, gst_rate_percent, 0, split_kind)?
        } else {
            discounted_return_totals(
                sold_units,
                returned_units,
                units,
                unit_price,
                Money::from_paise(row.try_get("line_total_paise")?),
                gst_rate_percent,
                split_kind,
            )?
        };
        let mut totals = invoice_totals(&[line_totals])?;
        if row.try_get::<i64, _>("invoice_discount_paise")? > 0 {
            // Round the cumulative invoice refund rather than each credit note
            // independently. Returning the whole bill then refunds exactly its
            // original rounded payable, regardless of partial-return order.
            let cumulative_net = row
                .try_get::<i64, _>("returned_net_paise")?
                .checked_add(totals.total.paise())
                .and_then(|amount| amount.checked_add(50))
                .ok_or(BillingError::AmountOverflow)?;
            let cumulative_payable = cumulative_net / 100 * 100;
            let payable = cumulative_payable
                .checked_sub(row.try_get::<i64, _>("refunded_paise")?)
                .filter(|amount| *amount >= 0)
                .ok_or(StorageError::InventoryInconsistent)?;
            totals.round_off = Money::from_paise(payable - totals.total.paise());
            totals.grand_total = Money::from_paise(payable);
        }
        let sequence: i64 =
            sqlx::query_scalar("SELECT COUNT(*) + 1 FROM sales_returns WHERE invoice_id = ?")
                .bind(&invoice_id)
                .fetch_one(&mut *transaction)
                .await?;
        let credit_note_number = format_credit_note_number(invoice_number, sequence)?;

        let on_hand: i64 = sqlx::query_scalar("SELECT units_on_hand FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(&mut *transaction)
            .await?;
        let units_on_hand = on_hand
            .checked_add(units)
            .ok_or(StorageError::InventoryInconsistent)?;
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
                medicine_id: &medicine_id,
                batch_id: &batch_id,
                kind: StockMovementKind::CustomerReturn,
                units_delta: units,
                units_after: units_on_hand,
                reference: Some(&credit_note_number),
                actor_user_id,
            },
            now,
        )
        .await?;

        let sales_return_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO sales_returns
                (id, tenant_id, branch_id, invoice_id, credit_note_number, reason,
                 taxable_paise, cgst_paise, sgst_paise, igst_paise, round_off_paise,
                 total_paise, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&sales_return_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&invoice_id)
        .bind(&credit_note_number)
        .bind(reason.map(str::trim).filter(|text| !text.is_empty()))
        .bind(totals.taxable.paise())
        .bind(totals.cgst.paise())
        .bind(totals.sgst.paise())
        .bind(totals.igst.paise())
        .bind(totals.round_off.paise())
        .bind(totals.grand_total.paise())
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        let customer_id: Option<String> = row.try_get("customer_id")?;
        let loyalty_discount: i64 = row.try_get("loyalty_discount_paise")?;
        let invoice_total: i64 = row.try_get("total_paise")?;
        let points_earned: i64 = row.try_get("loyalty_points_earned")?;
        let points_redeemed: i64 = row.try_get("loyalty_points_redeemed")?;
        let prior_note_total: i64 = row.try_get("refunded_paise")?;
        let pre_loyalty = invoice_total.saturating_add(loyalty_discount);
        let credited = |net: i64| -> i64 {
            if loyalty_discount == 0 || pre_loyalty <= 0 {
                return net;
            }
            let loyalty =
                (i128::from(loyalty_discount) * i128::from(net) + i128::from(pre_loyalty) - 1)
                    / i128::from(pre_loyalty);
            net.saturating_sub(i64::try_from(loyalty).unwrap_or(net))
        };
        let credit_tender: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(amount_paise), 0) FROM invoice_tenders
             WHERE invoice_id = ? AND mode = 'credit'",
        )
        .bind(&invoice_id)
        .fetch_one(&mut *transaction)
        .await?;
        if credit_tender > 0
            && let Some(customer_id) = customer_id.as_deref()
        {
            let cumulative = prior_note_total.saturating_add(totals.grand_total.paise());
            let target =
                tender_share_cumulative(credited(cumulative), invoice_total, credit_tender);
            let already =
                tender_share_cumulative(credited(prior_note_total), invoice_total, credit_tender);
            let ledger_amount = target.saturating_sub(already).max(0);
            if ledger_amount > 0 {
                sqlx::query(
                    "INSERT INTO customer_ledger_entries
                        (id, tenant_id, branch_id, customer_id, kind, amount_paise,
                         invoice_id, note, created_by_user_id, created_at)
                     VALUES (?, ?, ?, ?, 'credit_return', ?, NULL, ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&context.tenant_id)
                .bind(&context.branch_id)
                .bind(customer_id)
                .bind(ledger_amount)
                .bind(format!("Credit note {credit_note_number}"))
                .bind(actor_user_id)
                .bind(now)
                .execute(&mut *transaction)
                .await?;
            }
        }
        if let Some(customer_id) = customer_id.as_deref()
            && pre_loyalty > 0
            && (points_earned > 0 || points_redeemed > 0)
        {
            let cumulative = prior_note_total.saturating_add(totals.grand_total.paise());
            let ratio = |net: i64| i128::from(net) * 1_000_000 / i128::from(pre_loyalty);
            let prior_ratio = ratio(prior_note_total);
            let cumulative_ratio = ratio(cumulative);
            let restored =
                i128::from(points_redeemed) * (cumulative_ratio - prior_ratio) / 1_000_000;
            let reversed = i128::from(points_earned) * (cumulative_ratio - prior_ratio) / 1_000_000;
            let delta = i64::try_from(restored - reversed).unwrap_or(0);
            if delta != 0 {
                sqlx::query(
                    "INSERT INTO loyalty_entries
                        (id, tenant_id, branch_id, customer_id, invoice_id,
                         points_delta, note, created_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&context.tenant_id)
                .bind(&context.branch_id)
                .bind(customer_id)
                .bind(&invoice_id)
                .bind(delta)
                .bind(format!("Return {credit_note_number}"))
                .bind(now)
                .execute(&mut *transaction)
                .await?;
            }
        }

        sqlx::query(
            "INSERT INTO sales_return_lines
                (id, sales_return_id, invoice_line_id, medicine_id, batch_id, units,
                 unit_price_paise, gst_rate, taxable_paise, cgst_paise, sgst_paise,
                 igst_paise, line_total_paise, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&sales_return_id)
        .bind(invoice_line_id)
        .bind(&medicine_id)
        .bind(&batch_id)
        .bind(units)
        .bind(unit_price.paise())
        .bind(gst_rate)
        .bind(totals.taxable.paise())
        .bind(totals.cgst.paise())
        .bind(totals.sgst.paise())
        .bind(totals.igst.paise())
        .bind(totals.total.paise())
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        let commission = sqlx::query(
            "SELECT doctor_id, rate_bp FROM doctor_commission_entries
             WHERE invoice_id = ? AND source_type = 'invoice'
             LIMIT 1",
        )
        .bind(&invoice_id)
        .fetch_optional(&mut *transaction)
        .await?;
        if let Some(commission) = commission {
            let rate_bp = u16::try_from(commission.try_get::<i64, _>("rate_bp")?)
                .map_err(|_| StorageError::InventoryInconsistent)?;
            let amount = dzybills_domain::commission_amount(totals.taxable, rate_bp);
            if rate_bp > 0 && amount.paise() != 0 {
                sqlx::query(
                    "INSERT INTO doctor_commission_entries
                        (id, tenant_id, branch_id, doctor_id, source_type, source_id,
                         invoice_id, sales_return_id, basis_paise, rate_bp,
                         amount_paise, created_at)
                     VALUES (?, ?, ?, ?, 'return', ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&context.tenant_id)
                .bind(&context.branch_id)
                .bind(commission.try_get::<String, _>("doctor_id")?)
                .bind(&sales_return_id)
                .bind(&invoice_id)
                .bind(&sales_return_id)
                .bind(totals.taxable.paise())
                .bind(i64::from(rate_bp))
                .bind(-amount.paise())
                .bind(now)
                .execute(&mut *transaction)
                .await?;
            }
        }

        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, 'SALES_RETURNED', 'invoice', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(actor_user_id)
        .bind(&invoice_id)
        .bind(now)
        .bind(format!(
            r#"{{"credit_note":"{credit_note_number}","units":{units}}}"#
        ))
        .execute(&mut *transaction)
        .await?;

        let sync_payload = serde_json::json!({
            "invoice_id": invoice_id,
            "invoice_number": invoice_number.trim(),
            "credit_note_number": credit_note_number,
            "invoice_line_id": invoice_line_id,
            "medicine_id": medicine_id,
            "batch_id": batch_id,
            "units": units,
            "unit_price_paise": unit_price.paise(),
            "gst_rate_percent": gst_rate,
            "line_total_paise": totals.total.paise(),
            "taxable_paise": totals.taxable.paise(),
            "cgst_paise": totals.cgst.paise(),
            "sgst_paise": totals.sgst.paise(),
            "igst_paise": totals.igst.paise(),
            "round_off_paise": totals.round_off.paise(),
            "total_paise": totals.grand_total.paise(),
            "reason": reason.map(str::trim).filter(|value| !value.is_empty()),
            "created_at": now,
        })
        .to_string();
        enqueue_sync_event(
            &mut transaction,
            &context,
            "customer_return",
            &sales_return_id,
            "create",
            &sync_payload,
            now,
        )
        .await?;

        transaction.commit().await?;

        Ok(SalesReturnRecord {
            credit_note_number,
            invoice_number: invoice_number.trim().to_owned(),
            medicine_name,
            units,
            taxable: totals.taxable,
            cgst: totals.cgst,
            sgst: totals.sgst,
            igst: totals.igst,
            round_off: totals.round_off,
            total: totals.grand_total,
        })
    }
}

fn discounted_return_totals(
    sold_units: i64,
    returned_units: i64,
    units: i64,
    unit_price: Money,
    original_net: Money,
    gst_rate_percent: u8,
    split_kind: GstSplit,
) -> Result<LineTotals, BillingError> {
    let cumulative = |quantity: i64| -> Result<LineTotals, BillingError> {
        // Pro-rate the persisted net, not the undiscounted unit price or a
        // freshly rounded discount. Cumulative differences preserve every paise
        // across repeated partial returns, including a FEFO rounding remainder.
        let net = i128::from(original_net.paise())
            .checked_mul(i128::from(quantity))
            .and_then(|amount| amount.checked_add(i128::from(sold_units) / 2))
            .ok_or(BillingError::AmountOverflow)?
            / i128::from(sold_units);
        let net = i64::try_from(net).map_err(|_| BillingError::AmountOverflow)?;
        tax_inclusive_line_with_split(1, Money::from_paise(net), gst_rate_percent, 0, split_kind)
    };
    let before = cumulative(returned_units)?;
    let after = cumulative(
        returned_units
            .checked_add(units)
            .ok_or(BillingError::AmountOverflow)?,
    )?;
    let gross = units
        .checked_mul(unit_price.paise())
        .ok_or(BillingError::AmountOverflow)?;
    let total = after.total.paise() - before.total.paise();
    Ok(LineTotals {
        gross: Money::from_paise(gross),
        discount: Money::from_paise(gross - total),
        taxable: Money::from_paise(after.taxable.paise() - before.taxable.paise()),
        cgst: Money::from_paise(after.cgst.paise() - before.cgst.paise()),
        sgst: Money::from_paise(after.sgst.paise() - before.sgst.paise()),
        igst: Money::from_paise(after.igst.paise() - before.igst.paise()),
        total: Money::from_paise(total),
    })
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BillingError, BusinessDate, CustomerDraft, CustomerKind, DrugSchedule, InvoiceDraft,
        MedicineDraft, Money, PackConfiguration, PaymentMode, SaleLineDraft, StockReceipt,
        TenderDraft,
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

    fn medicine_draft() -> MedicineDraft {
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
            barcode: Some("8901234567890".to_owned()),
        }
    }

    fn receipt() -> StockReceipt {
        StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units: 40,
            cost_per_unit: Money::from_paise(12_500),
            mrp_per_unit: Money::from_paise(20_000),
        }
    }

    fn bill(medicine_id: &str, units: i64) -> InvoiceDraft {
        InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: Some("Meena".to_owned()),
            customer_phone: Some("9876543210".to_owned()),
            patient_address: Some("12 Anna Salai, Chennai".to_owned()),
            doctor_name: Some("Dr. Priya".to_owned()),
            prescriber_registration_number: Some("TN-MC-1234".to_owned()),
            prescription_number: Some("RX-100".to_owned()),
            payment_mode: PaymentMode::Cash,
            lines: vec![SaleLineDraft {
                medicine_id: medicine_id.to_owned(),
                units,
                discount_bp: 0,
            }],
        }
    }

    async fn billed_database() -> (tempfile::TempDir, Database, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        let medicine_id = database.create_medicine(&medicine_draft()).await.unwrap();
        database
            .receive_stock(&medicine_id, &receipt(), None)
            .await
            .unwrap();
        database
            .create_invoice(&bill(&medicine_id, 3), None)
            .await
            .unwrap();
        (directory, database, medicine_id)
    }

    #[tokio::test]
    async fn a_bill_exposes_its_returnable_lines() {
        let (_directory, database, _medicine_id) = billed_database().await;
        let invoice_number = database
            .recent_invoices(1)
            .await
            .unwrap()
            .remove(0)
            .invoice_number;

        let detail = database
            .invoice_by_number(&invoice_number)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(detail.invoice.invoice_number, invoice_number);
        assert_eq!(detail.lines.len(), 1);
        assert_eq!(detail.lines[0].sold_units, 3);
        assert_eq!(detail.lines[0].returned_units, 0);
        assert_eq!(detail.lines[0].returnable_units, 3);
        assert_eq!(detail.lines[0].unit_price, Money::from_paise(20_000));
        assert!(
            database
                .invoice_by_number("B1P1/26-27/9999")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_return_restores_stock_and_issues_a_credit_note() {
        let (_directory, database, medicine_id) = billed_database().await;
        let invoice_number = database
            .recent_invoices(1)
            .await
            .unwrap()
            .remove(0)
            .invoice_number;
        let line_id = database
            .invoice_by_number(&invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0)
            .id;

        let returned = database
            .create_sales_return(
                &invoice_number,
                &line_id,
                1,
                Some("Customer changed brand"),
                None,
            )
            .await
            .unwrap();

        assert!(returned.credit_note_number.ends_with("-R01"));
        assert_eq!(returned.units, 1);
        assert_eq!(returned.taxable, Money::from_paise(17_857));
        assert_eq!(returned.cgst, Money::from_paise(1_071));
        assert_eq!(returned.sgst, Money::from_paise(1_072));
        assert_eq!(returned.total, Money::from_paise(20_000));
        let sync_events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_outbox WHERE entity_type = 'customer_return'",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(sync_events, 1);

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 38);
        let movements = database.stock_movements(&medicine_id).await.unwrap();
        let customer_return = movements
            .iter()
            .find(|movement| movement.kind_code == "customer_return")
            .unwrap();
        assert_eq!(customer_return.units_delta, 1);
        assert_eq!(customer_return.units_after, 38);
        assert_eq!(
            customer_return.reference.as_deref(),
            Some(returned.credit_note_number.as_str())
        );

        let detail = database
            .invoice_by_number(&invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(detail.lines[0].returned_units, 1);
        assert_eq!(detail.lines[0].returnable_units, 2);
    }

    #[tokio::test]
    async fn discounted_partial_returns_conserve_net_gst_and_rounded_refund() {
        let (_directory, database, medicine_id) = billed_database().await;
        sqlx::query("UPDATE batches SET mrp_per_unit_paise = 115 WHERE medicine_id = ?")
            .bind(&medicine_id)
            .execute(&database.pool)
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.lines[0].discount_bp = 1_000;
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(invoice.invoice.gross, Money::from_paise(345));
        assert_eq!(invoice.invoice.discount, Money::from_paise(35));
        assert_eq!(invoice.invoice.total, Money::from_paise(300));
        let detail = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();

        let mut returned = Vec::new();
        for _ in 0..3 {
            returned.push(
                database
                    .create_sales_return(
                        &invoice.invoice.invoice_number,
                        &detail.lines[0].id,
                        1,
                        None,
                        None,
                    )
                    .await
                    .unwrap(),
            );
        }
        assert_eq!(
            returned
                .iter()
                .map(|note| note.total.paise())
                .collect::<Vec<_>>(),
            [100, 100, 100]
        );
        let stored: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT SUM(taxable_paise), SUM(cgst_paise), SUM(sgst_paise), SUM(line_total_paise)
             FROM sales_return_lines WHERE invoice_line_id = ?",
        )
        .bind(&detail.lines[0].id)
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(stored, (277, 16, 17, 310));
        assert_eq!(
            returned
                .iter()
                .map(|note| note.round_off.paise())
                .sum::<i64>(),
            -10
        );
        let remaining = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(remaining.lines[0].returnable_units, 0);
    }

    #[tokio::test]
    async fn return_uses_stored_discount_amount_when_legacy_rate_is_zero() {
        let (_directory, database, medicine_id) = billed_database().await;
        let mut draft = bill(&medicine_id, 2);
        draft.lines[0].discount_bp = 1_000;
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        // Older trade-discount writers stored the monetary discount and net
        // correctly but omitted its rate. Refunds must use the saved amount.
        sqlx::query("UPDATE invoice_lines SET discount_bp = 0 WHERE invoice_id = ?")
            .bind(&invoice.invoice.id)
            .execute(&database.pool)
            .await
            .unwrap();
        let detail = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        let returned = database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &detail.lines[0].id,
                1,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(returned.total, Money::from_paise(18_000));
    }

    #[tokio::test]
    async fn wholesale_trade_discount_return_uses_the_persisted_net() {
        let (_directory, database, medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Wholesale return".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Wholesale,
                trade_discount_bp: 1_000,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 2);
        draft.customer_id = Some(customer_id);
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        let detail = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        let returned = database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &detail.lines[0].id,
                1,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(returned.total, Money::from_paise(18_000));
        assert_eq!(returned.taxable, Money::from_paise(16_071));
        assert_eq!(returned.cgst.paise() + returned.sgst.paise(), 1_929);
    }

    #[tokio::test]
    async fn discounted_returns_preserve_fefo_discount_remainders_across_batches() {
        let (_directory, database, medicine_id) = billed_database().await;
        sqlx::query(
            "UPDATE batches SET units_on_hand = 1, mrp_per_unit_paise = 105 WHERE medicine_id = ?",
        )
        .bind(&medicine_id)
        .execute(&database.pool)
        .await
        .unwrap();
        let mut second = receipt();
        second.units = 1;
        second.batch_number = "B-SECOND".to_owned();
        second.expiry = BusinessDate::parse("2999-12-30").unwrap();
        second.mrp_per_unit = Money::from_paise(105);
        database
            .receive_stock(&medicine_id, &second, None)
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 2);
        draft.lines[0].discount_bp = 1_000;
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        let detail = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        for line in &detail.lines {
            database
                .create_sales_return(&invoice.invoice.invoice_number, &line.id, 1, None, None)
                .await
                .unwrap();
        }
        let returned: (i64, i64) = sqlx::query_as(
            "SELECT SUM(l.line_total_paise), SUM(r.total_paise) FROM sales_return_lines l
             JOIN sales_returns r ON r.id = l.sales_return_id WHERE r.invoice_id = ?",
        )
        .bind(&invoice.invoice.id)
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(returned, (189, 200));
    }

    #[tokio::test]
    async fn returns_cannot_exceed_the_sold_units() {
        let (_directory, database, _medicine_id) = billed_database().await;
        let invoice_number = database
            .recent_invoices(1)
            .await
            .unwrap()
            .remove(0)
            .invoice_number;
        let line_id = database
            .invoice_by_number(&invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0)
            .id;

        let result = database
            .create_sales_return(&invoice_number, &line_id, 4, None, None)
            .await;

        assert!(matches!(
            result,
            Err(StorageError::Billing(
                BillingError::ReturnExceedsSold { .. }
            ))
        ));
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 37);
    }

    #[tokio::test]
    async fn a_credit_invoice_return_reduces_the_customer_balance() {
        let (_directory, database, medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Credit Customer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Credit;
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        let before = database.customer_statement(&customer_id).await.unwrap();
        let line = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0);
        let returned = database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &line.id,
                1,
                Some("Credit return"),
                None,
            )
            .await
            .unwrap();
        let after = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(
            before.outstanding.paise() - after.outstanding.paise(),
            returned.total.paise()
        );
        let reversal = after
            .entries
            .iter()
            .find(|entry| entry.kind.code() == "credit_return")
            .expect("credit return reversal");
        assert!(
            reversal
                .note
                .as_deref()
                .unwrap_or_default()
                .contains(&returned.credit_note_number)
        );
        let date = database.business_date().await.unwrap();
        let day_book = database.day_book(date, None).await.unwrap();
        assert!(!day_book.iter().any(|entry| {
            entry.reference == "Account payment"
                && entry.party.as_deref() == Some("Credit Customer")
        }));
    }

    #[tokio::test]
    async fn a_split_return_reduces_only_the_credit_share_of_udhaar() {
        let (_directory, database, medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Split Customer".to_owned(),
                phone: "9876543210".to_owned(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Cash;
        draft.tenders = vec![
            TenderDraft {
                mode: PaymentMode::Cash,
                amount: Money::from_paise(30_000),
            },
            TenderDraft {
                mode: PaymentMode::Credit,
                amount: Money::from_paise(30_000),
            },
        ];
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(
            database
                .customer_statement(&customer_id)
                .await
                .unwrap()
                .outstanding,
            Money::from_paise(30_000)
        );
        let line = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0);

        // Each returned unit refunds ₹200; only the credit half (₹100)
        // touches the customer's udhaar balance.
        for _ in 0..2 {
            database
                .create_sales_return(
                    &invoice.invoice.invoice_number,
                    &line.id,
                    1,
                    Some("Split return"),
                    None,
                )
                .await
                .unwrap();
        }
        assert_eq!(
            database
                .customer_statement(&customer_id)
                .await
                .unwrap()
                .outstanding,
            Money::from_paise(10_000)
        );
    }

    #[tokio::test]
    async fn a_credit_return_allocates_loyalty_and_reverses_earned_points() {
        let (_directory, database, medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Loyalty Credit".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let (tenant_id, branch_id): (String, String) =
            sqlx::query_as("SELECT tenant_id, branch_id FROM customers WHERE id = ?")
                .bind(&customer_id)
                .fetch_one(database.pool())
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO loyalty_entries
                (id, tenant_id, branch_id, customer_id, invoice_id, points_delta, note, created_at)
             VALUES ('opening-credit-points', ?, ?, ?, NULL, 100, 'Opening points', 1)",
        )
        .bind(&tenant_id)
        .bind(&branch_id)
        .bind(&customer_id)
        .execute(database.pool())
        .await
        .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Credit;
        let invoice = database
            .create_invoice_with_loyalty(&draft, 100, None)
            .await
            .unwrap();
        let before = database.customer_statement(&customer_id).await.unwrap();
        let line = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0);
        let returned = database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &line.id,
                1,
                Some("Loyalty return"),
                None,
            )
            .await
            .unwrap();
        let after = database.customer_statement(&customer_id).await.unwrap();
        let reduction = before.outstanding.paise() - after.outstanding.paise();
        assert!(reduction > 0);
        assert!(reduction < returned.total.paise());
        assert!(
            database
                .customer_loyalty_points(&customer_id, None)
                .await
                .unwrap()
                < 100
        );
    }

    #[tokio::test]
    async fn a_cash_return_restores_redeemed_points_and_reverses_earned_points() {
        let (_directory, database, medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Points Customer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let (tenant_id, branch_id): (String, String) =
            sqlx::query_as("SELECT tenant_id, branch_id FROM customers WHERE id = ?")
                .bind(&customer_id)
                .fetch_one(database.pool())
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO loyalty_entries
                (id, tenant_id, branch_id, customer_id, invoice_id, points_delta, note, created_at)
             VALUES ('cash-opening-points', ?, ?, ?, NULL, 100, 'Opening points', 1)",
        )
        .bind(&tenant_id)
        .bind(&branch_id)
        .bind(&customer_id)
        .execute(database.pool())
        .await
        .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Cash;
        let invoice = database
            .create_invoice_with_loyalty(&draft, 10, None)
            .await
            .unwrap();
        let after_sale = database
            .customer_loyalty_points(&customer_id, None)
            .await
            .unwrap();
        let line = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0);
        database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &line.id,
                1,
                Some("Cash points return"),
                None,
            )
            .await
            .unwrap();
        let after_return = database
            .customer_loyalty_points(&customer_id, None)
            .await
            .unwrap();
        assert!(after_return > after_sale, "{after_sale} -> {after_return}");
    }

    #[tokio::test]
    async fn a_full_credit_return_clears_the_balance() {
        let (_directory, database, _medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Round Off Customer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let mut odd = medicine_draft();
        odd.name = "Round Off Tablet".to_owned();
        odd.barcode = None;
        let odd_id = database.create_medicine(&odd).await.unwrap();
        database
            .receive_stock(
                &odd_id,
                &StockReceipt {
                    batch_number: "RO-1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 3,
                    cost_per_unit: Money::from_paise(12_500),
                    mrp_per_unit: Money::from_paise(19_900),
                },
                None,
            )
            .await
            .unwrap();
        let mut draft = bill(&odd_id, 1);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Credit;
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        let line = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0);
        database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &line.id,
                1,
                Some("Full credit return"),
                None,
            )
            .await
            .unwrap();
        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.outstanding, Money::ZERO);
    }

    #[tokio::test]
    async fn a_return_after_partial_payment_can_leave_a_customer_advance() {
        let (_directory, database, medicine_id) = billed_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Advance Customer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Credit;
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        let remaining = Money::from_paise(100);
        database
            .record_customer_payment(
                &customer_id,
                Money::from_paise(invoice.invoice.total.paise() - remaining.paise()),
                Some("Part payment"),
                None,
            )
            .await
            .unwrap();
        let line = database
            .invoice_by_number(&invoice.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0);
        let returned = database
            .create_sales_return(
                &invoice.invoice.invoice_number,
                &line.id,
                1,
                Some("Return after payment"),
                None,
            )
            .await
            .unwrap();
        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(
            statement.outstanding.paise(),
            remaining.paise() - returned.total.paise()
        );
        assert!(statement.outstanding.paise() < 0);
    }

    #[tokio::test]
    async fn credit_notes_number_sequentially_per_bill() {
        let (_directory, database, _medicine_id) = billed_database().await;
        let invoice_number = database
            .recent_invoices(1)
            .await
            .unwrap()
            .remove(0)
            .invoice_number;
        let line_id = database
            .invoice_by_number(&invoice_number)
            .await
            .unwrap()
            .unwrap()
            .lines
            .remove(0)
            .id;

        let first = database
            .create_sales_return(&invoice_number, &line_id, 1, None, None)
            .await
            .unwrap();
        let second = database
            .create_sales_return(&invoice_number, &line_id, 1, None, None)
            .await
            .unwrap();

        assert!(first.credit_note_number.ends_with("-R01"));
        assert!(second.credit_note_number.ends_with("-R02"));
    }
}
