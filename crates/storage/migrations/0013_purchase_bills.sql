PRAGMA foreign_keys = ON;

CREATE TABLE purchase_bills (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    supplier_id TEXT NOT NULL REFERENCES suppliers(id),
    invoice_number TEXT NOT NULL,
    invoice_date TEXT NOT NULL,
    total_paise INTEGER NOT NULL CHECK (total_paise >= 0),
    notes TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (branch_id, supplier_id, invoice_number)
);

CREATE INDEX purchase_bills_branch_created ON purchase_bills (branch_id, created_at);

CREATE TABLE purchase_bill_lines (
    id TEXT PRIMARY KEY NOT NULL,
    purchase_bill_id TEXT NOT NULL REFERENCES purchase_bills(id) ON DELETE CASCADE,
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    units INTEGER NOT NULL CHECK (units > 0),
    unit_cost_paise INTEGER NOT NULL CHECK (unit_cost_paise >= 0),
    mrp_paise INTEGER NOT NULL CHECK (mrp_paise > 0),
    batch_number TEXT NOT NULL,
    expiry_date TEXT NOT NULL,
    line_total_paise INTEGER NOT NULL CHECK (line_total_paise >= 0),
    created_at INTEGER NOT NULL
);

CREATE INDEX purchase_bill_lines_bill ON purchase_bill_lines (purchase_bill_id);
