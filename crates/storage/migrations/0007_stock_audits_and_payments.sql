PRAGMA foreign_keys = ON;

CREATE TABLE stock_audits (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    audit_date TEXT NOT NULL,
    notes TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL
);

CREATE INDEX stock_audits_branch_created ON stock_audits (branch_id, created_at);

CREATE TABLE stock_audit_lines (
    id TEXT PRIMARY KEY NOT NULL,
    stock_audit_id TEXT NOT NULL REFERENCES stock_audits(id) ON DELETE CASCADE,
    batch_id TEXT NOT NULL REFERENCES batches(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    system_units INTEGER NOT NULL CHECK (system_units >= 0),
    counted_units INTEGER NOT NULL CHECK (counted_units >= 0),
    variance INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX stock_audit_lines_audit ON stock_audit_lines (stock_audit_id);

CREATE TABLE supplier_payments (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    supplier_id TEXT NOT NULL REFERENCES suppliers(id),
    purchase_order_id TEXT REFERENCES purchase_orders(id),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    mode TEXT NOT NULL CHECK (mode IN ('cash', 'bank', 'upi')),
    reference TEXT,
    paid_on TEXT NOT NULL,
    notes TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL
);

CREATE INDEX supplier_payments_branch_created ON supplier_payments (branch_id, created_at);
