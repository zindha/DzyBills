//! Bills, invoice numbering, and `FEFO`-backed checkout.

use std::collections::HashMap;

use dzybills_domain::{
    BillingError, BusinessDate, DrugSchedule, GstSplit, InvoiceDraft, InvoiceTotals, LineTotals,
    Money, OfferApplication, OfferKind, OfferRecord, PaymentMode, ResolvedSupply, StockLot,
    StockMovementKind, SupplyDetails, TenderDraft, allocate_fefo, fiscal_year_label,
    fiscal_year_start, format_invoice_number, format_invoice_number_with_code, invoice_totals,
    points_earned, state_code_from_gstin, tax_inclusive_line_with_discount,
    tax_inclusive_line_with_split, validate_redemption,
};
use sqlx::{Row, Sqlite};
use uuid::Uuid;

use super::inventory::{Movement, insert_movement};
use super::loyalty::{
    assert_customer_in_transaction, loyalty_balance_in_transaction, write_loyalty_entry,
};
use super::offers::active_offers_for;
use super::sync::enqueue_sync_event;
use super::{BranchContext, Database, StorageError, current_timestamp};

/// A bill line as shown in a quote or receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteLine {
    /// The medicine identity.
    pub medicine_id: String,
    /// The medicine name captured for the bill.
    pub medicine_name: String,
    /// Units requested.
    pub units: i64,
    /// Free scheme units dispensed with the paid units.
    pub free_units: i64,
    /// The scheme name applied to the line, if any.
    pub offer_name: Option<String>,
    /// The GST slab in percent.
    pub gst_rate_percent: i64,
    /// The common FEFO batch number, or `None` when allocations are mixed.
    pub batch_number: Option<String>,
    /// The common FEFO expiry, or `None` when allocations are mixed.
    pub expiry: Option<String>,
    /// The common purchase rate, or `None` when allocations are mixed.
    pub purchase_rate: Option<Money>,
    /// The common sales rate, or `None` when allocations are mixed.
    pub sales_rate: Option<Money>,
    /// The common MRP, or `None` when allocations are mixed.
    pub mrp: Option<Money>,
    /// The statutory schedule code such as `h1`.
    pub schedule_code: String,
    /// The statutory schedule label such as `Schedule H1`.
    pub schedule_name: String,
    /// The requested line discount in basis points.
    pub discount_bp: u16,
    /// The tax-inclusive amount before discount.
    pub gross: Money,
    /// The discount amount.
    pub discount: Money,
    /// The actual allocated unit rate, absent when FEFO spans different prices.
    pub unit_price: Option<Money>,
    /// The tax-inclusive line total.
    pub total: Money,
}

/// A read-only estimate of a bill before checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// One line per medicine.
    pub lines: Vec<QuoteLine>,
    /// The invoice totals before loyalty redemption.
    pub totals: InvoiceTotals,
    /// The loyalty redemption value.
    pub loyalty_discount: Money,
    /// The payable amount after loyalty redemption.
    pub payable: Money,
}

/// One stored payment portion of a bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenderRecord {
    /// The stable payment-mode code (`cash`, `upi`, `card`, `credit`).
    pub mode_code: String,
    /// Amount paid with this mode.
    pub amount: Money,
}

/// A completed bill header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceRecord {
    /// The invoice identity.
    pub id: String,
    /// The branch invoice number.
    pub invoice_number: String,
    /// The optional customer name.
    pub customer_name: Option<String>,
    /// The optional prescriber name.
    pub doctor_name: Option<String>,
    /// The stable payment mode code.
    pub payment_mode_code: String,
    /// The taxable value across all lines.
    pub taxable: Money,
    /// The tax-inclusive amount before line discounts.
    pub gross: Money,
    /// The discount amount across all lines.
    pub discount: Money,
    /// The common line discount basis points, or zero when lines differ.
    pub discount_bp: u16,
    /// The central GST across all lines.
    pub cgst: Money,
    /// The state GST across all lines.
    pub sgst: Money,
    /// The integrated GST across all lines.
    pub igst: Money,
    /// The adjustment applied to reach a whole-rupee total.
    pub round_off: Money,
    /// The payable amount.
    pub total: Money,
    /// Points earned on this bill.
    pub loyalty_points_earned: i64,
    /// Points redeemed on this bill.
    pub loyalty_points_redeemed: i64,
    /// The loyalty redemption value deducted after tax.
    pub loyalty_discount: Money,
    /// The invoice timestamp in Unix seconds.
    pub created_at: i64,
    /// The number of batch lines on the bill.
    pub line_count: i64,
    /// How the bill was paid, in tender order. Empty only for zero-payable
    /// bills and rows that predate tender storage without a backfilled row.
    pub tenders: Vec<TenderRecord>,
}

impl InvoiceRecord {
    /// Reconstructs the persisted invoice totals, including the pre-rounding net amount.
    ///
    /// The grand total includes the loyalty redemption; `InvoiceTotals` describes
    /// the tax invoice before that post-tax reduction.
    #[must_use]
    pub fn totals(&self) -> InvoiceTotals {
        let pre_loyalty = self
            .total
            .paise()
            .checked_add(self.loyalty_discount.paise())
            .unwrap_or(self.total.paise());
        InvoiceTotals {
            gross: self.gross,
            discount: self.discount,
            taxable: self.taxable,
            cgst: self.cgst,
            sgst: self.sgst,
            igst: self.igst,
            total: Money::from_paise(pre_loyalty - self.round_off.paise()),
            round_off: self.round_off,
            grand_total: Money::from_paise(pre_loyalty),
        }
    }
}

/// One dispensed batch line on a completed bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceLineRecord {
    /// The persisted invoice line identity (stable across sync).
    pub id: String,
    /// The medicine identity.
    pub medicine_id: String,
    /// The batch identity.
    pub batch_id: String,
    /// The medicine name captured at billing time.
    pub medicine_name: String,
    /// The GST HSN classification.
    pub hsn_code: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// The batch expiry in `YYYY-MM-DD` form.
    pub expiry: String,
    /// Units dispensed from the batch.
    pub units: i64,
    /// Free scheme units included in `units`.
    pub free_units: i64,
    /// The scheme name snapshotted on the line.
    pub offer_name: Option<String>,
    /// The batch MRP used as the unit price.
    pub unit_price: Money,
    /// The tax-inclusive amount before discount for this allocated batch line.
    pub gross: Money,
    /// The line discount in basis points.
    pub discount_bp: u16,
    /// The discount amount for this allocated batch line.
    pub discount: Money,
    /// The GST slab in percent.
    pub gst_rate_percent: i64,
    /// The taxable value of the line.
    pub taxable: Money,
    /// The central GST share.
    pub cgst: Money,
    /// The state GST share.
    pub sgst: Money,
    /// The integrated GST share for inter-state sales.
    pub igst: Money,
    /// The printed line total.
    pub total: Money,
    /// The landed cost per unit of the batch.
    pub cost_per_unit: Money,
    /// The base price source: `mrp` or wholesale `ptr`.
    pub price_source: String,
    /// The drug schedule code captured at billing time.
    pub schedule_code: String,
}

/// One scheduled medicine recorded in the prescription register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrescriptionItemRecord {
    /// The medicine name captured at billing time.
    pub medicine_name: String,
    /// The stable drug schedule code: `h`, `h1`, or `x`.
    pub schedule_code: String,
    /// The manufacturer's batch number.
    pub batch_number: String,
    /// Units dispensed from the batch.
    pub units: i64,
}

/// One bill in the prescription register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrescriptionRecord {
    /// The branch invoice number.
    pub invoice_number: String,
    /// The invoice date in `YYYY-MM-DD` form.
    pub invoice_date: String,
    /// The patient name.
    pub patient_name: String,
    /// The optional patient address.
    pub patient_address: Option<String>,
    /// The prescriber's name.
    pub prescriber_name: String,
    /// The optional prescriber registration number.
    pub prescriber_registration_number: Option<String>,
    /// The optional prescription number.
    pub prescription_number: Option<String>,
    /// The scheduled medicines dispensed.
    pub items: Vec<PrescriptionItemRecord>,
}

/// A completed bill with its dispensed lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedInvoice {
    /// The invoice header.
    pub invoice: InvoiceRecord,
    /// The dispensed batch lines.
    pub lines: Vec<InvoiceLineRecord>,
}

struct ScheduledItem {
    medicine_id: String,
    medicine_name: String,
    schedule_code: String,
    batch_number: String,
    units: i64,
}

struct MedicineSaleInfo {
    name: String,
    hsn_code: String,
    gst_rate_percent: u8,
    schedule_code: String,
    schedule_name: String,
}

struct SaleAllocation {
    batch_id: String,
    batch_number: String,
    expiry: String,
    units: i64,
    free_units: i64,
    units_after: i64,
    unit_price: Money,
    mrp: Money,
    cost_per_unit: Money,
}

impl SaleAllocation {
    fn paid_units(&self) -> i64 {
        self.units - self.free_units
    }
}

struct SaleLineData {
    medicine: MedicineSaleInfo,
    allocations: Vec<SaleAllocation>,
    totals: Vec<LineTotals>,
    offer: Option<OfferApplication>,
    price_source: String,
}

fn common_allocation_value<T, F>(allocations: &[SaleAllocation], mut value: F) -> Option<T>
where
    T: PartialEq,
    F: FnMut(&SaleAllocation) -> T,
{
    let first = allocations.first().map(&mut value)?;
    allocations
        .iter()
        .all(|allocation| value(allocation) == first)
        .then_some(first)
}

/// Resolves the tenders to store for a checkout.
///
/// Empty draft tenders keep the legacy behaviour: the whole payable is one
/// tender in the bill's payment mode (no rows for a zero payable). Explicit
/// tenders must sum exactly to the payable amount.
pub(crate) fn resolve_tenders(
    draft: &InvoiceDraft,
    payable: Money,
) -> Result<Vec<TenderDraft>, StorageError> {
    if draft.tenders.is_empty() {
        return Ok(if payable.paise() > 0 {
            vec![TenderDraft {
                mode: draft.payment_mode,
                amount: payable,
            }]
        } else {
            Vec::new()
        });
    }
    let mut total: i64 = 0;
    for tender in &draft.tenders {
        total = total
            .checked_add(tender.amount.paise())
            .ok_or(StorageError::TenderMismatch {
                expected: payable.paise(),
                actual: i64::MAX,
            })?;
    }
    if total != payable.paise() {
        return Err(StorageError::TenderMismatch {
            expected: payable.paise(),
            actual: total,
        });
    }
    Ok(draft.tenders.clone())
}

/// The share of one tender included in `total_refunded`, rounded half-up on
/// the cumulative refund so successive partial returns stay exact.
pub(crate) fn tender_share_cumulative(
    total_refunded: i64,
    invoice_total: i64,
    tender_amount: i64,
) -> i64 {
    if invoice_total <= 0 || tender_amount <= 0 || total_refunded <= 0 {
        return 0;
    }
    let refunded = i128::from(total_refunded.min(invoice_total));
    let total = i128::from(invoice_total);
    let share = (refunded * i128::from(tender_amount) + total / 2) / total;
    i64::try_from(share)
        .unwrap_or(tender_amount)
        .min(tender_amount)
}

/// Loads a bill's stored tenders in tender order.
pub(crate) async fn tenders_for_invoice(
    pool: &sqlx::SqlitePool,
    invoice_id: &str,
) -> Result<Vec<TenderRecord>, StorageError> {
    let rows = sqlx::query(
        "SELECT mode, amount_paise FROM invoice_tenders
         WHERE invoice_id = ? ORDER BY position, id",
    )
    .bind(invoice_id)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(TenderRecord {
                mode_code: row.try_get("mode")?,
                amount: Money::from_paise(row.try_get("amount_paise")?),
            })
        })
        .collect()
}

/// Returns this terminal's code when its invoices must use a
/// terminal-scoped number series: the branch has multiple terminals, or
/// remote sync is configured for this terminal. `None` keeps the plain
/// series (single offline terminal, or no terminal pinned).
async fn terminal_series_code(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &super::BranchContext,
) -> Result<Option<String>, StorageError> {
    let Some(terminal_id) = context.terminal_id.as_deref() else {
        return Ok(None);
    };
    let terminal_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM terminals WHERE branch_id = ?")
            .bind(&context.branch_id)
            .fetch_one(&mut **transaction)
            .await?;
    let sync_configured: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM remote_sync_settings
         WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?",
    )
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(terminal_id)
    .fetch_optional(&mut **transaction)
    .await?;
    if terminal_count <= 1 && sync_configured.is_none() {
        return Ok(None);
    }
    let code: Option<String> =
        sqlx::query_scalar("SELECT code FROM terminals WHERE id = ? AND branch_id = ?")
            .bind(terminal_id)
            .bind(&context.branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    Ok(code.filter(|code| {
        let code = code.trim();
        (1..=8).contains(&code.chars().count())
            && code
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    }))
}

impl Database {
    /// Estimates the stock allocation and totals for a bill without saving it.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::MedicineNotFound`] for an
    /// unknown medicine, [`StorageError::Inventory`] when stock is insufficient,
    /// or a database error.
    pub async fn quote_invoice(&self, draft: &InvoiceDraft) -> Result<Quote, StorageError> {
        self.quote_invoice_with_loyalty(draft, 0).await
    }

    /// Estimates a bill with an optional loyalty-point redemption.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::quote_invoice`] plus a loyalty error
    /// when the customer is missing, the balance is too low, or the value
    /// exceeds the bill.
    pub async fn quote_invoice_with_loyalty(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
    ) -> Result<Quote, StorageError> {
        self.quote_invoice_with_loyalty_and_place(draft, loyalty_points, None)
            .await
    }

    /// Estimates a bill with an explicit place of supply for inter-state GST.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::quote_invoice_with_loyalty`] plus an
    /// invalid/mismatched place-of-supply error.
    pub async fn quote_invoice_with_loyalty_and_place(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
        place_of_supply: Option<&str>,
    ) -> Result<Quote, StorageError> {
        self.quote_invoice_with_supply(
            draft,
            loyalty_points,
            &SupplyDetails {
                place_of_supply: place_of_supply.map(str::to_owned),
                ..SupplyDetails::default()
            },
        )
        .await
    }

    /// Estimates a bill with GST supply classification and optional ship-to details.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::quote_invoice_with_loyalty`] plus a
    /// supply, ship-to or place-of-supply error.
    #[expect(
        clippy::too_many_lines,
        reason = "quote builds each line and validates loyalty in one transaction"
    )]
    pub async fn quote_invoice_with_supply(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
        supply: &SupplyDetails,
    ) -> Result<Quote, StorageError> {
        draft.validate()?;
        if loyalty_points < 0 {
            return Err(dzybills_domain::LoyaltyError::InvalidPoints.into());
        }
        let context = self.branch_context().await?;
        let today = self.today().await?;
        let mut transaction = self.pool.begin().await?;
        let resolved = resolve_supply_context(
            &mut transaction,
            &context.branch_id,
            draft.customer_id.as_deref(),
            supply,
        )
        .await?;
        if loyalty_points > 0 {
            let Some(customer_id) = draft.customer_id.as_deref() else {
                return Err(dzybills_domain::LoyaltyError::CustomerRequired.into());
            };
            assert_customer_in_transaction(&mut transaction, &context.branch_id, customer_id)
                .await?;
        }
        let (channel, trade_discount_bp) = match draft.customer_id.as_deref() {
            Some(customer_id) => {
                let (channel, trade, _, _) =
                    customer_trade_terms(&mut transaction, &context.branch_id, customer_id).await?;
                (channel, trade)
            }
            None => ("retail".to_owned(), 0_u16),
        };
        let wholesale = channel == "wholesale";

        let mut quote_lines = Vec::with_capacity(draft.lines.len());
        let mut line_totals = Vec::new();
        for line in &draft.lines {
            let data = sale_line_data(
                &mut transaction,
                &context,
                &line.medicine_id,
                line.units,
                today,
                line.discount_bp,
                trade_discount_bp,
                wholesale,
                resolved.split,
            )
            .await?;
            let mut line_total = 0_i64;
            let mut line_gross = 0_i64;
            let mut line_discount = 0_i64;
            for totals in data.totals {
                line_gross = line_gross
                    .checked_add(totals.gross.paise())
                    .ok_or(BillingError::AmountOverflow)?;
                line_discount = line_discount
                    .checked_add(totals.discount.paise())
                    .ok_or(BillingError::AmountOverflow)?;
                line_total = line_total
                    .checked_add(totals.total.paise())
                    .ok_or(BillingError::AmountOverflow)?;
                line_totals.push(totals);
            }
            let base_discount = data
                .offer
                .as_ref()
                .map_or(line.discount_bp, |offer| offer.discount_bp);
            let effective_discount = if trade_discount_bp == 0 {
                base_discount
            } else {
                combined_discount_bp(base_discount, trade_discount_bp)
            };
            quote_lines.push(QuoteLine {
                medicine_id: line.medicine_id.trim().to_owned(),
                medicine_name: data.medicine.name,
                units: line.units,
                free_units: data.offer.as_ref().map_or(0, |offer| offer.free_units),
                offer_name: data.offer.as_ref().map(|offer| offer.offer_name.clone()),
                gst_rate_percent: i64::from(data.medicine.gst_rate_percent),
                batch_number: common_allocation_value(&data.allocations, |allocation| {
                    allocation.batch_number.clone()
                }),
                expiry: common_allocation_value(&data.allocations, |allocation| {
                    allocation.expiry.clone()
                }),
                purchase_rate: common_allocation_value(&data.allocations, |allocation| {
                    allocation.cost_per_unit
                }),
                sales_rate: common_allocation_value(&data.allocations, |allocation| {
                    allocation.unit_price
                }),
                mrp: common_allocation_value(&data.allocations, |allocation| allocation.mrp),
                schedule_code: data.medicine.schedule_code.clone(),
                schedule_name: data.medicine.schedule_name.clone(),
                discount_bp: effective_discount,
                gross: Money::from_paise(line_gross),
                discount: Money::from_paise(line_discount),
                unit_price: data
                    .allocations
                    .first()
                    .map(|lot| lot.unit_price)
                    .filter(|price| data.allocations.iter().all(|lot| lot.unit_price == *price)),
                total: Money::from_paise(line_total),
            });
        }

        let totals = invoice_totals(&line_totals)?;
        let loyalty_discount = if loyalty_points > 0 {
            let customer_id = draft
                .customer_id
                .as_deref()
                .ok_or(dzybills_domain::LoyaltyError::CustomerRequired)?;
            let balance =
                loyalty_balance_in_transaction(&mut transaction, &context.branch_id, customer_id)
                    .await?;
            validate_redemption(loyalty_points, balance, totals.grand_total)?
        } else {
            Money::ZERO
        };
        transaction.rollback().await?;

        Ok(Quote {
            lines: quote_lines,
            totals,
            loyalty_discount,
            payable: Money::from_paise(
                totals
                    .grand_total
                    .paise()
                    .checked_sub(loyalty_discount.paise())
                    .ok_or(BillingError::AmountOverflow)?,
            ),
        })
    }

    /// Issues a bill, deducts stock `FEFO`, and records sale movements.
    ///
    /// # Errors
    ///
    /// Returns a validation error, [`StorageError::MedicineNotFound`] for an
    /// unknown medicine, [`StorageError::Inventory`] when stock is insufficient,
    /// or a database error when the bill cannot be saved.
    pub async fn create_invoice(
        &self,
        draft: &InvoiceDraft,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        self.create_invoice_with_loyalty(draft, 0, actor_user_id)
            .await
    }

    /// Issues a bill with an optional loyalty-point redemption.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_invoice`] plus a loyalty error
    /// when the customer is missing, the balance is too low, or the value
    /// exceeds the bill.
    pub async fn create_invoice_with_loyalty(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        self.create_invoice_with_loyalty_and_place(draft, loyalty_points, None, actor_user_id)
            .await
    }

    /// Issues a bill with an explicit place of supply for inter-state GST.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_invoice_with_loyalty`] plus an
    /// invalid/mismatched place-of-supply error.
    pub async fn create_invoice_with_loyalty_and_place(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
        place_of_supply: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        self.create_invoice_with_loyalty_and_supply(
            draft,
            loyalty_points,
            &SupplyDetails {
                place_of_supply: place_of_supply.map(str::to_owned),
                ..SupplyDetails::default()
            },
            actor_user_id,
        )
        .await
    }

    /// Issues a bill with GST supply classification and optional ship-to details.
    ///
    /// # Errors
    ///
    /// Returns a validation error, supply/ship-to error,
    /// [`StorageError::MedicineNotFound`] for an unknown medicine,
    /// [`StorageError::Inventory`] when stock is insufficient, or a database error.
    pub async fn create_invoice_with_loyalty_and_supply(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
        supply: &SupplyDetails,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        self.create_invoice_internal(draft, loyalty_points, None, supply, actor_user_id)
            .await
    }

    /// Issues a bill attributed to a doctor master for referral commission.
    ///
    /// The master name and registration replace any free-text values, then the
    /// normal invoice transaction snapshots the referral rate and commission.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_invoice_with_loyalty`] plus
    /// [`StorageError::DoctorNotFound`] for an unknown/inactive doctor.
    pub async fn create_invoice_with_doctor(
        &self,
        draft: &InvoiceDraft,
        doctor_id: &str,
        loyalty_points: i64,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        let Some(doctor) = self.doctor(doctor_id).await? else {
            return Err(StorageError::DoctorNotFound);
        };
        if !doctor.is_active {
            return Err(StorageError::DoctorNotFound);
        }
        let mut draft = draft.clone();
        draft.doctor_name = Some(doctor.name);
        draft.prescriber_registration_number =
            Some(doctor.registration_number).filter(|text| !text.trim().is_empty());
        self.create_invoice_internal(
            &draft,
            loyalty_points,
            Some(doctor_id),
            &SupplyDetails::default(),
            actor_user_id,
        )
        .await
    }

    /// Issues a doctor-attributed bill with an explicit place of supply.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_invoice_with_doctor`] plus an
    /// invalid/mismatched place-of-supply error.
    pub async fn create_invoice_with_doctor_and_place(
        &self,
        draft: &InvoiceDraft,
        doctor_id: &str,
        loyalty_points: i64,
        place_of_supply: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        self.create_invoice_with_doctor_and_supply(
            draft,
            doctor_id,
            loyalty_points,
            &SupplyDetails {
                place_of_supply: place_of_supply.map(str::to_owned),
                ..SupplyDetails::default()
            },
            actor_user_id,
        )
        .await
    }

    /// Issues a doctor-attributed bill with GST supply classification and ship-to.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::create_invoice_with_doctor`] plus a
    /// supply, ship-to or place-of-supply error.
    pub async fn create_invoice_with_doctor_and_supply(
        &self,
        draft: &InvoiceDraft,
        doctor_id: &str,
        loyalty_points: i64,
        supply: &SupplyDetails,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        let Some(doctor) = self.doctor(doctor_id).await? else {
            return Err(StorageError::DoctorNotFound);
        };
        if !doctor.is_active {
            return Err(StorageError::DoctorNotFound);
        }
        let mut draft = draft.clone();
        draft.doctor_name = Some(doctor.name);
        draft.prescriber_registration_number =
            Some(doctor.registration_number).filter(|text| !text.trim().is_empty());
        self.create_invoice_internal(
            &draft,
            loyalty_points,
            Some(doctor_id),
            supply,
            actor_user_id,
        )
        .await
    }

    #[expect(
        clippy::too_many_lines,
        reason = "checkout is one atomic transaction with ordered invoice writes"
    )]
    async fn create_invoice_internal(
        &self,
        draft: &InvoiceDraft,
        loyalty_points: i64,
        doctor_id: Option<&str>,
        supply: &SupplyDetails,
        actor_user_id: Option<&str>,
    ) -> Result<CompletedInvoice, StorageError> {
        draft.validate()?;
        if loyalty_points < 0 {
            return Err(dzybills_domain::LoyaltyError::InvalidPoints.into());
        }
        let context = self.branch_context().await?;
        let today = self.today().await?;
        let now = current_timestamp()?;
        let fiscal_year = fiscal_year_label(fiscal_year_start(today));
        let mut transaction = self.pool.begin().await?;
        let (channel, trade_discount_bp, credit_limit, minimum_order) =
            match draft.customer_id.as_deref() {
                Some(customer_id) => {
                    customer_trade_terms(&mut transaction, &context.branch_id, customer_id).await?
                }
                None => ("retail".to_owned(), 0_u16, None, None),
            };
        let wholesale = channel == "wholesale";
        let loyalty_balance = if loyalty_points > 0 {
            let Some(customer_id) = draft.customer_id.as_deref() else {
                return Err(dzybills_domain::LoyaltyError::CustomerRequired.into());
            };
            assert_customer_in_transaction(&mut transaction, &context.branch_id, customer_id)
                .await?;
            loyalty_balance_in_transaction(&mut transaction, &context.branch_id, customer_id)
                .await?
        } else {
            0
        };

        let sequence: i64 = sqlx::query_scalar(
            "INSERT INTO invoice_counters (branch_id, fiscal_year, next_sequence)
             VALUES (?, ?, 1)
             ON CONFLICT(branch_id, fiscal_year) DO UPDATE SET next_sequence = next_sequence + 1
             RETURNING next_sequence",
        )
        .bind(&context.branch_id)
        .bind(&fiscal_year)
        .fetch_one(&mut *transaction)
        .await?;
        let invoice_number = format_invoice_number(&context.invoice_prefix, today, sequence)?;
        // Multi-terminal branches must not collide on the shared series:
        // when this branch has several terminals, or remote sync is
        // configured for this terminal, issue from a terminal-scoped
        // series (`A-MAIN/26-27/0043`). Single offline terminals keep the
        // plain format. The branch counter continues either way.
        let invoice_number = match terminal_series_code(&mut transaction, &context).await? {
            Some(code) => {
                format_invoice_number_with_code(&context.invoice_prefix, &code, today, sequence)
                    .unwrap_or(invoice_number)
            }
            None => invoice_number,
        };
        let resolved = resolve_supply_context(
            &mut transaction,
            &context.branch_id,
            draft.customer_id.as_deref(),
            supply,
        )
        .await?;
        let customer_gstin = resolved.customer_gstin.clone();
        let place_of_supply = resolved.place_of_supply.clone();

        let invoice_id = Uuid::new_v4().to_string();
        let mut line_records = Vec::new();
        let mut line_totals = Vec::new();
        let mut scheduled_items = Vec::new();

        for draft_line in &draft.lines {
            let medicine_id = draft_line.medicine_id.trim();
            let data = sale_line_data(
                &mut transaction,
                &context,
                medicine_id,
                draft_line.units,
                today,
                draft_line.discount_bp,
                trade_discount_bp,
                wholesale,
                resolved.split,
            )
            .await?;

            let offer = data.offer.clone();
            for (allocation, totals) in data.allocations.into_iter().zip(data.totals) {
                sqlx::query("UPDATE batches SET units_on_hand = ?, updated_at = ? WHERE id = ?")
                    .bind(allocation.units_after)
                    .bind(now)
                    .bind(&allocation.batch_id)
                    .execute(&mut *transaction)
                    .await?;
                insert_movement(
                    &mut transaction,
                    &context,
                    &Movement {
                        medicine_id,
                        batch_id: &allocation.batch_id,
                        kind: StockMovementKind::Sale,
                        units_delta: -allocation.units,
                        units_after: allocation.units_after,
                        reference: Some(&invoice_number),
                        actor_user_id,
                    },
                    now,
                )
                .await?;

                if data.medicine.schedule_code != "general" {
                    scheduled_items.push(ScheduledItem {
                        medicine_id: medicine_id.to_owned(),
                        medicine_name: data.medicine.name.clone(),
                        schedule_code: data.medicine.schedule_code.clone(),
                        batch_number: allocation.batch_number.clone(),
                        units: allocation.units,
                    });
                }

                line_records.push(InvoiceLineRecord {
                    id: Uuid::new_v4().to_string(),
                    medicine_id: medicine_id.to_owned(),
                    batch_id: allocation.batch_id.clone(),
                    medicine_name: data.medicine.name.clone(),
                    hsn_code: data.medicine.hsn_code.clone(),
                    batch_number: allocation.batch_number,
                    expiry: allocation.expiry,
                    units: allocation.units,
                    free_units: allocation.free_units,
                    offer_name: offer.as_ref().map(|offer| offer.offer_name.clone()),
                    unit_price: allocation.unit_price,
                    gross: totals.gross,
                    discount_bp: combined_discount_bp(
                        offer
                            .as_ref()
                            .map_or(draft_line.discount_bp, |offer| offer.discount_bp),
                        trade_discount_bp,
                    ),
                    discount: totals.discount,
                    gst_rate_percent: i64::from(data.medicine.gst_rate_percent),
                    taxable: totals.taxable,
                    cgst: totals.cgst,
                    sgst: totals.sgst,
                    igst: totals.igst,
                    total: totals.total,
                    cost_per_unit: allocation.cost_per_unit,
                    price_source: data.price_source.clone(),
                    schedule_code: data.medicine.schedule_code.clone(),
                });
                line_totals.push(totals);
            }
        }

        let totals = invoice_totals(&line_totals)?;
        let loyalty_discount =
            validate_redemption(loyalty_points, loyalty_balance, totals.grand_total)?;
        let payable = Money::from_paise(
            totals
                .grand_total
                .paise()
                .checked_sub(loyalty_discount.paise())
                .ok_or(BillingError::AmountOverflow)?,
        );
        let tenders = resolve_tenders(draft, payable)?;
        let credit_amount = Money::from_paise(
            tenders
                .iter()
                .filter(|tender| tender.mode == PaymentMode::Credit)
                .fold(0_i64, |sum, tender| {
                    sum.saturating_add(tender.amount.paise())
                }),
        );
        let loyalty_points_earned = if draft.customer_id.is_some() {
            points_earned(payable)
        } else {
            0
        };
        let discount_bp = line_records.first().map_or(0, |first| {
            if line_records
                .iter()
                .all(|line| line.discount_bp == first.discount_bp)
            {
                first.discount_bp
            } else {
                0
            }
        });
        let customer_name = optional_trimmed(draft.customer_name.as_deref());
        let customer_phone = optional_trimmed(draft.customer_phone.as_deref());
        let patient_address = optional_trimmed(draft.patient_address.as_deref());
        let doctor_name = optional_trimmed(draft.doctor_name.as_deref());
        let prescriber_registration =
            optional_trimmed(draft.prescriber_registration_number.as_deref());
        let prescription_number = optional_trimmed(draft.prescription_number.as_deref());

        if !scheduled_items.is_empty()
            && (customer_name.is_none()
                || patient_address.is_none()
                || doctor_name.is_none()
                || prescriber_registration.is_none())
        {
            return Err(BillingError::PrescriptionDetailsRequired.into());
        }

        if wholesale {
            if let Some(minimum) = minimum_order {
                if totals.grand_total.paise() < minimum {
                    return Err(StorageError::MinimumOrderNotMet {
                        minimum,
                        actual: totals.grand_total.paise(),
                    });
                }
            }
        }
        if credit_amount.paise() > 0 {
            if let (Some(customer_id), Some(limit)) = (draft.customer_id.as_deref(), credit_limit) {
                let outstanding: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(SUM(CASE WHEN kind IN ('credit_purchase', 'opening')
                                             THEN amount_paise ELSE -amount_paise END), 0)
                     FROM customer_ledger_entries WHERE customer_id = ? AND branch_id = ?",
                )
                .bind(customer_id)
                .bind(&context.branch_id)
                .fetch_one(&mut *transaction)
                .await?;
                if outstanding.saturating_add(credit_amount.paise()) > limit {
                    return Err(StorageError::CreditLimitExceeded { outstanding, limit });
                }
            }
        }

        sqlx::query(
            "INSERT INTO invoices
                (id, tenant_id, branch_id, terminal_id, invoice_number, fiscal_year,
                 customer_name, customer_phone, doctor_name, prescription_number,
                 payment_mode, taxable_paise, cgst_paise, sgst_paise, igst_paise,
                 round_off_paise, total_paise, status, created_by_user_id, created_at,
                 discount_bp, discount_paise, customer_id, customer_gstin, place_of_supply,
                 invoice_date, channel, trade_discount_bp, doctor_id, loyalty_points_earned,
                 loyalty_points_redeemed, loyalty_discount_paise, supply_type, ship_to_gstin,
                 ship_to_name, ship_to_address, ship_to_state)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'completed', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&invoice_id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(&invoice_number)
        .bind(&fiscal_year)
        .bind(customer_name.as_deref())
        .bind(customer_phone.as_deref())
        .bind(doctor_name.as_deref())
        .bind(prescription_number.as_deref())
        .bind(
            tenders
                .first()
                .map_or(draft.payment_mode, |tender| tender.mode)
                .code(),
        )
        .bind(totals.taxable.paise())
        .bind(totals.cgst.paise())
        .bind(totals.sgst.paise())
        .bind(totals.igst.paise())
        .bind(totals.round_off.paise())
        .bind(payable.paise())
        .bind(actor_user_id)
        .bind(now)
        .bind(i64::from(discount_bp))
        .bind(totals.discount.paise())
        .bind(draft.customer_id.as_deref())
        .bind(&customer_gstin)
        .bind(&place_of_supply)
        .bind(today.to_iso())
        .bind(&channel)
        .bind(i64::from(trade_discount_bp))
        .bind(doctor_id)
        .bind(loyalty_points_earned)
        .bind(loyalty_points)
        .bind(loyalty_discount.paise())
        .bind(resolved.supply_type.code())
        .bind(resolved.ship_to_gstin.as_deref())
        .bind(resolved.ship_to_name.as_deref())
        .bind(resolved.ship_to_address.as_deref())
        .bind(resolved.ship_to_state.as_deref())
        .execute(&mut *transaction)
        .await?;

        for (position, tender) in tenders.iter().enumerate() {
            sqlx::query(
                "INSERT INTO invoice_tenders
                    (id, invoice_id, branch_id, mode, amount_paise, position, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&invoice_id)
            .bind(&context.branch_id)
            .bind(tender.mode.code())
            .bind(tender.amount.paise())
            .bind(i64::try_from(position).map_err(|_| StorageError::InventoryInconsistent)?)
            .bind(now)
            .execute(&mut *transaction)
            .await?;
        }

        let mut doctor_commission_bp = 0_i64;
        let mut doctor_commission_paise = 0_i64;
        if let Some(doctor_id) = doctor_id {
            let doctor = sqlx::query(
                "SELECT commission_bp FROM doctors
                 WHERE id = ? AND branch_id = ? AND is_active = 1",
            )
            .bind(doctor_id)
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
            let Some(doctor) = doctor else {
                return Err(StorageError::DoctorNotFound);
            };
            let rate_bp = u16::try_from(doctor.try_get::<i64, _>("commission_bp")?)
                .map_err(|_| StorageError::InventoryInconsistent)?;
            if rate_bp > 0 {
                let commission = dzybills_domain::commission_amount(totals.taxable, rate_bp);
                if commission.paise() != 0 {
                    sqlx::query(
                        "INSERT INTO doctor_commission_entries
                            (id, tenant_id, branch_id, doctor_id, source_type, source_id,
                             invoice_id, sales_return_id, basis_paise, rate_bp,
                             amount_paise, created_at)
                         VALUES (?, ?, ?, ?, 'invoice', ?, ?, NULL, ?, ?, ?, ?)",
                    )
                    .bind(Uuid::new_v4().to_string())
                    .bind(&context.tenant_id)
                    .bind(&context.branch_id)
                    .bind(doctor_id)
                    .bind(&invoice_id)
                    .bind(&invoice_id)
                    .bind(totals.taxable.paise())
                    .bind(i64::from(rate_bp))
                    .bind(commission.paise())
                    .bind(now)
                    .execute(&mut *transaction)
                    .await?;
                    doctor_commission_bp = i64::from(rate_bp);
                    doctor_commission_paise = commission.paise();
                }
            }
        }

        if let Some(customer_id) = draft.customer_id.as_deref() {
            if loyalty_points > 0 {
                write_loyalty_entry(
                    &mut transaction,
                    &context,
                    customer_id,
                    &invoice_id,
                    -loyalty_points,
                    &format!("Redeemed on {invoice_number}"),
                    now,
                )
                .await?;
            }
            if loyalty_points_earned > 0 {
                write_loyalty_entry(
                    &mut transaction,
                    &context,
                    customer_id,
                    &invoice_id,
                    loyalty_points_earned,
                    &format!("Earned on {invoice_number}"),
                    now,
                )
                .await?;
            }
        }

        // A credit sale against a customer master posts the total to that
        // account in the same transaction as the invoice. Bills without a
        // customer id keep the pre-customer behavior and leave no balance.
        if credit_amount.paise() > 0 {
            if let Some(customer_id) = draft.customer_id.as_deref() {
                super::customers::write_credit_purchase_entry(
                    &mut transaction,
                    &context,
                    &invoice_id,
                    customer_id,
                    credit_amount,
                    now,
                )
                .await?;
            }
        }

        for line in &line_records {
            sqlx::query(
                "INSERT INTO invoice_lines
                    (id, invoice_id, medicine_id, batch_id, medicine_name, hsn_code,
                     batch_number, expiry_date, units, unit_price_paise, gst_rate,
                     taxable_paise, cgst_paise, sgst_paise, igst_paise, line_total_paise,
                     cost_per_unit_paise, discount_bp, discount_paise, free_units,
                     offer_name, price_source)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&line.id)
            .bind(&invoice_id)
            .bind(&line.medicine_id)
            .bind(&line.batch_id)
            .bind(&line.medicine_name)
            .bind(&line.hsn_code)
            .bind(&line.batch_number)
            .bind(&line.expiry)
            .bind(line.units)
            .bind(line.unit_price.paise())
            .bind(line.gst_rate_percent)
            .bind(line.taxable.paise())
            .bind(line.cgst.paise())
            .bind(line.sgst.paise())
            .bind(line.igst.paise())
            .bind(line.total.paise())
            .bind(line.cost_per_unit.paise())
            .bind(i64::from(line.discount_bp))
            .bind(line.discount.paise())
            .bind(line.free_units)
            .bind(line.offer_name.as_deref())
            .bind(&line.price_source)
            .execute(&mut *transaction)
            .await?;
        }

        if !scheduled_items.is_empty() {
            let prescription_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO prescriptions
                    (id, branch_id, invoice_id, patient_name, patient_address, patient_phone,
                     prescriber_name, prescriber_registration_number, prescription_number,
                     created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&prescription_id)
            .bind(&context.branch_id)
            .bind(&invoice_id)
            .bind(customer_name.as_deref().unwrap_or_default())
            .bind(patient_address.as_deref())
            .bind(customer_phone.as_deref())
            .bind(doctor_name.as_deref().unwrap_or_default())
            .bind(prescriber_registration.as_deref())
            .bind(prescription_number.as_deref())
            .bind(now)
            .execute(&mut *transaction)
            .await?;

            for item in &scheduled_items {
                sqlx::query(
                    "INSERT INTO prescription_items
                        (id, prescription_id, medicine_id, medicine_name, schedule,
                         batch_number, units)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&prescription_id)
                .bind(&item.medicine_id)
                .bind(&item.medicine_name)
                .bind(&item.schedule_code)
                .bind(&item.batch_number)
                .bind(item.units)
                .execute(&mut *transaction)
                .await?;
            }
        }

        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, 'INVOICE_ISSUED', 'invoice', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(actor_user_id)
        .bind(&invoice_id)
        .bind(now)
        .bind(format!(
            r#"{{"invoice_number":"{invoice_number}","total_paise":{}}}"#,
            payable.paise()
        ))
        .execute(&mut *transaction)
        .await?;

        let sync_payload = serde_json::json!({
            "invoice_number": invoice_number,
            "payment_mode": draft.payment_mode.code(),
            "taxable_paise": totals.taxable.paise(),
            "cgst_paise": totals.cgst.paise(),
            "sgst_paise": totals.sgst.paise(),
            "igst_paise": totals.igst.paise(),
            "round_off_paise": totals.round_off.paise(),
            "total_paise": payable.paise(),
            "discount_bp": discount_bp,
            "discount_paise": totals.discount.paise(),
            "tenders": tenders.iter().map(|tender| serde_json::json!({
                "mode": tender.mode.code(),
                "amount_paise": tender.amount.paise(),
            })).collect::<Vec<_>>(),
            "doctor_id": doctor_id,
            "doctor_commission_bp": doctor_commission_bp,
            "doctor_commission_paise": doctor_commission_paise,
            "customer_id": draft.customer_id.as_deref(),
            "customer_name": customer_name.as_deref(),
            "customer_phone": customer_phone.as_deref(),
            "patient_address": patient_address.as_deref(),
            "doctor_name": doctor_name.as_deref(),
            "prescriber_registration_number": prescriber_registration.as_deref(),
            "prescription_number": prescription_number.as_deref(),
            "fiscal_year": fiscal_year,
            "invoice_date": today.to_iso(),
            "customer_gstin": customer_gstin.as_deref(),
            "place_of_supply": place_of_supply.as_str(),
            "supply_type": resolved.supply_type.code(),
            "ship_to_gstin": resolved.ship_to_gstin.as_deref(),
            "ship_to_name": resolved.ship_to_name.as_deref(),
            "ship_to_address": resolved.ship_to_address.as_deref(),
            "ship_to_state": resolved.ship_to_state.as_deref(),
            "channel": channel,
            "trade_discount_bp": trade_discount_bp,
            "loyalty_points_earned": loyalty_points_earned,
            "loyalty_points_redeemed": loyalty_points,
            "loyalty_discount_paise": loyalty_discount.paise(),
            "created_at": now,
            "lines": line_records.iter().map(|line| serde_json::json!({
                "id": line.id,
                "schedule_code": line.schedule_code,
                "price_source": line.price_source,
                "medicine_id": line.medicine_id,
                "batch_id": line.batch_id,
                "medicine_name": line.medicine_name,
                "hsn_code": line.hsn_code,
                "batch_number": line.batch_number,
                "expiry": line.expiry,
                "units": line.units,
                "free_units": line.free_units,
                "offer_name": line.offer_name,
                "unit_price_paise": line.unit_price.paise(),
                "discount_bp": line.discount_bp,
                "discount_paise": line.discount.paise(),
                "gst_rate_percent": line.gst_rate_percent,
                "taxable_paise": line.taxable.paise(),
                "cgst_paise": line.cgst.paise(),
                "sgst_paise": line.sgst.paise(),
                "igst_paise": line.igst.paise(),
                "total_paise": line.total.paise(),
                "cost_per_unit_paise": line.cost_per_unit.paise(),
            })).collect::<Vec<_>>(),
        })
        .to_string();
        enqueue_sync_event(
            &mut transaction,
            &context,
            "invoice",
            &invoice_id,
            "create",
            &sync_payload,
            now,
        )
        .await?;

        transaction.commit().await?;

        let line_count =
            i64::try_from(line_records.len()).map_err(|_| StorageError::InventoryInconsistent)?;
        Ok(CompletedInvoice {
            invoice: InvoiceRecord {
                id: invoice_id,
                invoice_number,
                customer_name,
                doctor_name,
                payment_mode_code: draft.payment_mode.code().to_owned(),
                taxable: totals.taxable,
                gross: totals.gross,
                discount: totals.discount,
                discount_bp,
                cgst: totals.cgst,
                sgst: totals.sgst,
                igst: totals.igst,
                round_off: totals.round_off,
                total: payable,
                loyalty_points_earned,
                loyalty_points_redeemed: loyalty_points,
                loyalty_discount,
                created_at: now,
                line_count,
                tenders: tenders
                    .iter()
                    .map(|tender| TenderRecord {
                        mode_code: tender.mode.code().to_owned(),
                        amount: tender.amount,
                    })
                    .collect(),
            },
            lines: line_records,
        })
    }

    /// Reads the newest bills for the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the bills cannot be read.
    pub async fn recent_invoices(&self, limit: i64) -> Result<Vec<InvoiceRecord>, StorageError> {
        let context = self.branch_context().await?;
        let limit = limit.clamp(1, 100);
        let rows = sqlx::query(
            "SELECT i.id, i.invoice_number, i.customer_name, i.doctor_name, i.payment_mode,
                    i.taxable_paise, i.cgst_paise, i.sgst_paise, i.igst_paise,
                    i.round_off_paise, i.total_paise, i.created_at, i.discount_bp, i.discount_paise,
                    i.loyalty_points_earned, i.loyalty_points_redeemed,
                    i.loyalty_discount_paise,
                    (SELECT COUNT(*) FROM invoice_lines l WHERE l.invoice_id = i.id) AS line_count
             FROM invoices i
             WHERE i.branch_id = ?
             ORDER BY i.created_at DESC, i.invoice_number DESC
             LIMIT ?",
        )
        .bind(&context.branch_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        let mut records: Vec<InvoiceRecord> = rows
            .iter()
            .map(|row| {
                Ok(InvoiceRecord {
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
                })
            })
            .collect::<Result<Vec<InvoiceRecord>, StorageError>>()?;
        for record in &mut records {
            record.tenders = tenders_for_invoice(&self.pool, &record.id).await?;
        }
        Ok(records)
    }

    /// Reads the prescription register for a date range, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::NotConfigured`] before onboarding or a database
    /// error when the register cannot be read.
    pub async fn prescription_register(
        &self,
        from: BusinessDate,
        to: BusinessDate,
    ) -> Result<Vec<PrescriptionRecord>, StorageError> {
        let context = self.branch_context().await?;
        let from = from.to_iso();
        let to = to.to_iso();
        let rows = sqlx::query(
            "SELECT p.id, i.invoice_number,
                    date(i.created_at, 'unixepoch', 'localtime') AS invoice_date,
                    p.patient_name, p.patient_address, p.prescriber_name,
                    p.prescriber_registration_number, p.prescription_number
             FROM prescriptions p
             JOIN invoices i ON i.id = p.invoice_id
             WHERE p.branch_id = ?
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
             ORDER BY p.created_at DESC, i.invoice_number DESC",
        )
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_all(&self.pool)
        .await?;

        let item_rows = sqlx::query(
            "SELECT pi.prescription_id, pi.medicine_name, pi.schedule, pi.batch_number, pi.units
             FROM prescription_items pi
             JOIN prescriptions p ON p.id = pi.prescription_id
             JOIN invoices i ON i.id = p.invoice_id
             WHERE p.branch_id = ?
               AND date(i.created_at, 'unixepoch', 'localtime') BETWEEN ? AND ?
             ORDER BY pi.medicine_name",
        )
        .bind(&context.branch_id)
        .bind(&from)
        .bind(&to)
        .fetch_all(&self.pool)
        .await?;

        let mut items: HashMap<String, Vec<PrescriptionItemRecord>> = HashMap::new();
        for row in item_rows {
            items
                .entry(row.try_get("prescription_id")?)
                .or_default()
                .push(PrescriptionItemRecord {
                    medicine_name: row.try_get("medicine_name")?,
                    schedule_code: row.try_get("schedule")?,
                    batch_number: row.try_get("batch_number")?,
                    units: row.try_get("units")?,
                });
        }

        rows.iter()
            .map(|row| {
                let id: String = row.try_get("id")?;
                Ok(PrescriptionRecord {
                    invoice_number: row.try_get("invoice_number")?,
                    invoice_date: row.try_get("invoice_date")?,
                    patient_name: row.try_get("patient_name")?,
                    patient_address: row.try_get("patient_address")?,
                    prescriber_name: row.try_get("prescriber_name")?,
                    prescriber_registration_number: row
                        .try_get("prescriber_registration_number")?,
                    prescription_number: row.try_get("prescription_number")?,
                    items: items.remove(&id).unwrap_or_default(),
                })
            })
            .collect()
    }
}

async fn resolve_supply_context(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    customer_id: Option<&str>,
    supply: &SupplyDetails,
) -> Result<ResolvedSupply, StorageError> {
    let customer_gstin: Option<String> = match customer_id {
        Some(customer_id) => {
            sqlx::query_scalar("SELECT gstin FROM customers WHERE id = ? AND branch_id = ?")
                .bind(customer_id)
                .bind(branch_id)
                .fetch_optional(&mut **transaction)
                .await?
                .flatten()
        }
        None => None,
    };
    let seller_gstin: Option<String> =
        sqlx::query_scalar("SELECT gstin FROM branches WHERE id = ?")
            .bind(branch_id)
            .fetch_optional(&mut **transaction)
            .await?
            .flatten();
    let seller_state = state_code_from_gstin(seller_gstin.as_deref());
    Ok(supply.resolve(customer_gstin.as_deref(), &seller_state)?)
}

async fn customer_trade_terms(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    customer_id: &str,
) -> Result<(String, u16, Option<i64>, Option<i64>), StorageError> {
    let row = sqlx::query(
        "SELECT account_type, trade_discount_bp, credit_limit_paise, minimum_order_paise
         FROM customers WHERE id = ? AND branch_id = ?",
    )
    .bind(customer_id)
    .bind(branch_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(row) = row else {
        return Err(StorageError::CustomerNotFound);
    };
    let kind: String = row.try_get("account_type")?;
    let trade = if kind == "wholesale" {
        u16::try_from(row.try_get::<i64, _>("trade_discount_bp")?)
            .map_err(|_| StorageError::InventoryInconsistent)?
    } else {
        0
    };
    Ok((
        kind,
        trade,
        row.try_get::<Option<i64>, _>("credit_limit_paise")?,
        row.try_get::<Option<i64>, _>("minimum_order_paise")?,
    ))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "both remaining factors are at most 10,000"
)]
fn combined_discount_bp(line_bp: u16, trade_bp: u16) -> u16 {
    if trade_bp == 0 {
        return line_bp;
    }
    let line_remaining = u32::from(10_000 - line_bp);
    let trade_remaining = u32::from(10_000 - trade_bp);
    let remaining = (line_remaining * trade_remaining / 10_000) as u16;
    10_000 - remaining
}

#[expect(
    clippy::too_many_lines,
    reason = "one line resolves medicine, batches, offers, and free-unit allocation"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "pricing needs customer channel, discount and FEFO context"
)]
async fn sale_line_data(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    medicine_id: &str,
    units: i64,
    today: BusinessDate,
    discount_bp: u16,
    trade_discount_bp: u16,
    wholesale: bool,
    split_kind: GstSplit,
) -> Result<SaleLineData, StorageError> {
    let medicine_row = sqlx::query(
        "SELECT name, hsn_code, gst_rate, schedule, ptr_per_unit_paise FROM medicines
         WHERE id = ? AND branch_id = ? AND is_active = 1",
    )
    .bind(medicine_id)
    .bind(&context.branch_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(medicine_row) = medicine_row else {
        return Err(StorageError::MedicineNotFound);
    };
    let gst_rate: i64 = medicine_row.try_get("gst_rate")?;
    let gst_rate_percent =
        u8::try_from(gst_rate).map_err(|_| StorageError::InventoryInconsistent)?;
    let ptr = medicine_row
        .try_get::<Option<i64>, _>("ptr_per_unit_paise")?
        .map(Money::from_paise);
    let ptr_inclusive = ptr.map(|value| {
        let numerator = i128::from(value.paise()) * (100 + i128::from(gst_rate)) + 50;
        Money::from_paise(i64::try_from(numerator / 100).unwrap_or(i64::MAX))
    });
    let price_source = if wholesale && ptr.is_some() {
        "ptr"
    } else {
        "mrp"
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
    .fetch_all(&mut **transaction)
    .await?;

    let mut lots = Vec::with_capacity(rows.len());
    let mut batch_info = HashMap::with_capacity(rows.len());
    for row in rows {
        let lot_id: String = row.try_get("id")?;
        let expiry_text: String = row.try_get("expiry_date")?;
        let received_on: String = row.try_get("received_on")?;
        let mrp = Money::from_paise(row.try_get("mrp_per_unit_paise")?);
        batch_info.insert(
            lot_id.clone(),
            (
                row.try_get::<String, _>("batch_number")?,
                expiry_text.clone(),
                if wholesale {
                    ptr_inclusive.unwrap_or(mrp)
                } else {
                    mrp
                },
                mrp,
            ),
        );
        lots.push(StockLot {
            lot_id,
            expiry: BusinessDate::parse(&expiry_text)?,
            received_on: BusinessDate::parse(&received_on)?,
            units_available: row.try_get("units_on_hand")?,
            cost_per_unit: Money::from_paise(row.try_get("cost_per_unit_paise")?),
        });
    }

    let offers = active_offers_for(transaction, &context.branch_id, medicine_id, today).await?;
    let total_available: i64 = lots.iter().map(|lot| lot.units_available).sum();
    let average_price = if total_available > 0 {
        let mrp_weighted = lots.iter().try_fold(0_i128, |sum, lot| {
            let mrp = batch_info
                .get(&lot.lot_id)
                .map_or(0, |(_, _, _, mrp)| mrp.paise());
            sum.checked_add(i128::from(lot.units_available) * i128::from(mrp))
        });
        mrp_weighted
            .and_then(|mrp| i64::try_from(mrp / i128::from(total_available)).ok())
            .map_or(Money::ZERO, Money::from_paise)
    } else {
        Money::ZERO
    };
    let offer = select_offer(&offers, units, average_price, discount_bp);
    let free_units = offer.as_ref().map_or(0, |offer| offer.free_units);
    let requested_units = units
        .checked_add(free_units)
        .ok_or(BillingError::AmountOverflow)?;
    let offer_discount_bp = offer
        .as_ref()
        .map_or(discount_bp, |offer| offer.discount_bp);
    let effective_discount_bp = combined_discount_bp(offer_discount_bp, trade_discount_bp);

    let taken = allocate_fefo(&lots, requested_units, today)?;
    let mut allocations = Vec::with_capacity(taken.len());
    let mut paid_remaining = units;
    for allocation in taken {
        let lot = lots
            .iter()
            .find(|lot| lot.lot_id == allocation.lot_id)
            .ok_or(StorageError::InventoryInconsistent)?;
        let (batch_number, expiry, unit_price, mrp) = batch_info
            .get(&allocation.lot_id)
            .cloned()
            .ok_or(StorageError::InventoryInconsistent)?;
        let paid = allocation.units.min(paid_remaining).max(0);
        paid_remaining -= paid;
        let free = allocation.units - paid;
        allocations.push(SaleAllocation {
            batch_id: allocation.lot_id,
            batch_number,
            expiry,
            units: allocation.units,
            free_units: free,
            units_after: lot
                .units_available
                .checked_sub(allocation.units)
                .ok_or(StorageError::InventoryInconsistent)?,
            unit_price,
            mrp,
            cost_per_unit: allocation.cost_per_unit,
        });
    }

    let totals = discounted_allocation_totals(
        &allocations,
        gst_rate_percent,
        effective_discount_bp,
        split_kind,
    )?;
    Ok(SaleLineData {
        medicine: MedicineSaleInfo {
            name: medicine_row.try_get("name")?,
            hsn_code: medicine_row.try_get("hsn_code")?,
            gst_rate_percent,
            schedule_code: medicine_row.try_get("schedule")?,
            schedule_name: DrugSchedule::from_code(
                medicine_row.try_get::<String, _>("schedule")?.as_str(),
            )
            .map_or_else(
                || "Unknown".to_owned(),
                |schedule| schedule.label().to_owned(),
            ),
        },
        allocations,
        totals,
        offer,
        price_source: price_source.to_owned(),
    })
}

fn select_offer(
    offers: &[OfferRecord],
    units: i64,
    average_price: Money,
    manual_discount_bp: u16,
) -> Option<OfferApplication> {
    let gross = i128::from(units) * i128::from(average_price.paise());
    let mut best: Option<(i128, OfferApplication)> = None;
    for offer in offers {
        let (benefit, application) = match offer.kind {
            OfferKind::Percent { discount_bp } => {
                if discount_bp <= manual_discount_bp {
                    continue;
                }
                let benefit = gross
                    .checked_mul(i128::from(discount_bp))
                    .map_or(0, |value| value / 10_000);
                (
                    benefit,
                    OfferApplication::percent(
                        offer.id.clone(),
                        offer.name.clone(),
                        manual_discount_bp,
                        discount_bp,
                    ),
                )
            }
            OfferKind::BuyGet { .. } => {
                let free_units = offer.kind.free_units_for(units);
                if free_units <= 0 || free_units > 1_000 {
                    continue;
                }
                let benefit = i128::from(free_units) * i128::from(average_price.paise());
                (
                    benefit,
                    OfferApplication::buy_get(
                        offer.id.clone(),
                        offer.name.clone(),
                        manual_discount_bp,
                        free_units,
                    ),
                )
            }
        };
        if benefit > 0
            && best
                .as_ref()
                .is_none_or(|(best_benefit, _)| benefit > *best_benefit)
        {
            best = Some((benefit, application));
        }
    }
    best.map(|(_, application)| application)
}

fn discounted_allocation_totals(
    allocations: &[SaleAllocation],
    gst_rate_percent: u8,
    discount_bp: u16,
    split_kind: GstSplit,
) -> Result<Vec<LineTotals>, BillingError> {
    let mut cumulative_gross = 0_i64;
    let mut previous_discount = 0_i64;
    let mut totals = Vec::with_capacity(allocations.len());
    for allocation in allocations {
        let gross = allocation
            .paid_units()
            .checked_mul(allocation.unit_price.paise())
            .ok_or(BillingError::AmountOverflow)?;
        cumulative_gross = cumulative_gross
            .checked_add(gross)
            .ok_or(BillingError::AmountOverflow)?;
        // Round once on the whole draft-line gross. Cumulative differences
        // allocate its paise to FEFO batches without batch-split rounding drift.
        let cumulative = tax_inclusive_line_with_discount(
            1,
            Money::from_paise(cumulative_gross),
            0,
            discount_bp,
        )?;
        let discount = cumulative.discount.paise() - previous_discount;
        previous_discount = cumulative.discount.paise();
        let net = gross
            .checked_sub(discount)
            .ok_or(BillingError::AmountOverflow)?;
        let mut split = tax_inclusive_line_with_split(
            1,
            Money::from_paise(net),
            gst_rate_percent,
            0,
            split_kind,
        )?;
        split.gross = Money::from_paise(gross);
        split.discount = Money::from_paise(discount);
        totals.push(split);
    }
    Ok(totals)
}

fn optional_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BillingError, BusinessDate, CustomerDraft, CustomerKind, DrugSchedule, InventoryError,
        InvoiceDraft, MedicineDraft, Money, OfferDraft, OfferKind, PackConfiguration, PaymentMode,
        SaleLineDraft, StockReceipt, TenderDraft,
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

    fn receipt(units: i64) -> StockReceipt {
        StockReceipt {
            batch_number: "B-001".to_owned(),
            expiry: BusinessDate::parse("2999-12-31").unwrap(),
            units,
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
            payment_mode: PaymentMode::Upi,
            lines: vec![SaleLineDraft {
                medicine_id: medicine_id.to_owned(),
                units,
                discount_bp: 0,
            }],
        }
    }

    async fn configured_database() -> (tempfile::TempDir, Database, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding_draft()).await.unwrap();
        let medicine_id = database.create_medicine(&medicine_draft()).await.unwrap();
        database
            .receive_stock(&medicine_id, &receipt(40), None)
            .await
            .unwrap();
        (directory, database, medicine_id)
    }

    #[tokio::test]
    async fn sync_configured_terminal_issues_terminal_series_and_rich_payload() {
        let (_directory, database, medicine_id) = configured_database().await;
        let plain = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        assert!(
            plain.invoice.invoice_number.starts_with("B1P1/"),
            "{}",
            plain.invoice.invoice_number
        );

        let installation = database.installation().await.unwrap().unwrap();
        sqlx::query(
            "INSERT INTO remote_sync_settings
                 (tenant_id, branch_id, terminal_id, endpoint, device_id, device_secret, updated_at)
             VALUES (?, ?, ?, 'http://127.0.0.1:8787', 'device-1', 'secret', 0)",
        )
        .bind(&installation.tenant_id)
        .bind(&installation.branch_id)
        .bind(&installation.terminal_id)
        .execute(&database.pool)
        .await
        .unwrap();

        let suffixed = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        assert!(
            suffixed.invoice.invoice_number.starts_with("B1P1-POS-01/"),
            "{}",
            suffixed.invoice.invoice_number
        );

        let payload_json: String =
            sqlx::query_scalar("SELECT payload_json FROM sync_outbox WHERE entity_id = ?")
                .bind(&suffixed.invoice.id)
                .fetch_one(&database.pool)
                .await
                .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap();
        assert_eq!(payload["patient_address"], "12 Anna Salai, Chennai");
        assert!(payload["fiscal_year"].as_str().is_some());
        assert!(payload["invoice_date"].as_str().is_some());
        assert_eq!(payload["lines"][0]["id"], suffixed.lines[0].id);
        assert_eq!(payload["lines"][0]["schedule_code"], "general");
    }

    #[tokio::test]
    async fn second_terminal_in_branch_issues_terminal_series() {
        let (_directory, database, medicine_id) = configured_database().await;
        let branch_id: String = sqlx::query_scalar("SELECT id FROM branches LIMIT 1")
            .fetch_one(&database.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO terminals (id, branch_id, name, code, created_at, updated_at)
             VALUES ('terminal-2', ?, 'Counter 2', 'POS2', 0, 0)",
        )
        .bind(&branch_id)
        .execute(&database.pool)
        .await
        .unwrap();

        let issued = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        assert!(
            issued.invoice.invoice_number.starts_with("B1P1-"),
            "{}",
            issued.invoice.invoice_number
        );
    }

    #[tokio::test]
    async fn wholesale_trade_discount_and_credit_limit_apply() {
        let (_directory, database, medicine_id) = configured_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Wholesale Buyer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: Some("33AAACB1234C1Z5".to_owned()),
                kind: CustomerKind::Wholesale,
                trade_discount_bp: 500,
                credit_limit: Some(Money::from_paise(1_000)),
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let draft = InvoiceDraft {
            tenders: Vec::new(),
            customer_id: Some(customer_id.clone()),
            customer_name: Some("Wholesale Buyer".to_owned()),
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Credit,
            lines: vec![SaleLineDraft {
                medicine_id: medicine_id.clone(),
                units: 3,
                discount_bp: 0,
            }],
        };

        let quote = database.quote_invoice(&draft).await.unwrap();
        assert_eq!(quote.lines[0].discount_bp, 500);
        assert!(quote.totals.taxable < Money::from_paise(53_571));
        assert!(matches!(
            database.create_invoice(&draft, None).await,
            Err(StorageError::CreditLimitExceeded { .. })
        ));

        database
            .update_customer(
                &customer_id,
                &CustomerDraft {
                    name: "Wholesale Buyer".to_owned(),
                    phone: String::new(),
                    address: None,
                    gstin: Some("33AAACB1234C1Z5".to_owned()),
                    kind: CustomerKind::Wholesale,
                    trade_discount_bp: 500,
                    credit_limit: Some(Money::from_paise(100_000)),
                    minimum_order: None,
                    is_active: true,
                },
            )
            .await
            .unwrap();
        let completed = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(completed.invoice.total, Money::from_paise(57_000));
        assert_eq!(completed.lines[0].discount_bp, 500);
        assert_eq!(completed.invoice.discount_bp, 500);
        assert!(completed.invoice.taxable < Money::from_paise(53_571));
        let outstanding = database.customer_outstandings(true).await.unwrap();
        assert_eq!(outstanding[0].kind, CustomerKind::Wholesale);
        assert_eq!(outstanding[0].trade_discount_bp, 500);
    }

    async fn retail_customer(database: &Database) -> String {
        database
            .create_customer(&CustomerDraft {
                name: "Meena".to_owned(),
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
            .unwrap()
    }

    #[tokio::test]
    async fn split_tender_posts_rows_and_credit_portion_only() {
        let (_directory, database, medicine_id) = configured_database().await;
        let customer_id = retail_customer(&database).await;
        let mut draft = bill(&medicine_id, 2);
        draft.customer_id = Some(customer_id.clone());
        draft.payment_mode = PaymentMode::Cash;
        draft.tenders = vec![
            TenderDraft {
                mode: PaymentMode::Cash,
                amount: Money::from_paise(15_000),
            },
            TenderDraft {
                mode: PaymentMode::Credit,
                amount: Money::from_paise(25_000),
            },
        ];

        let completed = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(completed.invoice.payment_mode_code, "cash");
        assert_eq!(completed.invoice.total, Money::from_paise(40_000));
        assert_eq!(
            completed
                .invoice
                .tenders
                .iter()
                .map(|tender| (tender.mode_code.as_str(), tender.amount.paise()))
                .collect::<Vec<_>>(),
            [("cash", 15_000), ("credit", 25_000)]
        );

        let outstanding = database.customer_outstandings(true).await.unwrap();
        let meena = outstanding
            .iter()
            .find(|customer| customer.customer_id == customer_id)
            .unwrap();
        assert_eq!(meena.outstanding, Money::from_paise(25_000));

        let recent = database.recent_invoices(1).await.unwrap();
        assert_eq!(recent[0].tenders.len(), 2);
        assert_eq!(recent[0].tenders[1].mode_code, "credit");
    }

    #[tokio::test]
    async fn tender_mismatch_rolls_back_the_whole_sale() {
        let (_directory, database, medicine_id) = configured_database().await;
        let mut draft = bill(&medicine_id, 2);
        draft.payment_mode = PaymentMode::Cash;
        draft.tenders = vec![TenderDraft {
            mode: PaymentMode::Cash,
            amount: Money::from_paise(39_999),
        }];

        assert!(matches!(
            database.create_invoice(&draft, None).await,
            Err(StorageError::TenderMismatch {
                expected: 40_000,
                actual: 39_999
            })
        ));
        assert!(database.recent_invoices(5).await.unwrap().is_empty());
        assert_eq!(database.medicines().await.unwrap()[0].units_on_hand, 40);
    }

    #[tokio::test]
    async fn zero_payable_bill_has_no_tenders() {
        let (_directory, database, medicine_id) = configured_database().await;
        let mut draft = bill(&medicine_id, 1);
        draft.lines[0].discount_bp = 10_000;
        let completed = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(completed.invoice.total, Money::ZERO);
        assert!(completed.invoice.tenders.is_empty());
    }

    #[tokio::test]
    async fn wholesale_trade_discount_compounds_with_a_percent_offer() {
        let (_directory, database, medicine_id) = configured_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Wholesale Buyer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: Some("33AAACB1234C1Z5".to_owned()),
                kind: CustomerKind::Wholesale,
                trade_discount_bp: 500,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let today = database.business_date().await.unwrap();
        database
            .create_offer(
                &OfferDraft {
                    name: "Ten percent".to_owned(),
                    medicine_id: Some(medicine_id.clone()),
                    kind: OfferKind::Percent { discount_bp: 1_000 },
                    starts_on: today,
                    ends_on: today,
                    is_active: true,
                },
                None,
            )
            .await
            .unwrap();
        let draft = InvoiceDraft {
            tenders: Vec::new(),
            customer_id: Some(customer_id),
            customer_name: Some("Wholesale Buyer".to_owned()),
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Upi,
            lines: vec![SaleLineDraft {
                medicine_id,
                units: 3,
                discount_bp: 0,
            }],
        };
        let quote = database.quote_invoice(&draft).await.unwrap();
        assert_eq!(quote.lines[0].discount_bp, 1_450);
        assert_eq!(quote.totals.grand_total, Money::from_paise(51_300));
        let completed = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(completed.invoice.total, Money::from_paise(51_300));
        assert_eq!(quote.totals.grand_total, completed.invoice.total);
    }

    #[tokio::test]
    async fn wholesale_ptr_overrides_mrp_and_snapshots_the_price_source() {
        let (_directory, database, medicine_id) = configured_database().await;
        database
            .update_medicine_terms(
                &medicine_id,
                None,
                None,
                Some(Money::from_paise(15_000)),
                None,
            )
            .await
            .unwrap();
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "PTR Buyer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Wholesale,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let draft = InvoiceDraft {
            tenders: Vec::new(),
            customer_id: Some(customer_id),
            customer_name: Some("PTR Buyer".to_owned()),
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Upi,
            lines: vec![SaleLineDraft {
                medicine_id: medicine_id.clone(),
                units: 2,
                discount_bp: 0,
            }],
        };
        let quote = database.quote_invoice(&draft).await.unwrap();
        assert_eq!(quote.lines[0].unit_price, Some(Money::from_paise(16_800)));
        assert_eq!(quote.lines[0].mrp, Some(Money::from_paise(20_000)));
        assert_eq!(quote.totals.grand_total, Money::from_paise(33_600));
        let completed = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(completed.lines[0].unit_price, Money::from_paise(16_800));
        assert_eq!(completed.lines[0].price_source, "ptr");
        assert_eq!(completed.invoice.taxable, Money::from_paise(30_000));
        assert_eq!(completed.invoice.total, Money::from_paise(33_600));
    }

    #[tokio::test]
    async fn wholesale_minimum_order_blocks_small_bills() {
        let (_directory, database, medicine_id) = configured_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Minimum Buyer".to_owned(),
                phone: String::new(),
                address: None,
                gstin: None,
                kind: CustomerKind::Wholesale,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: Some(Money::from_paise(50_000)),
                is_active: true,
            })
            .await
            .unwrap();
        let draft = InvoiceDraft {
            tenders: Vec::new(),
            customer_id: Some(customer_id),
            customer_name: Some("Minimum Buyer".to_owned()),
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Upi,
            lines: vec![SaleLineDraft {
                medicine_id,
                units: 2,
                discount_bp: 0,
            }],
        };
        assert!(matches!(
            database.create_invoice(&draft, None).await,
            Err(StorageError::MinimumOrderNotMet { .. })
        ));
    }

    #[tokio::test]
    async fn checkout_issues_an_invoice_with_gst_and_deducts_stock() {
        let (_directory, database, medicine_id) = configured_database().await;

        let completed = database
            .create_invoice(&bill(&medicine_id, 3), None)
            .await
            .unwrap();

        assert!(completed.invoice.invoice_number.starts_with("B1P1/"));
        assert!(completed.invoice.invoice_number.ends_with("/0001"));
        assert_eq!(completed.invoice.payment_mode_code, "upi");
        assert_eq!(completed.invoice.customer_name.as_deref(), Some("Meena"));
        assert_eq!(completed.invoice.doctor_name.as_deref(), Some("Dr. Priya"));
        assert_eq!(completed.invoice.line_count, 1);
        assert_eq!(completed.invoice.total, Money::from_paise(60_000));
        assert_eq!(completed.invoice.taxable, Money::from_paise(53_571));
        assert_eq!(completed.invoice.cgst, Money::from_paise(3_214));
        assert_eq!(completed.invoice.sgst, Money::from_paise(3_215));
        assert_eq!(completed.invoice.round_off, Money::ZERO);

        assert_eq!(completed.lines.len(), 1);
        let line = &completed.lines[0];
        assert_eq!(line.medicine_id, medicine_id);
        assert_eq!(line.medicine_name, "Paracetamol 500");
        assert_eq!(line.batch_number, "B-001");
        assert_eq!(line.units, 3);
        assert_eq!(line.unit_price, Money::from_paise(20_000));
        assert_eq!(line.gst_rate_percent, 12);

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 37);

        let movements = database.stock_movements(&medicine_id).await.unwrap();
        let sale = movements
            .iter()
            .find(|movement| movement.kind_code == "sale")
            .unwrap();
        assert_eq!(sale.units_delta, -3);
        assert_eq!(sale.units_after, 37);
        assert_eq!(
            sale.reference.as_deref(),
            Some(completed.invoice.invoice_number.as_str())
        );

        let stored_line: (i64, i64, i64, String) = sqlx::query_as(
            "SELECT units, unit_price_paise, line_total_paise, batch_number
             FROM invoice_lines",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(stored_line, (3, 20_000, 60_000, "B-001".to_owned()));

        let stored_total: i64 = sqlx::query_scalar("SELECT total_paise FROM invoices")
            .fetch_one(&database.pool)
            .await
            .unwrap();
        assert_eq!(stored_total, 60_000);
    }

    #[tokio::test]
    async fn quote_matches_the_completed_invoice() {
        let (_directory, database, medicine_id) = configured_database().await;
        let draft = bill(&medicine_id, 3);

        let quote = database.quote_invoice(&draft).await.unwrap();
        let completed = database.create_invoice(&draft, None).await.unwrap();

        assert_eq!(quote.totals.taxable, completed.invoice.taxable);
        assert_eq!(quote.totals.cgst, completed.invoice.cgst);
        assert_eq!(quote.totals.sgst, completed.invoice.sgst);
        assert_eq!(quote.totals.round_off, completed.invoice.round_off);
        assert_eq!(quote.totals.grand_total, completed.invoice.total);
        assert_eq!(quote.lines.len(), 1);
        assert_eq!(quote.lines[0].medicine_name, "Paracetamol 500");
        assert_eq!(quote.lines[0].units, 3);
        assert_eq!(quote.lines[0].total, Money::from_paise(60_000));
        assert_eq!(quote.lines[0].unit_price, Some(Money::from_paise(20_000)));
        assert_eq!(quote.lines[0].batch_number.as_deref(), Some("B-001"));
        assert_eq!(quote.lines[0].expiry.as_deref(), Some("2999-12-31"));
        assert_eq!(
            quote.lines[0].purchase_rate,
            Some(Money::from_paise(12_500))
        );
        assert_eq!(quote.lines[0].sales_rate, Some(Money::from_paise(20_000)));
        assert_eq!(quote.lines[0].mrp, Some(Money::from_paise(20_000)));
        assert_eq!(quote.lines[0].schedule_code, "general");
        assert_eq!(quote.lines[0].schedule_name, "General");
        assert_eq!(quote.totals.grand_total, completed.invoice.total);

        // A quote may allocate one medicine across differently priced batches;
        // the POS must not present an invented single rate in that case.
        let mut second_batch = receipt(5);
        second_batch.batch_number = "B-002".to_owned();
        second_batch.mrp_per_unit = Money::from_paise(21_000);
        database
            .receive_stock(&medicine_id, &second_batch, None)
            .await
            .unwrap();
        let mixed_draft = bill(&medicine_id, 38);
        let mixed = database.quote_invoice(&mixed_draft).await.unwrap();
        assert_eq!(mixed.lines[0].unit_price, None);
        let mixed_completed = database.create_invoice(&mixed_draft, None).await.unwrap();
        assert_eq!(mixed_completed.lines.len(), 2);
        assert_eq!(mixed.totals.grand_total, mixed_completed.invoice.total);
    }

    #[tokio::test]
    async fn discounted_quote_and_invoice_persist_the_same_net_totals() {
        let (_directory, database, medicine_id) = configured_database().await;
        let mut draft = bill(&medicine_id, 3);
        draft.lines[0].discount_bp = 1_000;

        let quote = database.quote_invoice(&draft).await.unwrap();
        let completed = database.create_invoice(&draft, None).await.unwrap();

        assert_eq!(quote.totals.gross, Money::from_paise(60_000));
        assert_eq!(quote.totals.discount, Money::from_paise(6_000));
        assert_eq!(quote.totals.grand_total, Money::from_paise(54_000));
        assert_eq!(quote.totals, completed.invoice.totals());
        assert_eq!(completed.lines[0].discount_bp, 1_000);
        assert_eq!(completed.lines[0].discount, Money::from_paise(6_000));

        let stored: (i64, i64, i64) = sqlx::query_as(
            "SELECT discount_bp, discount_paise, line_total_paise FROM invoice_lines",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap();
        assert_eq!(stored, (1_000, 6_000, 54_000));
        let header: (i64, i64, i64) =
            sqlx::query_as("SELECT discount_bp, discount_paise, total_paise FROM invoices")
                .fetch_one(&database.pool)
                .await
                .unwrap();
        assert_eq!(header, (1_000, 6_000, 54_000));
        let history = database.recent_invoices(1).await.unwrap();
        assert_eq!(history[0].totals(), quote.totals);
        let detail = database
            .invoice_by_number(&completed.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(detail.invoice.totals(), quote.totals);
        assert_eq!(detail.lines[0].discount_bp, 1_000);
        assert_eq!(detail.lines[0].discount, Money::from_paise(6_000));
    }

    #[tokio::test]
    async fn fefo_quote_details_remain_common_only_when_allocations_agree() {
        let (_directory, database, medicine_id) = configured_database().await;
        let mut early = receipt(2);
        early.batch_number = "B-EARLY".to_owned();
        early.expiry = BusinessDate::parse("2998-01-31").unwrap();
        early.cost_per_unit = Money::from_paise(11_000);
        early.mrp_per_unit = Money::from_paise(19_000);
        database
            .receive_stock(&medicine_id, &early, None)
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 3);
        draft.lines[0].discount_bp = 1_000;
        let quote = database.quote_invoice(&draft).await.unwrap();
        let line = &quote.lines[0];
        assert_eq!(line.batch_number, None);
        assert_eq!(line.expiry, None);
        assert_eq!(line.purchase_rate, None);
        assert_eq!(line.sales_rate, None);
        assert_eq!(line.unit_price, None);
        assert_eq!(line.mrp, None);
        assert_eq!(line.gross, Money::from_paise(58_000));
        assert_eq!(line.discount, Money::from_paise(5_800));
        assert_eq!(line.total, Money::from_paise(52_200));

        let invoice = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(invoice.invoice.totals(), quote.totals);
        assert_eq!(invoice.lines[0].batch_number, "B-EARLY");
        assert_eq!(invoice.lines[0].expiry, "2998-01-31");
        assert_eq!(invoice.lines[0].cost_per_unit, Money::from_paise(11_000));
        assert_eq!(invoice.lines[0].unit_price, Money::from_paise(19_000));
        assert_eq!(invoice.lines[0].units, 2);
        assert_eq!(invoice.lines[1].batch_number, "B-001");
        assert_eq!(invoice.lines[1].units, 1);

        early.units = 1;
        early.expiry = receipt(1).expiry;
        early.cost_per_unit = receipt(1).cost_per_unit;
        early.mrp_per_unit = receipt(1).mrp_per_unit;
        database
            .receive_stock(&medicine_id, &early, None)
            .await
            .unwrap();
        let common = database
            .quote_invoice(&bill(&medicine_id, 40))
            .await
            .unwrap();
        assert_eq!(common.lines[0].batch_number, None);
        assert_eq!(common.lines[0].expiry.as_deref(), Some("2999-12-31"));
        assert_eq!(
            common.lines[0].purchase_rate,
            Some(Money::from_paise(12_500))
        );
        assert_eq!(common.lines[0].unit_price, Some(Money::from_paise(20_000)));
        assert_eq!(common.lines[0].mrp, Some(Money::from_paise(20_000)));
    }

    #[tokio::test]
    async fn discount_rounds_once_across_fefo_batches() {
        let (_directory, database, medicine_id) = configured_database().await;
        sqlx::query(
            "UPDATE batches SET units_on_hand = 1, mrp_per_unit_paise = 105 WHERE medicine_id = ?",
        )
        .bind(&medicine_id)
        .execute(&database.pool)
        .await
        .unwrap();
        let mut second = receipt(1);
        second.batch_number = "B-SECOND".to_owned();
        second.expiry = BusinessDate::parse("2999-12-30").unwrap();
        second.mrp_per_unit = Money::from_paise(105);
        database
            .receive_stock(&medicine_id, &second, None)
            .await
            .unwrap();
        let mut draft = bill(&medicine_id, 2);
        draft.lines[0].discount_bp = 1_000;
        let quote = database.quote_invoice(&draft).await.unwrap();
        let invoice = database.create_invoice(&draft, None).await.unwrap();

        assert_eq!(quote.totals.gross, Money::from_paise(210));
        assert_eq!(quote.totals.discount, Money::from_paise(21));
        assert_eq!(quote.totals.total, Money::from_paise(189));
        assert_eq!(quote.totals, invoice.invoice.totals());
        assert_eq!(invoice.lines[0].discount, Money::from_paise(11));
        assert_eq!(invoice.lines[1].discount, Money::from_paise(10));
        assert_eq!(invoice.lines[0].total, Money::from_paise(94));
        assert_eq!(invoice.lines[1].total, Money::from_paise(95));
        assert_eq!(quote.lines[0].unit_price, Some(Money::from_paise(105)));
    }

    #[tokio::test]
    async fn quote_details_ignore_expired_stock_even_when_catalog_hints_point_to_it() {
        let (_directory, database, medicine_id) = configured_database().await;
        let mut expired = receipt(1);
        expired.batch_number = "B-EXPIRED".to_owned();
        expired.expiry = BusinessDate::parse("2998-01-31").unwrap();
        expired.mrp_per_unit = Money::from_paise(1);
        let received = database
            .receive_stock(&medicine_id, &expired, None)
            .await
            .unwrap();
        sqlx::query("UPDATE batches SET expiry_date = '2000-01-31' WHERE id = ?")
            .bind(&received.batch_id)
            .execute(&database.pool)
            .await
            .unwrap();

        let quote = database
            .quote_invoice(&bill(&medicine_id, 1))
            .await
            .unwrap();
        assert_eq!(quote.lines[0].batch_number.as_deref(), Some("B-001"));
        assert_eq!(quote.lines[0].expiry.as_deref(), Some("2999-12-31"));
        assert_eq!(quote.lines[0].unit_price, Some(Money::from_paise(20_000)));
        assert_eq!(quote.lines[0].mrp, Some(Money::from_paise(20_000)));
        let invoice = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        assert_eq!(quote.totals, invoice.invoice.totals());
        assert_eq!(invoice.lines[0].batch_number, "B-001");
    }

    #[tokio::test]
    async fn full_discount_persists_zero_payable_and_zero_gst() {
        let (_directory, database, medicine_id) = configured_database().await;
        let mut draft = bill(&medicine_id, 2);
        draft.lines[0].discount_bp = 10_000;
        let quote = database.quote_invoice(&draft).await.unwrap();
        let invoice = database.create_invoice(&draft, None).await.unwrap();
        assert_eq!(quote.totals.gross, Money::from_paise(40_000));
        assert_eq!(quote.totals.discount, Money::from_paise(40_000));
        assert_eq!(quote.totals.taxable, Money::ZERO);
        assert_eq!(quote.totals.cgst, Money::ZERO);
        assert_eq!(quote.totals.sgst, Money::ZERO);
        assert_eq!(quote.totals.grand_total, Money::ZERO);
        assert_eq!(quote.totals, invoice.invoice.totals());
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
        assert_eq!(returned.total, Money::ZERO);
    }

    #[tokio::test]
    async fn discount_migration_preserves_existing_invoice_amounts_and_defaults_to_zero() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../migrations/0003_billing.sql"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::raw_sql(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO invoices (id, tenant_id, branch_id, invoice_number, fiscal_year,
                payment_mode, taxable_paise, cgst_paise, sgst_paise, round_off_paise,
                total_paise, status, created_at)
             VALUES ('old', 'tenant', 'branch', 'OLD/1', '26-27', 'cash', 893, 53, 54, 0, 1000, 'completed', 0);
             INSERT INTO invoice_lines (id, invoice_id, medicine_id, batch_id, medicine_name,
                hsn_code, batch_number, expiry_date, units, unit_price_paise, gst_rate,
                taxable_paise, cgst_paise, sgst_paise, line_total_paise, cost_per_unit_paise)
             VALUES ('line', 'old', 'medicine', 'batch', 'Old medicine', '3004', 'OLD',
                '2999-12-31', 1, 1000, 12, 893, 53, 54, 1000, 500);"
        ).execute(&pool).await.unwrap();
        sqlx::raw_sql(include_str!("../migrations/0015_line_discounts.sql"))
            .execute(&pool)
            .await
            .unwrap();
        let header: (i64, i64, i64) =
            sqlx::query_as("SELECT total_paise, discount_bp, discount_paise FROM invoices")
                .fetch_one(&pool)
                .await
                .unwrap();
        let line: (i64, i64, i64) = sqlx::query_as(
            "SELECT line_total_paise, discount_bp, discount_paise FROM invoice_lines",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(header, (1000, 0, 0));
        assert_eq!(line, (1000, 0, 0));
    }

    #[tokio::test]
    async fn invoice_numbers_increment_for_the_branch() {
        let (_directory, database, medicine_id) = configured_database().await;

        let first = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        let second = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();

        assert!(first.invoice.invoice_number.ends_with("/0001"));
        assert!(second.invoice.invoice_number.ends_with("/0002"));

        let recent = database.recent_invoices(10).await.unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].invoice_number, second.invoice.invoice_number);
    }

    #[tokio::test]
    async fn checkout_rejects_more_than_available_stock() {
        let (_directory, database, medicine_id) = configured_database().await;

        let result = database.create_invoice(&bill(&medicine_id, 41), None).await;

        assert!(matches!(
            result,
            Err(StorageError::Inventory(
                InventoryError::InsufficientStock { .. }
            ))
        ));
        assert!(database.recent_invoices(10).await.unwrap().is_empty());
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 40);
    }

    #[tokio::test]
    async fn scheduled_medicines_need_prescription_details_and_enter_the_register() {
        let (_directory, database, _medicine_id) = configured_database().await;
        let mut scheduled = medicine_draft();
        scheduled.name = "Amoxicillin 500".to_owned();
        scheduled.barcode = Some("8901234567891".to_owned());
        scheduled.schedule = DrugSchedule::H1;
        let scheduled_id = database.create_medicine(&scheduled).await.unwrap();
        database
            .receive_stock(&scheduled_id, &receipt(10), None)
            .await
            .unwrap();

        let scheduled_quote = database
            .quote_invoice(&bill(&scheduled_id, 2))
            .await
            .unwrap();
        assert_eq!(scheduled_quote.lines[0].schedule_code, "h1");
        assert_eq!(scheduled_quote.lines[0].schedule_name, "Schedule H1");

        let mut missing_details = bill(&scheduled_id, 2);
        missing_details.patient_address = None;
        missing_details.prescriber_registration_number = None;
        let rejected = database.create_invoice(&missing_details, None).await;
        assert!(matches!(
            rejected,
            Err(StorageError::Billing(
                BillingError::PrescriptionDetailsRequired
            ))
        ));
        let date = database.business_date().await.unwrap();
        assert!(
            database
                .prescription_register(date, date)
                .await
                .unwrap()
                .is_empty()
        );
        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 10);

        let completed = database
            .create_invoice(&bill(&scheduled_id, 2), None)
            .await
            .unwrap();
        let register = database.prescription_register(date, date).await.unwrap();

        assert_eq!(register.len(), 1);
        assert_eq!(register[0].invoice_number, completed.invoice.invoice_number);
        assert_eq!(register[0].patient_name, "Meena");
        assert_eq!(
            register[0].patient_address.as_deref(),
            Some("12 Anna Salai, Chennai")
        );
        assert_eq!(register[0].prescriber_name, "Dr. Priya");
        assert_eq!(
            register[0].prescriber_registration_number.as_deref(),
            Some("TN-MC-1234")
        );
        assert_eq!(register[0].items.len(), 1);
        assert_eq!(register[0].items[0].medicine_name, "Amoxicillin 500");
        assert_eq!(register[0].items[0].schedule_code, "h1");
        assert_eq!(register[0].items[0].units, 2);
    }

    #[tokio::test]
    async fn general_medicines_stay_out_of_the_prescription_register() {
        let (_directory, database, medicine_id) = configured_database().await;

        database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();

        let date = database.business_date().await.unwrap();
        assert!(
            database
                .prescription_register(date, date)
                .await
                .unwrap()
                .is_empty()
        );
    }

    fn offer(kind: OfferKind, medicine_id: Option<String>) -> OfferDraft {
        OfferDraft {
            name: "Counter scheme".to_owned(),
            medicine_id,
            kind,
            starts_on: BusinessDate::parse("2000-01-01").unwrap(),
            ends_on: BusinessDate::parse("2999-12-31").unwrap(),
            is_active: true,
        }
    }

    #[tokio::test]
    async fn percent_offer_applies_the_better_line_discount() {
        let (_directory, database, medicine_id) = configured_database().await;
        database
            .create_offer(
                &offer(
                    OfferKind::Percent { discount_bp: 1_000 },
                    Some(medicine_id.clone()),
                ),
                None,
            )
            .await
            .unwrap();

        let quote = database
            .quote_invoice(&bill(&medicine_id, 1))
            .await
            .unwrap();

        assert_eq!(quote.lines[0].discount_bp, 1_000);
        assert_eq!(quote.lines[0].offer_name.as_deref(), Some("Counter scheme"));
        assert_eq!(quote.lines[0].discount, Money::from_paise(2_000));
        assert_eq!(quote.lines[0].total, Money::from_paise(18_000));

        let completed = database
            .create_invoice(&bill(&medicine_id, 1), None)
            .await
            .unwrap();
        assert_eq!(completed.invoice.total, Money::from_paise(18_000));
        assert_eq!(completed.lines[0].discount_bp, 1_000);
        assert_eq!(
            completed.lines[0].offer_name.as_deref(),
            Some("Counter scheme")
        );
    }

    #[tokio::test]
    async fn buy_get_offer_dispenses_free_stock_but_charges_only_paid_units() {
        let (_directory, database, medicine_id) = configured_database().await;
        database
            .create_offer(
                &offer(
                    OfferKind::BuyGet {
                        buy_units: 2,
                        free_units: 1,
                    },
                    Some(medicine_id.clone()),
                ),
                None,
            )
            .await
            .unwrap();

        let quote = database
            .quote_invoice(&bill(&medicine_id, 2))
            .await
            .unwrap();
        assert_eq!(quote.lines[0].units, 2);
        assert_eq!(quote.lines[0].free_units, 1);
        assert_eq!(quote.lines[0].total, Money::from_paise(40_000));

        let completed = database
            .create_invoice(&bill(&medicine_id, 2), None)
            .await
            .unwrap();
        assert_eq!(completed.invoice.total, Money::from_paise(40_000));
        assert_eq!(completed.lines[0].units, 3);
        assert_eq!(completed.lines[0].free_units, 1);

        let medicines = database.medicines().await.unwrap();
        assert_eq!(medicines[0].units_on_hand, 37);
        let movements = database.stock_movements(&medicine_id).await.unwrap();
        let sale = movements
            .iter()
            .find(|movement| movement.kind_code == "sale")
            .unwrap();
        assert_eq!(sale.units_delta, -3);
        assert_eq!(sale.units_after, 37);
    }

    #[tokio::test]
    async fn free_scheme_units_are_not_returnable_for_refund() {
        let (_directory, database, medicine_id) = configured_database().await;
        database
            .create_offer(
                &offer(
                    OfferKind::BuyGet {
                        buy_units: 2,
                        free_units: 1,
                    },
                    Some(medicine_id.clone()),
                ),
                None,
            )
            .await
            .unwrap();
        let completed = database
            .create_invoice(&bill(&medicine_id, 2), None)
            .await
            .unwrap();
        assert_eq!(completed.lines[0].units, 3);
        assert_eq!(completed.lines[0].free_units, 1);

        let detail = database
            .invoice_by_number(&completed.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        let line = &detail.lines[0];
        assert_eq!(line.sold_units, 2);
        assert_eq!(line.returnable_units, 2);

        assert!(matches!(
            database
                .create_sales_return(&completed.invoice.invoice_number, &line.id, 3, None, None,)
                .await,
            Err(StorageError::Billing(BillingError::ReturnExceedsSold {
                available: 2,
                ..
            }))
        ));
        let returned = database
            .create_sales_return(&completed.invoice.invoice_number, &line.id, 2, None, None)
            .await
            .unwrap();
        assert_eq!(returned.units, 2);
        assert_eq!(returned.total, Money::from_paise(40_000));
        let after = database
            .invoice_by_number(&completed.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.lines[0].returnable_units, 0);
        assert_eq!(database.medicines().await.unwrap()[0].units_on_hand, 39);
    }

    #[tokio::test]
    async fn a_fully_redeemed_credit_bill_skips_the_zero_ledger_entry() {
        let (_directory, database, medicine_id) = configured_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Meena".to_owned(),
                phone: "9876543210".to_owned(),
                address: None,
                gstin: None,
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let (tenant_id, branch_id): (String, String) =
            sqlx::query_as("SELECT tenant_id, id FROM branches LIMIT 1")
                .fetch_one(&database.pool)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO loyalty_entries
                (id, tenant_id, branch_id, customer_id, invoice_id, points_delta, note, created_at)
             VALUES ('manual-points', ?, ?, ?, NULL, 600, 'Test opening points', 1)",
        )
        .bind(&tenant_id)
        .bind(&branch_id)
        .bind(&customer_id)
        .execute(&database.pool)
        .await
        .unwrap();

        let mut bill = bill(&medicine_id, 3);
        bill.customer_id = Some(customer_id.clone());
        bill.payment_mode = PaymentMode::Credit;
        let completed = database
            .create_invoice_with_loyalty(&bill, 600, None)
            .await
            .unwrap();

        assert_eq!(completed.invoice.total, Money::ZERO);
        assert_eq!(
            completed.invoice.loyalty_discount,
            Money::from_paise(60_000)
        );
        let statement = database.customer_statement(&customer_id).await.unwrap();
        assert_eq!(statement.outstanding, Money::ZERO);
        assert_eq!(statement.total_entries, 0);
    }

    #[tokio::test]
    async fn loyalty_points_earn_and_redeem_on_customer_bills() {
        let (_directory, database, medicine_id) = configured_database().await;
        let customer_id = database
            .create_customer(&CustomerDraft {
                name: "Meena".to_owned(),
                phone: "9876543210".to_owned(),
                address: None,
                gstin: None,
                kind: dzybills_domain::CustomerKind::Retail,
                trade_discount_bp: 0,
                credit_limit: None,
                minimum_order: None,
                is_active: true,
            })
            .await
            .unwrap();
        let mut first = bill(&medicine_id, 3);
        first.customer_id = Some(customer_id.clone());
        first.customer_name = Some("Meena".to_owned());

        let earned = database.create_invoice(&first, None).await.unwrap();
        assert_eq!(earned.invoice.total, Money::from_paise(60_000));
        assert_eq!(earned.invoice.loyalty_points_earned, 6);
        assert_eq!(
            database
                .customer_loyalty_points(&customer_id, None)
                .await
                .unwrap(),
            6
        );

        let mut second = bill(&medicine_id, 3);
        second.customer_id = Some(customer_id.clone());
        second.customer_name = Some("Meena".to_owned());
        let redeemed = database
            .create_invoice_with_loyalty(&second, 3, None)
            .await
            .unwrap();
        assert_eq!(redeemed.invoice.total, Money::from_paise(59_700));
        assert_eq!(redeemed.invoice.loyalty_points_redeemed, 3);
        assert_eq!(redeemed.invoice.loyalty_discount, Money::from_paise(300));
        assert_eq!(redeemed.invoice.loyalty_points_earned, 5);
        assert_eq!(
            database
                .customer_loyalty_points(&customer_id, None)
                .await
                .unwrap(),
            8
        );

        let mut too_many = bill(&medicine_id, 1);
        too_many.customer_id = Some(customer_id);
        assert!(matches!(
            database
                .create_invoice_with_loyalty(&too_many, 100, None)
                .await,
            Err(StorageError::Loyalty(
                dzybills_domain::LoyaltyError::InsufficientPoints { .. }
            ))
        ));
    }
}
