CREATE TABLE cloud_medicines (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    generic_name TEXT,
    manufacturer TEXT,
    strength TEXT,
    dosage_form TEXT NOT NULL,
    schedule TEXT NOT NULL,
    hsn_code TEXT NOT NULL,
    gst_rate_percent INTEGER NOT NULL,
    units_per_strip INTEGER NOT NULL,
    strips_per_box INTEGER NOT NULL,
    reorder_level_units INTEGER NOT NULL,
    rack TEXT,
    bin TEXT,
    ptr_per_unit_paise INTEGER,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE TABLE cloud_medicine_barcodes (
    tenant_id TEXT NOT NULL,
    medicine_id TEXT NOT NULL,
    barcode TEXT NOT NULL,
    PRIMARY KEY (tenant_id, medicine_id, barcode),
    FOREIGN KEY (tenant_id, medicine_id) REFERENCES cloud_medicines(tenant_id, id)
);

CREATE TABLE cloud_customers (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    phone TEXT NOT NULL DEFAULT '',
    address TEXT,
    gstin TEXT,
    account_type TEXT NOT NULL,
    trade_discount_bp INTEGER NOT NULL DEFAULT 0,
    credit_limit_paise INTEGER,
    minimum_order_paise INTEGER,
    is_active INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE TABLE cloud_suppliers (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    phone TEXT,
    gstin TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE TABLE cloud_doctors (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    registration_number TEXT NOT NULL DEFAULT '',
    specialty TEXT NOT NULL DEFAULT '',
    phone TEXT NOT NULL DEFAULT '',
    commission_bp INTEGER NOT NULL DEFAULT 0,
    is_active INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);
