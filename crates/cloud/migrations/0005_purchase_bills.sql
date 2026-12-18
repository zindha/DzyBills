CREATE TABLE cloud_purchase_bills (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    supplier_id TEXT NOT NULL,
    invoice_number TEXT NOT NULL,
    invoice_date TEXT NOT NULL,
    taxable_paise INTEGER NOT NULL CHECK (taxable_paise >= 0),
    tax_paise INTEGER NOT NULL CHECK (tax_paise >= 0),
    grand_total_paise INTEGER NOT NULL CHECK (grand_total_paise >= 0),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_purchase_bills_branch_date
    ON cloud_purchase_bills (tenant_id, branch_id, invoice_date);

CREATE TABLE cloud_purchase_bill_lines (
    tenant_id TEXT NOT NULL,
    purchase_bill_id TEXT NOT NULL,
    line_index INTEGER NOT NULL,
    medicine_id TEXT NOT NULL,
    batch_id TEXT,
    medicine_name TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    expiry TEXT NOT NULL,
    units INTEGER NOT NULL CHECK (units > 0),
    free_units INTEGER NOT NULL DEFAULT 0 CHECK (free_units >= 0),
    unit_cost_paise INTEGER NOT NULL CHECK (unit_cost_paise >= 0),
    mrp_paise INTEGER NOT NULL CHECK (mrp_paise >= 0),
    gst_rate_percent INTEGER NOT NULL,
    taxable_paise INTEGER NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise INTEGER NOT NULL CHECK (sgst_paise >= 0),
    igst_paise INTEGER NOT NULL CHECK (igst_paise >= 0),
    total_paise INTEGER NOT NULL CHECK (total_paise >= 0),
    PRIMARY KEY (tenant_id, purchase_bill_id, line_index),
    FOREIGN KEY (tenant_id, purchase_bill_id) REFERENCES cloud_purchase_bills(tenant_id, id)
);
