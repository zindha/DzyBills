//! Customer loyalty points: derived balance and signed invoice movements.

use dzybills_domain::Permission;
use sqlx::Sqlite;

use super::{BranchContext, Database, StorageError};

impl Database {
    /// Returns the customer's current loyalty point balance.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Bill permission,
    /// [`StorageError::CustomerNotFound`] for an unknown branch customer, or a
    /// database error.
    pub async fn customer_loyalty_points(
        &self,
        customer_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<i64, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM customers WHERE id = ? AND branch_id = ?")
                .bind(customer_id)
                .bind(&context.branch_id)
                .fetch_optional(&self.pool)
                .await?;
        if exists.is_none() {
            return Err(StorageError::CustomerNotFound);
        }
        let points: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(points_delta), 0) FROM loyalty_entries
             WHERE customer_id = ? AND branch_id = ?",
        )
        .bind(customer_id)
        .bind(&context.branch_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(points)
    }
}

pub(crate) async fn write_loyalty_entry(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    context: &BranchContext,
    customer_id: &str,
    invoice_id: &str,
    points_delta: i64,
    note: &str,
    now: i64,
) -> Result<(), StorageError> {
    if points_delta == 0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO loyalty_entries
            (id, tenant_id, branch_id, customer_id, invoice_id, points_delta, note, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(customer_id)
    .bind(invoice_id)
    .bind(points_delta)
    .bind(note)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(crate) async fn loyalty_balance_in_transaction(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    customer_id: &str,
) -> Result<i64, StorageError> {
    let points: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(points_delta), 0) FROM loyalty_entries
         WHERE customer_id = ? AND branch_id = ?",
    )
    .bind(customer_id)
    .bind(branch_id)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(points)
}

pub(crate) async fn assert_customer_in_transaction(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    branch_id: &str,
    customer_id: &str,
) -> Result<(), StorageError> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM customers WHERE id = ? AND branch_id = ?")
            .bind(customer_id)
            .bind(branch_id)
            .fetch_optional(&mut **transaction)
            .await?;
    if found.is_none() {
        return Err(StorageError::CustomerNotFound);
    }
    Ok(())
}
