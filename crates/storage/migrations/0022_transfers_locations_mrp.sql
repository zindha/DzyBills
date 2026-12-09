PRAGMA foreign_keys = ON;

-- Physical storage location on the medicine master.
ALTER TABLE medicines ADD COLUMN rack TEXT;
ALTER TABLE medicines ADD COLUMN bin TEXT;

-- Immutable MRP observations. One row is written for every receipt into a
-- batch, including purchase bills and inter-branch transfers, so later MRP
-- changes remain visible.
CREATE TABLE mrp_history (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_id TEXT NOT NULL REFERENCES batches(id),
    mrp_per_unit_paise INTEGER NOT NULL CHECK (mrp_per_unit_paise >= 0),
    source TEXT NOT NULL CHECK (source IN ('receipt', 'purchase', 'transfer_in')),
    reference TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL
);

CREATE INDEX mrp_history_medicine_time
    ON mrp_history (medicine_id, created_at);
CREATE INDEX mrp_history_branch_time
    ON mrp_history (branch_id, created_at);

-- Inter-branch transfers deduct stock at send time and remain in transit until
-- the destination branch receives them. Cancelling restores the source lots.
CREATE TABLE stock_transfer_counters (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    fiscal_year TEXT NOT NULL,
    next_sequence INTEGER NOT NULL CHECK (next_sequence >= 1),
    PRIMARY KEY (branch_id, fiscal_year)
);

CREATE TABLE stock_transfers (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    transfer_number TEXT NOT NULL,
    from_branch_id TEXT NOT NULL REFERENCES branches(id),
    to_branch_id TEXT NOT NULL REFERENCES branches(id),
    status TEXT NOT NULL DEFAULT 'in_transit'
        CHECK (status IN ('in_transit', 'received', 'cancelled')),
    notes TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    received_by_user_id TEXT REFERENCES users(id),
    received_at INTEGER,
    CHECK (from_branch_id <> to_branch_id),
    UNIQUE (from_branch_id, transfer_number)
);

CREATE INDEX stock_transfers_from ON stock_transfers (from_branch_id, created_at);
CREATE INDEX stock_transfers_to ON stock_transfers (to_branch_id, created_at);

CREATE TABLE stock_transfer_lines (
    id TEXT PRIMARY KEY NOT NULL,
    stock_transfer_id TEXT NOT NULL REFERENCES stock_transfers(id) ON DELETE CASCADE,
    source_medicine_id TEXT NOT NULL REFERENCES medicines(id),
    source_batch_id TEXT NOT NULL REFERENCES batches(id),
    medicine_name TEXT NOT NULL,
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
    rack TEXT,
    bin TEXT,
    batch_number TEXT NOT NULL,
    expiry_date TEXT NOT NULL,
    units INTEGER NOT NULL CHECK (units > 0),
    cost_per_unit_paise INTEGER NOT NULL CHECK (cost_per_unit_paise >= 0),
    mrp_per_unit_paise INTEGER NOT NULL CHECK (mrp_per_unit_paise >= 0),
    created_at INTEGER NOT NULL
);

CREATE INDEX stock_transfer_lines_transfer
    ON stock_transfer_lines (stock_transfer_id, created_at);

-- The movement check gains transfer kinds without changing existing rows.
CREATE TABLE stock_movements_new (
    id TEXT PRIMARY KEY NOT NULL,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_id TEXT REFERENCES batches(id),
    kind TEXT NOT NULL CHECK (
        kind IN (
            'opening',
            'purchase',
            'sale',
            'purchase_return',
            'customer_return',
            'adjustment_increase',
            'adjustment_decrease',
            'expiry_write_off',
            'transfer_out',
            'transfer_in',
            'transfer_cancel'
        )
    ),
    units_delta INTEGER NOT NULL CHECK (units_delta <> 0),
    units_after INTEGER NOT NULL CHECK (units_after >= 0),
    reference TEXT,
    actor_user_id TEXT REFERENCES users(id),
    occurred_at INTEGER NOT NULL
);

INSERT INTO stock_movements_new
    (id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
     reference, actor_user_id, occurred_at)
SELECT id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
       reference, actor_user_id, occurred_at
FROM stock_movements;

DROP TABLE stock_movements;
ALTER TABLE stock_movements_new RENAME TO stock_movements;
CREATE INDEX stock_movements_medicine
    ON stock_movements (medicine_id, occurred_at);
