PRAGMA foreign_keys = ON;

CREATE TABLE expenses (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    business_date TEXT NOT NULL,
    category TEXT NOT NULL CHECK (
        category IN ('rent', 'salary', 'utilities', 'transport', 'supplies', 'maintenance', 'other')
    ),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    mode TEXT NOT NULL CHECK (mode IN ('cash', 'bank', 'upi')),
    note TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL
);

CREATE INDEX expenses_branch_date ON expenses (branch_id, business_date, created_at);

-- One saved cash count per branch/day. Expected cash and variance are derived
-- from sales, refunds, cash expenses and cash supplier payments; they are not
-- stored and cannot drift.
CREATE TABLE daily_cash_reconciliations (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    ledger_date TEXT NOT NULL,
    opening_cash_paise INTEGER NOT NULL CHECK (opening_cash_paise >= 0),
    counted_cash_paise INTEGER NOT NULL CHECK (counted_cash_paise >= 0),
    note TEXT,
    reconciled_by_user_id TEXT REFERENCES users(id),
    reconciled_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (branch_id, ledger_date)
);

CREATE INDEX daily_cash_reconciliations_branch_date
    ON daily_cash_reconciliations (branch_id, ledger_date);
