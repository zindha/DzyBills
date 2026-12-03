PRAGMA foreign_keys = ON;

CREATE TABLE suppliers (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    name TEXT NOT NULL,
    phone TEXT,
    gstin TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX suppliers_branch_name ON suppliers (branch_id, name);

CREATE TABLE purchase_counters (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    fiscal_year TEXT NOT NULL,
    next_sequence INTEGER NOT NULL CHECK (next_sequence >= 1),
    PRIMARY KEY (branch_id, fiscal_year)
);

CREATE TABLE purchase_orders (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    supplier_id TEXT NOT NULL REFERENCES suppliers(id),
    po_number TEXT NOT NULL,
    fiscal_year TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'received', 'cancelled')),
    expected_on TEXT,
    notes TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (branch_id, po_number)
);

CREATE INDEX purchase_orders_branch_created ON purchase_orders (branch_id, created_at);

CREATE TABLE purchase_order_lines (
    id TEXT PRIMARY KEY NOT NULL,
    purchase_order_id TEXT NOT NULL REFERENCES purchase_orders(id) ON DELETE CASCADE,
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    units INTEGER NOT NULL CHECK (units > 0),
    unit_cost_paise INTEGER NOT NULL CHECK (unit_cost_paise >= 0),
    created_at INTEGER NOT NULL
);

CREATE INDEX purchase_order_lines_order ON purchase_order_lines (purchase_order_id);
