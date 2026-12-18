//! Day-book union, expenses, and cash reconciliation.

use dzybills_domain::{
    BusinessDate, CashReconciliation, DayBookEntry, DayBookKind, ExpenseCategory, ExpenseDraft,
    ExpenseMode, ExpenseRecord, Money, PaymentMode, Permission,
};
use sqlx::{Row, Sqlite, SqliteConnection, Transaction};
use uuid::Uuid;

use super::{BranchContext, Database, StorageError, current_timestamp};

impl Database {
    /// Records a business expense on an open day.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Bill, a day-book validation
    /// error, [`StorageError::DaySignedOff`] after sign-off, or a database error.
    pub async fn create_expense(
        &self,
        draft: &ExpenseDraft,
        actor_user_id: Option<&str>,
    ) -> Result<ExpenseRecord, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        draft.validate()?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        ensure_day_open(&mut transaction, &context.branch_id, draft.date).await?;
        let id = Uuid::new_v4().to_string();
        let note = draft
            .note
            .as_deref()
            .map(str::trim)
            .filter(|note| !note.is_empty());
        sqlx::query(
            "INSERT INTO expenses
                (id, tenant_id, branch_id, business_date, category, amount_paise,
                 mode, note, created_by_user_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(draft.date.to_iso())
        .bind(draft.category.code())
        .bind(draft.amount.paise())
        .bind(draft.mode.code())
        .bind(note)
        .bind(actor_user_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, 'EXPENSE_RECORDED', 'expense', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(actor_user_id)
        .bind(&id)
        .bind(now)
        .bind(format!(
            r#"{{"date":"{}","category":"{}","amount_paise":{},"mode":"{}"}}"#,
            draft.date.to_iso(),
            draft.category.code(),
            draft.amount.paise(),
            draft.mode.code()
        ))
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({
            "business_date": draft.date.to_iso(),
            "category": draft.category.code(),
            "amount_paise": draft.amount.paise(),
            "mode": draft.mode.code(),
            "note": note,
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "expense",
            &id,
            "create",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(ExpenseRecord {
            id,
            date: draft.date,
            category: draft.category,
            amount: draft.amount,
            mode: draft.mode,
            note: draft
                .note
                .as_deref()
                .map(str::trim)
                .filter(|note| !note.is_empty())
                .map(str::to_owned),
            created_at: now,
        })
    }

    /// Deletes an expense on an open day.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Bill,
    /// [`StorageError::ExpenseNotFound`] for an unknown expense,
    /// [`StorageError::DaySignedOff`] after sign-off, or a database error.
    pub async fn delete_expense(
        &self,
        expense_id: &str,
        actor_user_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        let row = sqlx::query("SELECT business_date FROM expenses WHERE id = ? AND branch_id = ?")
            .bind(expense_id)
            .bind(&context.branch_id)
            .fetch_optional(&mut *transaction)
            .await?;
        let Some(row) = row else {
            return Err(StorageError::ExpenseNotFound);
        };
        let date = BusinessDate::parse(&row.try_get::<String, _>("business_date")?)?;
        ensure_day_open(&mut transaction, &context.branch_id, date).await?;
        sqlx::query("DELETE FROM expenses WHERE id = ? AND branch_id = ?")
            .bind(expense_id)
            .bind(&context.branch_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, 'EXPENSE_DELETED', 'expense', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(actor_user_id)
        .bind(expense_id)
        .bind(now)
        .bind(format!(r#"{{"date":"{}"}}"#, date.to_iso()))
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({
            "business_date": date.to_iso(),
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "expense",
            expense_id,
            "delete",
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Returns every financial event on one branch business day.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without `ViewReports` or a database error.
    #[expect(
        clippy::too_many_lines,
        reason = "the day book merges six scoped financial sources in one pass"
    )]
    pub async fn day_book(
        &self,
        date: BusinessDate,
        actor_user_id: Option<&str>,
    ) -> Result<Vec<DayBookEntry>, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let date_iso = date.to_iso();
        let mut entries = Vec::new();

        let sale_rows = sqlx::query(
            "SELECT id, invoice_number, customer_name, payment_mode, total_paise, created_at
             FROM invoices
             WHERE branch_id = ? AND status = 'completed'
               AND date(created_at, 'unixepoch', 'localtime') = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_all(&self.pool)
        .await?;
        for row in sale_rows {
            let mode_code: String = row.try_get("payment_mode")?;
            entries.push(DayBookEntry {
                id: row.try_get("id")?,
                occurred_at: row.try_get("created_at")?,
                kind: DayBookKind::Sale,
                reference: row.try_get("invoice_number")?,
                party: row.try_get("customer_name")?,
                mode: PaymentMode::from_code(&mode_code).map(|mode| mode.label().to_owned()),
                amount: Money::from_paise(row.try_get("total_paise")?),
                note: None,
            });
        }

        let return_rows = sqlx::query(
            "SELECT sr.id, sr.credit_note_number, i.invoice_number, i.customer_name,
                    i.payment_mode, sr.total_paise, sr.reason, sr.created_at
             FROM sales_returns sr
             JOIN invoices i ON i.id = sr.invoice_id
             WHERE sr.branch_id = ?
               AND date(sr.created_at, 'unixepoch', 'localtime') = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_all(&self.pool)
        .await?;
        for row in return_rows {
            let mode_code: String = row.try_get("payment_mode")?;
            entries.push(DayBookEntry {
                id: row.try_get("id")?,
                occurred_at: row.try_get("created_at")?,
                kind: DayBookKind::CustomerReturn,
                reference: row.try_get("credit_note_number")?,
                party: row.try_get("customer_name")?,
                mode: PaymentMode::from_code(&mode_code).map(|mode| mode.label().to_owned()),
                amount: Money::from_paise(-row.try_get::<i64, _>("total_paise")?),
                note: row.try_get("reason")?,
            });
        }

        let expense_rows = sqlx::query(
            "SELECT id, category, mode, amount_paise, note, created_at
             FROM expenses WHERE branch_id = ? AND business_date = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_all(&self.pool)
        .await?;
        for row in expense_rows {
            let category = ExpenseCategory::from_code(&row.try_get::<String, _>("category")?)
                .ok_or(StorageError::InventoryInconsistent)?;
            let mode = ExpenseMode::from_code(&row.try_get::<String, _>("mode")?)
                .ok_or(StorageError::InventoryInconsistent)?;
            entries.push(DayBookEntry {
                id: row.try_get("id")?,
                occurred_at: row.try_get("created_at")?,
                kind: DayBookKind::Expense,
                reference: category.label().to_owned(),
                party: Some("Expense".to_owned()),
                mode: Some(mode.label().to_owned()),
                amount: Money::from_paise(-row.try_get::<i64, _>("amount_paise")?),
                note: row.try_get("note")?,
            });
        }

        let supplier_rows = sqlx::query(
            "SELECT sp.id, sp.amount_paise, sp.mode, sp.reference, sp.notes, sp.created_at,
                    s.name AS supplier_name
             FROM supplier_payments sp
             JOIN suppliers s ON s.id = sp.supplier_id
             WHERE sp.branch_id = ?
               AND date(sp.created_at, 'unixepoch', 'localtime') = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_all(&self.pool)
        .await?;
        for row in supplier_rows {
            let mode: String = row.try_get("mode")?;
            entries.push(DayBookEntry {
                id: row.try_get("id")?,
                occurred_at: row.try_get("created_at")?,
                kind: DayBookKind::SupplierPayment,
                reference: row
                    .try_get::<Option<String>, _>("reference")?
                    .filter(|reference| !reference.trim().is_empty())
                    .unwrap_or_else(|| "Supplier payment".to_owned()),
                party: row.try_get("supplier_name")?,
                mode: Some(mode),
                amount: Money::from_paise(-row.try_get::<i64, _>("amount_paise")?),
                note: row.try_get("notes")?,
            });
        }

        let purchase_rows = sqlx::query(
            "SELECT pb.id, pb.invoice_number, pb.grand_total_paise, pb.notes, pb.created_at,
                    s.name AS supplier_name
             FROM purchase_bills pb
             JOIN suppliers s ON s.id = pb.supplier_id
             WHERE pb.branch_id = ?
               AND date(pb.created_at, 'unixepoch', 'localtime') = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_all(&self.pool)
        .await?;
        for row in purchase_rows {
            entries.push(DayBookEntry {
                id: row.try_get("id")?,
                occurred_at: row.try_get("created_at")?,
                kind: DayBookKind::PurchaseBill,
                reference: row.try_get("invoice_number")?,
                party: row.try_get("supplier_name")?,
                mode: Some("Credit".to_owned()),
                amount: Money::from_paise(-row.try_get::<i64, _>("grand_total_paise")?),
                note: row.try_get("notes")?,
            });
        }

        let customer_rows = sqlx::query(
            "SELECT e.id, e.amount_paise, e.note, e.created_at, c.name AS customer_name
             FROM customer_ledger_entries e
             JOIN customers c ON c.id = e.customer_id
             WHERE e.branch_id = ? AND e.kind = 'payment'
               AND date(e.created_at, 'unixepoch', 'localtime') = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_all(&self.pool)
        .await?;
        for row in customer_rows {
            entries.push(DayBookEntry {
                id: row.try_get("id")?,
                occurred_at: row.try_get("created_at")?,
                kind: DayBookKind::CustomerPayment,
                reference: "Account payment".to_owned(),
                party: row.try_get("customer_name")?,
                mode: Some("Account".to_owned()),
                amount: Money::from_paise(row.try_get("amount_paise")?),
                note: row.try_get("note")?,
            });
        }

        entries.sort_by(|left, right| {
            (right.occurred_at, &right.reference).cmp(&(left.occurred_at, &left.reference))
        });
        Ok(entries)
    }

    /// Computes the cash position for one day.
    ///
    /// A saved before sign-off row returns the frozen components captured when
    /// the drawer count was stored. Later sales or expenses therefore do not
    /// rewrite the saved variance. Unsaved or legacy rows derive live values.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without `ViewReports` or a database error.
    pub async fn cash_reconciliation(
        &self,
        date: BusinessDate,
        actor_user_id: Option<&str>,
    ) -> Result<CashReconciliation, StorageError> {
        self.require_permission(actor_user_id, Permission::ViewReports)
            .await?;
        let context = self.branch_context().await?;
        let date_iso = date.to_iso();
        let saved = sqlx::query(
            "SELECT opening_cash_paise, counted_cash_paise, note, reconciled_at,
                    cash_sales_paise, cash_refunds_paise, cash_expenses_paise,
                    cash_supplier_payments_paise, expected_cash_paise, variance_paise
             FROM daily_cash_reconciliations
             WHERE branch_id = ? AND ledger_date = ?",
        )
        .bind(&context.branch_id)
        .bind(&date_iso)
        .fetch_optional(&self.pool)
        .await?;

        let (opening, counted, note, reconciled_at) = match &saved {
            Some(row) => (
                row.try_get::<i64, _>("opening_cash_paise")?,
                Some(row.try_get::<i64, _>("counted_cash_paise")?),
                row.try_get("note")?,
                Some(row.try_get::<i64, _>("reconciled_at")?),
            ),
            None => (0, None, None, None),
        };

        let snapshot = saved.as_ref().and_then(|row| {
            Some((
                row.try_get::<Option<i64>, _>("cash_sales_paise").ok()??,
                row.try_get::<Option<i64>, _>("cash_refunds_paise").ok()??,
                row.try_get::<Option<i64>, _>("cash_expenses_paise")
                    .ok()??,
                row.try_get::<Option<i64>, _>("cash_supplier_payments_paise")
                    .ok()??,
                row.try_get::<Option<i64>, _>("expected_cash_paise")
                    .ok()??,
                row.try_get::<Option<i64>, _>("variance_paise").ok()??,
            ))
        });
        let (cash_sales, cash_refunds, cash_expenses, cash_supplier, expected, variance) =
            if let Some(values) = snapshot {
                let (sales, refunds, expenses, supplier, expected, variance) = values;
                (sales, refunds, expenses, supplier, expected, Some(variance))
            } else {
                let mut connection = self.pool.acquire().await?;
                let components =
                    cash_components(&mut connection, &context.branch_id, &date_iso).await?;
                let expected = components.expected(opening)?;
                (
                    components.sales,
                    components.refunds,
                    components.expenses,
                    components.supplier,
                    expected,
                    counted.map(|counted| counted - expected),
                )
            };

        Ok(CashReconciliation {
            date,
            opening_cash: Money::from_paise(opening),
            cash_sales: Money::from_paise(cash_sales),
            cash_refunds: Money::from_paise(cash_refunds),
            cash_expenses: Money::from_paise(cash_expenses),
            cash_supplier_payments: Money::from_paise(cash_supplier),
            expected_cash: Money::from_paise(expected),
            counted_cash: counted.map(Money::from_paise),
            variance: variance.map(Money::from_paise),
            note,
            reconciled_at,
        })
    }

    /// Saves the drawer count for an open day.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Forbidden`] without Bill, a negative cash amount,
    /// [`StorageError::DaySignedOff`] after sign-off, or a database error.
    pub async fn save_cash_reconciliation(
        &self,
        date: BusinessDate,
        opening_cash: Money,
        counted_cash: Money,
        note: Option<&str>,
        actor_user_id: Option<&str>,
    ) -> Result<CashReconciliation, StorageError> {
        self.require_permission(actor_user_id, Permission::Bill)
            .await?;
        if opening_cash.is_negative() || counted_cash.is_negative() {
            return Err(dzybills_domain::DayBookError::InvalidCashAmount.into());
        }
        if note.is_some_and(|note| note.trim().chars().count() > 200) {
            return Err(dzybills_domain::DayBookError::NoteTooLong { max: 200 }.into());
        }
        let context = self.branch_context().await?;
        let now = current_timestamp()?;
        let mut transaction = self.pool.begin().await?;
        ensure_day_open(&mut transaction, &context.branch_id, date).await?;
        let components =
            cash_components(&mut transaction, &context.branch_id, &date.to_iso()).await?;
        let expected = components.expected(opening_cash.paise())?;
        let variance = counted_cash.paise() - expected;
        let note = note.map(str::trim).filter(|value| !value.is_empty());
        let (row_id, existed) = upsert_cash_reconciliation(
            &mut transaction,
            &context,
            &CashReconciliationWrite {
                date,
                opening_cash_paise: opening_cash.paise(),
                counted_cash_paise: counted_cash.paise(),
                note,
                expected,
                variance,
            },
            actor_user_id,
            &components,
            now,
        )
        .await?;
        sqlx::query(
            "INSERT INTO audit_logs
                (id, tenant_id, branch_id, terminal_id, actor_user_id, event_type,
                 entity_type, entity_id, occurred_at, payload_json)
             VALUES (?, ?, ?, ?, ?, 'CASH_RECONCILED', 'ledger', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&context.tenant_id)
        .bind(&context.branch_id)
        .bind(&context.terminal_id)
        .bind(actor_user_id)
        .bind(date.to_iso())
        .bind(now)
        .bind(format!(
            r#"{{"date":"{}","opening_paise":{},"counted_paise":{}}}"#,
            date.to_iso(),
            opening_cash.paise(),
            counted_cash.paise()
        ))
        .execute(&mut *transaction)
        .await?;
        let payload = serde_json::json!({
            "ledger_date": date.to_iso(),
            "opening_cash_paise": opening_cash.paise(),
            "counted_cash_paise": counted_cash.paise(),
            "note": note,
            "cash_sales_paise": components.sales,
            "cash_refunds_paise": components.refunds,
            "cash_expenses_paise": components.expenses,
            "cash_supplier_payments_paise": components.supplier,
            "expected_cash_paise": expected,
            "variance_paise": variance,
            "reconciled_at": now,
            "created_at": now,
        })
        .to_string();
        super::sync::enqueue_sync_event(
            &mut transaction,
            &context,
            "cash_reconciliation",
            &row_id,
            if existed { "update" } else { "create" },
            &payload,
            now,
        )
        .await?;
        transaction.commit().await?;
        self.cash_reconciliation(date, None).await
    }
}

struct CashReconciliationWrite<'a> {
    date: BusinessDate,
    opening_cash_paise: i64,
    counted_cash_paise: i64,
    note: Option<&'a str>,
    expected: i64,
    variance: i64,
}

async fn upsert_cash_reconciliation(
    transaction: &mut Transaction<'_, Sqlite>,
    context: &BranchContext,
    write: &CashReconciliationWrite<'_>,
    actor_user_id: Option<&str>,
    components: &CashComponents,
    now: i64,
) -> Result<(String, bool), StorageError> {
    let existed: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM daily_cash_reconciliations WHERE branch_id = ? AND ledger_date = ?",
    )
    .bind(&context.branch_id)
    .bind(write.date.to_iso())
    .fetch_optional(&mut **transaction)
    .await?;
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO daily_cash_reconciliations
            (id, tenant_id, branch_id, ledger_date, opening_cash_paise,
             counted_cash_paise, note, reconciled_by_user_id, reconciled_at,
             created_at, updated_at, cash_sales_paise, cash_refunds_paise,
             cash_expenses_paise, cash_supplier_payments_paise,
             expected_cash_paise, variance_paise)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(branch_id, ledger_date) DO UPDATE SET
            opening_cash_paise = excluded.opening_cash_paise,
            counted_cash_paise = excluded.counted_cash_paise,
            note = excluded.note,
            reconciled_by_user_id = excluded.reconciled_by_user_id,
            reconciled_at = excluded.reconciled_at,
            updated_at = excluded.updated_at,
            cash_sales_paise = excluded.cash_sales_paise,
            cash_refunds_paise = excluded.cash_refunds_paise,
            cash_expenses_paise = excluded.cash_expenses_paise,
            cash_supplier_payments_paise = excluded.cash_supplier_payments_paise,
            expected_cash_paise = excluded.expected_cash_paise,
            variance_paise = excluded.variance_paise",
    )
    .bind(&id)
    .bind(&context.tenant_id)
    .bind(&context.branch_id)
    .bind(write.date.to_iso())
    .bind(write.opening_cash_paise)
    .bind(write.counted_cash_paise)
    .bind(write.note)
    .bind(actor_user_id)
    .bind(now)
    .bind(now)
    .bind(now)
    .bind(components.sales)
    .bind(components.refunds)
    .bind(components.expenses)
    .bind(components.supplier)
    .bind(write.expected)
    .bind(write.variance)
    .execute(&mut **transaction)
    .await?;
    let row_id: String = sqlx::query_scalar(
        "SELECT id FROM daily_cash_reconciliations WHERE branch_id = ? AND ledger_date = ?",
    )
    .bind(&context.branch_id)
    .bind(write.date.to_iso())
    .fetch_one(&mut **transaction)
    .await?;
    Ok((row_id, existed.is_some()))
}

struct CashComponents {
    sales: i64,
    refunds: i64,
    expenses: i64,
    supplier: i64,
}

impl CashComponents {
    fn expected(&self, opening: i64) -> Result<i64, StorageError> {
        opening
            .checked_add(self.sales)
            .and_then(|value| value.checked_sub(self.refunds))
            .and_then(|value| value.checked_sub(self.expenses))
            .and_then(|value| value.checked_sub(self.supplier))
            .ok_or(StorageError::InventoryInconsistent)
    }
}

async fn cash_components(
    connection: &mut SqliteConnection,
    branch_id: &str,
    date: &str,
) -> Result<CashComponents, StorageError> {
    let cash_sales: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(t.amount_paise), 0) FROM invoice_tenders t
         JOIN invoices i ON i.id = t.invoice_id
         WHERE t.branch_id = ? AND t.mode = 'cash' AND i.status = 'completed'
           AND date(i.created_at, 'unixepoch', 'localtime') = ?",
    )
    .bind(branch_id)
    .bind(date)
    .fetch_one(&mut *connection)
    .await?;
    // Refunds return across the original tenders proportionally, rounded on
    // the cumulative refund so successive partial returns stay exact.
    let refund_rows = sqlx::query(
        "SELECT sr.total_paise, i.total_paise AS invoice_total,
                COALESCE((SELECT SUM(t.amount_paise) FROM invoice_tenders t
                          WHERE t.invoice_id = i.id AND t.mode = 'cash'), 0) AS cash_tender,
                COALESCE((SELECT SUM(sr2.total_paise) FROM sales_returns sr2
                          WHERE sr2.invoice_id = i.id
                            AND (sr2.created_at < sr.created_at
                                 OR (sr2.created_at = sr.created_at AND sr2.id < sr.id))), 0) AS prior_refunded
         FROM sales_returns sr
         JOIN invoices i ON i.id = sr.invoice_id
         WHERE sr.branch_id = ? AND date(sr.created_at, 'unixepoch', 'localtime') = ?
         ORDER BY sr.created_at, sr.id",
    )
    .bind(branch_id)
    .bind(date)
    .fetch_all(&mut *connection)
    .await?;
    let mut cash_refunds: i64 = 0;
    for row in &refund_rows {
        let this_refund: i64 = row.try_get("total_paise")?;
        let prior: i64 = row.try_get("prior_refunded")?;
        let invoice_total: i64 = row.try_get("invoice_total")?;
        let cash_tender: i64 = row.try_get("cash_tender")?;
        let share = super::billing::tender_share_cumulative(
            prior.saturating_add(this_refund),
            invoice_total,
            cash_tender,
        )
        .saturating_sub(super::billing::tender_share_cumulative(
            prior,
            invoice_total,
            cash_tender,
        ));
        cash_refunds = cash_refunds
            .checked_add(share)
            .ok_or(StorageError::InventoryInconsistent)?;
    }
    let cash_expenses: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_paise), 0) FROM expenses
         WHERE branch_id = ? AND mode = 'cash' AND business_date = ?",
    )
    .bind(branch_id)
    .bind(date)
    .fetch_one(&mut *connection)
    .await?;
    let cash_supplier: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_paise), 0) FROM supplier_payments
         WHERE branch_id = ? AND mode = 'cash'
           AND date(created_at, 'unixepoch', 'localtime') = ?",
    )
    .bind(branch_id)
    .bind(date)
    .fetch_one(&mut *connection)
    .await?;
    Ok(CashComponents {
        sales: cash_sales,
        refunds: cash_refunds,
        expenses: cash_expenses,
        supplier: cash_supplier,
    })
}

async fn ensure_day_open(
    connection: &mut SqliteConnection,
    branch_id: &str,
    date: BusinessDate,
) -> Result<(), StorageError> {
    let signed: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM daily_ledger_signoffs WHERE branch_id = ? AND ledger_date = ?",
    )
    .bind(branch_id)
    .bind(date.to_iso())
    .fetch_optional(&mut *connection)
    .await?;
    if signed.is_some() {
        return Err(StorageError::AlreadySignedOff);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use dzybills_domain::{
        BusinessDate, DayBookKind, DrugSchedule, ExpenseCategory, ExpenseDraft, ExpenseMode,
        InvoiceDraft, MedicineDraft, Money, OnboardingDraft, PackConfiguration, PaymentMode,
        PurchaseBillDraft, PurchaseBillLineDraft, SaleLineDraft, SignatureMethod, StockReceipt,
        SupplierDraft,
    };

    use super::Database;
    use crate::StorageError;

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Day Book Pharmacy".to_owned(),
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
            strength: None,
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

    async fn configured() -> (tempfile::TempDir, Database, String, BusinessDate) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding()).await.unwrap();
        let medicine_id = database.create_medicine(&medicine()).await.unwrap();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "B1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 20,
                    cost_per_unit: Money::from_paise(100),
                    mrp_per_unit: Money::from_paise(200),
                },
                None,
            )
            .await
            .unwrap();
        let date = database.business_date().await.unwrap();
        (directory, database, medicine_id, date)
    }

    fn cash_bill(medicine_id: &str) -> InvoiceDraft {
        InvoiceDraft {
            tenders: Vec::new(),
            customer_id: None,
            customer_name: None,
            customer_phone: None,
            patient_address: None,
            doctor_name: None,
            prescriber_registration_number: None,
            prescription_number: None,
            payment_mode: PaymentMode::Cash,
            lines: vec![SaleLineDraft::new(medicine_id, 2)],
        }
    }

    #[tokio::test]
    async fn purchase_bill_day_book_uses_grand_total() {
        let (_directory, database, medicine_id, date) = configured().await;
        let supplier = database
            .create_supplier(&SupplierDraft {
                name: "Day Book Supplier".to_owned(),
                phone: None,
                gstin: None,
            })
            .await
            .unwrap();
        database
            .post_purchase_bill(
                &PurchaseBillDraft {
                    supplier_id: supplier,
                    invoice_number: "PUR-DAY-1".to_owned(),
                    invoice_date: date,
                    notes: None,
                    lines: vec![PurchaseBillLineDraft {
                        medicine_id,
                        units: 1,
                        free_units: 0,
                        unit_cost: Money::from_paise(100),
                        mrp: Money::from_paise(200),
                        batch_number: "PUR-DAY-BATCH".to_owned(),
                        expiry: BusinessDate::parse("2999-12-31").unwrap(),
                        gst_rate_percent: 12,
                        inter_state: false,
                    }],
                },
                None,
            )
            .await
            .unwrap();
        let entries = database.day_book(date, None).await.unwrap();
        let purchase = entries
            .iter()
            .find(|entry| entry.kind == DayBookKind::PurchaseBill)
            .unwrap();
        assert_eq!(purchase.amount, Money::from_paise(-112));
    }

    #[tokio::test]
    async fn day_book_reconciles_cash_sales_expenses_and_variance() {
        let (_directory, database, medicine_id, date) = configured().await;
        database
            .create_invoice(&cash_bill(&medicine_id), None)
            .await
            .unwrap();
        database
            .create_expense(
                &ExpenseDraft {
                    date,
                    category: ExpenseCategory::Supplies,
                    amount: Money::from_paise(50),
                    mode: ExpenseMode::Cash,
                    note: Some("Packing tape".to_owned()),
                },
                None,
            )
            .await
            .unwrap();

        let entries = database.day_book(date, None).await.unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|entry| entry.kind.label() == "Sale"
            && entry.amount == Money::from_paise(400)));
        assert!(
            entries
                .iter()
                .any(|entry| entry.kind.label() == "Expense"
                    && entry.amount == Money::from_paise(-50))
        );

        let reconciliation = database.cash_reconciliation(date, None).await.unwrap();
        assert_eq!(reconciliation.cash_sales, Money::from_paise(400));
        assert_eq!(reconciliation.cash_expenses, Money::from_paise(50));
        assert_eq!(reconciliation.opening_cash, Money::ZERO);
        assert_eq!(reconciliation.expected_cash, Money::from_paise(350));

        let saved = database
            .save_cash_reconciliation(
                date,
                Money::from_paise(1_000),
                Money::from_paise(990),
                Some("Short by ten".to_owned()).as_deref(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(saved.expected_cash, Money::from_paise(1_350));
        assert_eq!(saved.counted_cash, Some(Money::from_paise(990)));
        assert_eq!(saved.variance, Some(Money::from_paise(-360)));

        // A later sale changes the day book but must not rewrite the saved
        // variance that the cashier compared against the counted drawer.
        database
            .create_invoice(&cash_bill(&medicine_id), None)
            .await
            .unwrap();
        let frozen = database.cash_reconciliation(date, None).await.unwrap();
        assert_eq!(frozen.expected_cash, Money::from_paise(1_350));
        assert_eq!(frozen.variance, Some(Money::from_paise(-360)));
        assert_eq!(frozen.cash_sales, Money::from_paise(400));
    }

    #[tokio::test]
    async fn signed_days_reject_new_expenses() {
        let (_directory, database, _medicine_id, date) = configured().await;
        let pharmacist = database.pharmacists().await.unwrap().remove(0);
        let actor_id: String = sqlx::query_scalar("SELECT id FROM users LIMIT 1")
            .fetch_one(database.pool())
            .await
            .unwrap();
        let signed = database
            .sign_daily_ledger(date, &pharmacist.id, SignatureMethod::Electronic, &actor_id)
            .await;
        assert!(signed.is_ok());
        assert!(matches!(
            database
                .create_expense(
                    &ExpenseDraft {
                        date,
                        category: ExpenseCategory::Other,
                        amount: Money::from_paise(1),
                        mode: ExpenseMode::Cash,
                        note: None,
                    },
                    None,
                )
                .await,
            Err(StorageError::AlreadySignedOff)
        ));
    }
}

#[cfg(test)]
mod cash_assumption_tests {
    use dzybills_domain::{
        BusinessDate, CustomerDraft, DrugSchedule, InvoiceDraft, MedicineDraft, Money,
        OnboardingDraft, PackConfiguration, PaymentMode, SaleLineDraft, StockReceipt, TenderDraft,
    };

    use super::Database;

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Cash Test".to_owned(),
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

    #[expect(
        clippy::too_many_lines,
        reason = "one fixture builds a customer, credit sale, return and account receipt"
    )]
    #[tokio::test]
    async fn credit_returns_and_account_receipts_do_not_change_drawer_cash() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding()).await.unwrap();
        let medicine_id = database
            .create_medicine(&MedicineDraft {
                name: "Paracetamol 500".to_owned(),
                generic_name: None,
                manufacturer: None,
                strength: None,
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
            })
            .await
            .unwrap();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "B1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 20,
                    cost_per_unit: Money::from_paise(100),
                    mrp_per_unit: Money::from_paise(200),
                },
                None,
            )
            .await
            .unwrap();
        let date = database.business_date().await.unwrap();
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

        let credit = database
            .create_invoice(
                &InvoiceDraft {
                    tenders: Vec::new(),
                    customer_id: Some(customer_id.clone()),
                    customer_name: Some("Meena".to_owned()),
                    customer_phone: Some("9876543210".to_owned()),
                    patient_address: None,
                    doctor_name: None,
                    prescriber_registration_number: None,
                    prescription_number: None,
                    payment_mode: PaymentMode::Credit,
                    lines: vec![SaleLineDraft::new(&medicine_id, 2)],
                },
                None,
            )
            .await
            .unwrap();
        let detail = database
            .invoice_by_number(&credit.invoice.invoice_number)
            .await
            .unwrap()
            .unwrap();
        database
            .create_sales_return(
                &credit.invoice.invoice_number,
                &detail.lines[0].id,
                2,
                Some("Unused"),
                None,
            )
            .await
            .unwrap();
        database
            .record_customer_payment(
                &customer_id,
                Money::from_paise(1_000),
                Some("UPI ref"),
                None,
            )
            .await
            .unwrap();

        let reconciliation = database.cash_reconciliation(date, None).await.unwrap();
        assert_eq!(reconciliation.cash_sales, Money::ZERO);
        assert_eq!(reconciliation.cash_refunds, Money::ZERO);
        assert_eq!(reconciliation.expected_cash, Money::ZERO);
        let book = database.day_book(date, None).await.unwrap();
        assert!(
            book.iter()
                .any(|entry| entry.kind.label() == "Customer return"
                    && entry.mode.as_deref() == Some("Credit"))
        );
        assert!(
            book.iter()
                .any(|entry| entry.kind.label() == "Customer payment"
                    && entry.mode.as_deref() == Some("Account"))
        );
    }

    #[tokio::test]
    async fn split_tender_cash_sales_and_refunds_follow_the_cash_share() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding()).await.unwrap();
        let medicine_id = database
            .create_medicine(&MedicineDraft {
                name: "Paracetamol 500".to_owned(),
                generic_name: None,
                manufacturer: None,
                strength: None,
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
            })
            .await
            .unwrap();
        database
            .receive_stock(
                &medicine_id,
                &StockReceipt {
                    batch_number: "B1".to_owned(),
                    expiry: BusinessDate::parse("2999-12-31").unwrap(),
                    units: 20,
                    cost_per_unit: Money::from_paise(100),
                    mrp_per_unit: Money::from_paise(200),
                },
                None,
            )
            .await
            .unwrap();
        let date = database.business_date().await.unwrap();
        let invoice = database
            .create_invoice(
                &InvoiceDraft {
                    tenders: vec![
                        TenderDraft {
                            mode: PaymentMode::Cash,
                            amount: Money::from_paise(1_000),
                        },
                        TenderDraft {
                            mode: PaymentMode::Upi,
                            amount: Money::from_paise(1_000),
                        },
                    ],
                    customer_id: None,
                    customer_name: None,
                    customer_phone: None,
                    patient_address: None,
                    doctor_name: None,
                    prescriber_registration_number: None,
                    prescription_number: None,
                    payment_mode: PaymentMode::Cash,
                    lines: vec![SaleLineDraft::new(&medicine_id, 10)],
                },
                None,
            )
            .await
            .unwrap();
        let before = database.cash_reconciliation(date, None).await.unwrap();
        assert_eq!(before.cash_sales, Money::from_paise(1_000));
        assert_eq!(before.cash_refunds, Money::ZERO);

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
                5,
                Some("Half returned"),
                None,
            )
            .await
            .unwrap();
        let after = database.cash_reconciliation(date, None).await.unwrap();
        // ₹10.00 refunded in total; half was cash.
        assert_eq!(after.cash_refunds, Money::from_paise(500));
        assert_eq!(after.expected_cash, Money::from_paise(500));
    }
}
