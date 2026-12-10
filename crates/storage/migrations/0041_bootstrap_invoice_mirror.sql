PRAGMA foreign_keys = ON;

-- Read-only bootstrap mirror. These tables never feed live sales, stock or ledgers.
CREATE TABLE bootstrap_invoices (
    event_id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL,
    invoice_number TEXT,
    payment_mode TEXT,
    taxable_paise INTEGER,
    cgst_paise INTEGER,
    sgst_paise INTEGER,
    igst_paise INTEGER,
    round_off_paise INTEGER,
    total_paise INTEGER,
    source_created_at INTEGER,
    payload_json TEXT NOT NULL,
    materialized_at INTEGER NOT NULL,
    UNIQUE (tenant_id, invoice_id)
);

CREATE TABLE bootstrap_invoice_lines (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL REFERENCES bootstrap_invoices(event_id) ON DELETE CASCADE,
    line_index INTEGER NOT NULL,
    medicine_id TEXT,
    batch_id TEXT,
    medicine_name TEXT,
    batch_number TEXT,
    expiry TEXT,
    units INTEGER,
    free_units INTEGER,
    unit_price_paise INTEGER,
    taxable_paise INTEGER,
    cgst_paise INTEGER,
    sgst_paise INTEGER,
    igst_paise INTEGER,
    total_paise INTEGER
);
CREATE INDEX bootstrap_invoice_lines_event ON bootstrap_invoice_lines (event_id, line_index);
