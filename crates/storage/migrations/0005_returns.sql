PRAGMA foreign_keys = ON;

CREATE TABLE sales_returns (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    invoice_id TEXT NOT NULL REFERENCES invoices(id),
    credit_note_number TEXT NOT NULL,
    reason TEXT,
    taxable_paise INTEGER NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise INTEGER NOT NULL CHECK (sgst_paise >= 0),
    round_off_paise INTEGER NOT NULL,
    total_paise INTEGER NOT NULL CHECK (total_paise >= 0),
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    UNIQUE (branch_id, credit_note_number)
);

CREATE INDEX sales_returns_invoice ON sales_returns (invoice_id, created_at);

CREATE TABLE sales_return_lines (
    id TEXT PRIMARY KEY NOT NULL,
    sales_return_id TEXT NOT NULL REFERENCES sales_returns(id) ON DELETE CASCADE,
    invoice_line_id TEXT NOT NULL REFERENCES invoice_lines(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_id TEXT NOT NULL REFERENCES batches(id),
    units INTEGER NOT NULL CHECK (units > 0),
    unit_price_paise INTEGER NOT NULL CHECK (unit_price_paise >= 0),
    gst_rate INTEGER NOT NULL CHECK (gst_rate IN (0, 5, 12, 18)),
    taxable_paise INTEGER NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise INTEGER NOT NULL CHECK (sgst_paise >= 0),
    line_total_paise INTEGER NOT NULL CHECK (line_total_paise >= 0),
    created_at INTEGER NOT NULL
);

CREATE INDEX sales_return_lines_invoice_line ON sales_return_lines (invoice_line_id);
