PRAGMA foreign_keys = ON;

-- Freeze the components a saved drawer count was compared against. Before this
-- migration the expected figure was re-derived from live events, so later sales
-- silently changed the saved variance. Nullable keeps older saved rows readable;
-- they fall back to live derivation until the count is saved again.
ALTER TABLE daily_cash_reconciliations ADD COLUMN cash_sales_paise INTEGER;
ALTER TABLE daily_cash_reconciliations ADD COLUMN cash_refunds_paise INTEGER;
ALTER TABLE daily_cash_reconciliations ADD COLUMN cash_expenses_paise INTEGER;
ALTER TABLE daily_cash_reconciliations ADD COLUMN cash_supplier_payments_paise INTEGER;
ALTER TABLE daily_cash_reconciliations ADD COLUMN expected_cash_paise INTEGER;
ALTER TABLE daily_cash_reconciliations ADD COLUMN variance_paise INTEGER;
