//! Time-bound offer master and the active-offer query used by billing.

use dzybills_domain::{BusinessDate, OfferDraft, OfferKind, OfferRecord, Permission};
use sqlx::{Row, Sqlite};
use uuid::Uuid;

use super::{Database, StorageError, current_timestamp};

impl Database {
    /// Creates an offer in the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Administer, an offer or
    /// medicine validation error, or a database error.
    pub async fn create_offer(
        &self,
        draft: &OfferDraft,
        actor_user_id: Option<&str>,
    ) -> Result<String, StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let medicine_id = draft.medicine_id.as_deref().map(str::trim);
        if let Some(medicine_id) = medicine_id {
            assert_offer_medicine(&self.pool, &context.branch_id, medicine_id).await?;
        }
        let (kind, discount_bp, buy_units, free_units) = kind_columns(draft.kind);
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO offers
                (id, tenant_id, branch_id, name, medicine_id, kind, discount_bp,
                 buy_units, free_units, starts_on, ends_on, is_active, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.name.trim())
        .bind(medicine_id)
        .bind(kind)
        .bind(discount_bp)
        .bind(buy_units)
        .bind(free_units)
        .bind(draft.starts_on.to_iso())
        .bind(draft.ends_on.to_iso())
        .bind(i64::from(draft.is_active))
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    /// Updates an offer in the active branch.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Administer, a validation
    /// error, or a database error when the offer cannot be updated.
    pub async fn update_offer(
        &self,
        offer_id: &str,
        draft: &OfferDraft,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Administer)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let medicine_id = draft.medicine_id.as_deref().map(str::trim);
        if let Some(medicine_id) = medicine_id {
            assert_offer_medicine(&self.pool, &context.branch_id, medicine_id).await?;
        }
        let (kind, discount_bp, buy_units, free_units) = kind_columns(draft.kind);
        let updated = sqlx::query(
            "UPDATE offers
             SET name = ?, medicine_id = ?, kind = ?, discount_bp = ?, buy_units = ?,
                 free_units = ?, starts_on = ?, ends_on = ?, is_active = ?, updated_at = ?
             WHERE id = ? AND branch_id = ?",
        )
        .bind(draft.name.trim())
        .bind(medicine_id)
        .bind(kind)
        .bind(discount_bp)
        .bind(buy_units)
        .bind(free_units)
        .bind(draft.starts_on.to_iso())
        .bind(draft.ends_on.to_iso())
        .bind(i64::from(draft.is_active))
        .bind(now)
        .bind(offer_id)
        .bind(&context.branch_id)
        .execute(&self.pool)
        .await?;
        if updated.rows_affected() == 0 {
            return Err(StorageError::OfferNotFound);
        }
        Ok(())
    }

    /// Lists every offer in the active branch, enabled first.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without `ViewReports` or a database error.
    pub async fn offers(
        &self,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<OfferRecord>, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let rows = sqlx::query(
            "SELECT o.id, o.name, o.medicine_id, m.name AS medicine_name, o.kind,
                    o.discount_bp, o.buy_units, o.free_units, o.starts_on, o.ends_on,
                    o.is_active, o.created_at
             FROM offers o
             LEFT JOIN medicines m ON m.id = o.medicine_id
             WHERE o.branch_id = ?
             ORDER BY o.is_active DESC, o.ends_on DESC, o.created_at DESC",
        )
        .bind(&context.branch_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(map_offer).collect()
    }
}

pub(crate) async fn active_offers_for(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    medicine_id: &str,
    today: BusinessDate,
) -> Result<Vec<OfferRecord>, StorageError> {
    let today = today.to_iso();
    let rows = sqlx::query(
        "SELECT o.id, o.name, o.medicine_id, m.name AS medicine_name, o.kind,
                o.discount_bp, o.buy_units, o.free_units, o.starts_on, o.ends_on,
                o.is_active, o.created_at
         FROM offers o
         LEFT JOIN medicines m ON m.id = o.medicine_id
         WHERE o.branch_id = ? AND o.is_active = 1
           AND o.starts_on <= ? AND o.ends_on >= ?
           AND (o.medicine_id IS NULL OR o.medicine_id = ?)
         ORDER BY o.created_at DESC, o.id DESC",
    )
    .bind(branch_id)
    .bind(&today)
    .bind(&today)
    .bind(medicine_id)
    .fetch_all(&mut **transaction)
    .await?;
    rows.iter().map(map_offer).collect()
}

fn map_offer(row: &sqlx::sqlite::SqliteRow) -> Result<OfferRecord, StorageError> {
    let discount_bp = u16::try_from(row.try_get::<i64, _>("discount_bp")?)
        .map_err(|_| StorageError::InventoryInconsistent)?;
    let kind = OfferKind::from_columns(
        &row.try_get::<String, _>("kind")?,
        discount_bp,
        row.try_get("buy_units")?,
        row.try_get("free_units")?,
    )?;
    Ok(OfferRecord {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        medicine_id: row.try_get("medicine_id")?,
        medicine_name: row.try_get("medicine_name")?,
        kind,
        starts_on: BusinessDate::parse(&row.try_get::<String, _>("starts_on")?)?,
        ends_on: BusinessDate::parse(&row.try_get::<String, _>("ends_on")?)?,
        is_active: row.try_get::<i64, _>("is_active")? == 1,
        created_at: row.try_get("created_at")?,
    })
}

async fn assert_offer_medicine(
    pool: &sqlx::SqlitePool,
    branch_id: &str,
    medicine_id: &str,
) -> Result<(), StorageError> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM medicines WHERE id = ? AND branch_id = ?")
            .bind(medicine_id)
            .bind(branch_id)
            .fetch_optional(pool)
            .await?;
    if found.is_none() {
        return Err(StorageError::MedicineNotFound);
    }
    Ok(())
}

fn kind_columns(kind: OfferKind) -> (&'static str, i64, i64, i64) {
    match kind {
        OfferKind::Percent { discount_bp } => ("percent", i64::from(discount_bp), 0, 0),
        OfferKind::BuyGet {
            buy_units,
            free_units,
        } => ("buy_get", 0, buy_units, free_units),
    }
}
