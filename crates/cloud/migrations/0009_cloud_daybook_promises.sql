CREATE TABLE cloud_expenses (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    business_date TEXT NOT NULL,
    category TEXT NOT NULL,
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    mode TEXT NOT NULL,
    note TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_expenses_branch_date
    ON cloud_expenses (tenant_id, branch_id, business_date);

CREATE TABLE cloud_cash_reconciliations (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    ledger_date TEXT NOT NULL,
    opening_cash_paise INTEGER NOT NULL CHECK (opening_cash_paise >= 0),
    counted_cash_paise INTEGER NOT NULL CHECK (counted_cash_paise >= 0),
    note TEXT,
    cash_sales_paise INTEGER NOT NULL CHECK (cash_sales_paise >= 0),
    cash_refunds_paise INTEGER NOT NULL CHECK (cash_refunds_paise >= 0),
    cash_expenses_paise INTEGER NOT NULL CHECK (cash_expenses_paise >= 0),
    cash_supplier_payments_paise INTEGER NOT NULL CHECK (cash_supplier_payments_paise >= 0),
    expected_cash_paise INTEGER NOT NULL,
    variance_paise INTEGER NOT NULL,
    reconciled_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id),
    UNIQUE (tenant_id, branch_id, ledger_date)
);

CREATE TABLE cloud_promise_orders (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    medicine_id TEXT,
    medicine_name TEXT NOT NULL,
    quantity INTEGER NOT NULL CHECK (quantity BETWEEN 1 AND 9999),
    customer_id TEXT,
    customer_name TEXT,
    customer_phone TEXT,
    substitute_medicine_id TEXT,
    status TEXT NOT NULL,
    notes TEXT,
    fulfilled_invoice_number TEXT,
    fulfilled_at INTEGER,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_promise_orders_branch_status
    ON cloud_promise_orders (tenant_id, branch_id, status, created_at);
