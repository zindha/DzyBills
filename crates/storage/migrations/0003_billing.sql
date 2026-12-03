PRAGMA foreign_keys = ON;

CREATE TABLE invoice_counters (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    fiscal_year TEXT NOT NULL,
    next_sequence INTEGER NOT NULL CHECK (next_sequence >= 1),
    PRIMARY KEY (branch_id, fiscal_year)
);

CREATE TABLE invoices (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT REFERENCES terminals(id),
    invoice_number TEXT NOT NULL,
    fiscal_year TEXT NOT NULL,
    customer_name TEXT,
    customer_phone TEXT,
    doctor_name TEXT,
    prescription_number TEXT,
    payment_mode TEXT NOT NULL CHECK (payment_mode IN ('cash', 'upi', 'card', 'credit')),
    taxable_paise INTEGER NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise INTEGER NOT NULL CHECK (sgst_paise >= 0),
    round_off_paise INTEGER NOT NULL,
    total_paise INTEGER NOT NULL CHECK (total_paise >= 0),
    status TEXT NOT NULL DEFAULT 'completed' CHECK (status IN ('completed', 'cancelled')),
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    UNIQUE (branch_id, invoice_number)
);

CREATE INDEX invoices_branch_created ON invoices (branch_id, created_at);

CREATE TABLE invoice_lines (
    id TEXT PRIMARY KEY NOT NULL,
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_id TEXT NOT NULL REFERENCES batches(id),
    medicine_name TEXT NOT NULL,
    hsn_code TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    expiry_date TEXT NOT NULL,
    units INTEGER NOT NULL CHECK (units > 0),
    unit_price_paise INTEGER NOT NULL CHECK (unit_price_paise >= 0),
    gst_rate INTEGER NOT NULL CHECK (gst_rate IN (0, 5, 12, 18)),
    taxable_paise INTEGER NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise INTEGER NOT NULL CHECK (sgst_paise >= 0),
    line_total_paise INTEGER NOT NULL CHECK (line_total_paise >= 0),
    cost_per_unit_paise INTEGER NOT NULL CHECK (cost_per_unit_paise >= 0)
);

CREATE INDEX invoice_lines_invoice ON invoice_lines (invoice_id);
