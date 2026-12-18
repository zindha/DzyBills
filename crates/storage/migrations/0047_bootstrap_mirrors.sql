-- Read-only bootstrap mirrors for pulled purchase bills, customer returns
-- and stock audits (invoices already mirror via 0041). Keyed by the cloud
-- event id so re-pulls never duplicate; these tables never write back into
-- live business data.
CREATE TABLE bootstrap_purchase_bills (
    event_id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    purchase_bill_id TEXT NOT NULL,
    supplier_id TEXT,
    supplier_name TEXT,
    invoice_number TEXT,
    invoice_date TEXT,
    total_paise INTEGER,
    tax_paise INTEGER,
    grand_total_paise INTEGER,
    source_created_at INTEGER,
    materialized_at INTEGER NOT NULL
);

CREATE TABLE bootstrap_purchase_bill_lines (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL REFERENCES bootstrap_purchase_bills(event_id) ON DELETE CASCADE,
    line_index INTEGER NOT NULL,
    medicine_id TEXT,
    medicine_name TEXT,
    batch_number TEXT,
    expiry TEXT,
    units INTEGER,
    free_units INTEGER,
    unit_cost_paise INTEGER,
    mrp_paise INTEGER,
    line_total_paise INTEGER
);

CREATE INDEX bootstrap_purchase_bill_lines_event
    ON bootstrap_purchase_bill_lines (event_id, line_index);

CREATE TABLE bootstrap_customer_returns (
    event_id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    sales_return_id TEXT NOT NULL,
    invoice_id TEXT,
    invoice_number TEXT,
    credit_note_number TEXT,
    medicine_id TEXT,
    units INTEGER,
    total_paise INTEGER,
    source_created_at INTEGER,
    materialized_at INTEGER NOT NULL
);

CREATE TABLE bootstrap_stock_audits (
    event_id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    audit_id TEXT NOT NULL,
    audit_date TEXT,
    total_variance INTEGER,
    source_created_at INTEGER,
    materialized_at INTEGER NOT NULL
);

CREATE TABLE bootstrap_stock_audit_lines (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL REFERENCES bootstrap_stock_audits(event_id) ON DELETE CASCADE,
    line_index INTEGER NOT NULL,
    medicine_id TEXT,
    batch_id TEXT,
    batch_number TEXT,
    system_units INTEGER,
    counted_units INTEGER,
    variance INTEGER
);

CREATE INDEX bootstrap_stock_audit_lines_event
    ON bootstrap_stock_audit_lines (event_id, line_index);
