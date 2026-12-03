PRAGMA foreign_keys = ON;

CREATE TABLE medicines (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    name TEXT NOT NULL,
    generic_name TEXT,
    manufacturer TEXT,
    strength TEXT,
    dosage_form TEXT NOT NULL,
    schedule TEXT NOT NULL CHECK (schedule IN ('general', 'h', 'h1', 'x')),
    hsn_code TEXT NOT NULL,
    gst_rate INTEGER NOT NULL CHECK (gst_rate IN (0, 5, 12, 18)),
    units_per_strip INTEGER NOT NULL CHECK (units_per_strip > 0),
    strips_per_box INTEGER NOT NULL CHECK (strips_per_box > 0),
    reorder_level_units INTEGER NOT NULL CHECK (reorder_level_units >= 0),
    is_active INTEGER NOT NULL DEFAULT 1 CHECK (is_active IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX medicines_branch_name ON medicines (branch_id, name);

CREATE TABLE medicine_barcodes (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    barcode TEXT NOT NULL,
    medicine_id TEXT NOT NULL REFERENCES medicines(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (branch_id, barcode)
);

CREATE TABLE batches (
    id TEXT PRIMARY KEY NOT NULL,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_number TEXT NOT NULL,
    expiry_date TEXT NOT NULL,
    received_on TEXT NOT NULL,
    units_received INTEGER NOT NULL CHECK (units_received > 0),
    units_on_hand INTEGER NOT NULL CHECK (units_on_hand >= 0),
    cost_per_unit_paise INTEGER NOT NULL CHECK (cost_per_unit_paise >= 0),
    mrp_per_unit_paise INTEGER NOT NULL CHECK (mrp_per_unit_paise >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (medicine_id, batch_number, expiry_date)
);

CREATE INDEX batches_fefo ON batches (medicine_id, expiry_date, received_on);
CREATE INDEX batches_branch_expiry ON batches (branch_id, expiry_date);

CREATE TABLE stock_movements (
    id TEXT PRIMARY KEY NOT NULL,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_id TEXT REFERENCES batches(id),
    kind TEXT NOT NULL CHECK (
        kind IN (
            'opening',
            'purchase',
            'sale',
            'customer_return',
            'adjustment_increase',
            'adjustment_decrease',
            'expiry_write_off'
        )
    ),
    units_delta INTEGER NOT NULL CHECK (units_delta <> 0),
    units_after INTEGER NOT NULL CHECK (units_after >= 0),
    reference TEXT,
    actor_user_id TEXT REFERENCES users(id),
    occurred_at INTEGER NOT NULL
);

CREATE INDEX stock_movements_medicine ON stock_movements (medicine_id, occurred_at);
