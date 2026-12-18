CREATE TABLE cloud_stock_transfers (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    transfer_number TEXT NOT NULL,
    from_branch_id TEXT NOT NULL,
    to_branch_id TEXT NOT NULL,
    status TEXT NOT NULL,
    notes TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id),
    UNIQUE (tenant_id, from_branch_id, transfer_number)
);

CREATE INDEX cloud_stock_transfers_to_branch
    ON cloud_stock_transfers (tenant_id, to_branch_id, status);

CREATE TABLE cloud_stock_transfer_lines (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    transfer_id TEXT NOT NULL,
    source_medicine_id TEXT NOT NULL,
    source_batch_id TEXT NOT NULL,
    medicine_name TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    expiry_date TEXT NOT NULL,
    units INTEGER NOT NULL CHECK (units > 0),
    received_units INTEGER NOT NULL DEFAULT 0 CHECK (received_units >= 0),
    cost_per_unit_paise INTEGER NOT NULL CHECK (cost_per_unit_paise >= 0),
    mrp_per_unit_paise INTEGER NOT NULL CHECK (mrp_per_unit_paise >= 0),
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_stock_transfer_lines_transfer
    ON cloud_stock_transfer_lines (tenant_id, transfer_id);
