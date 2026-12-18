CREATE TABLE cloud_batches (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    medicine_id TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    expiry TEXT NOT NULL,
    received_on TEXT NOT NULL,
    units_received INTEGER NOT NULL CHECK (units_received >= 0),
    unit_cost_paise INTEGER NOT NULL CHECK (unit_cost_paise >= 0),
    mrp_per_unit_paise INTEGER NOT NULL CHECK (mrp_per_unit_paise > 0),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_batches_branch_medicine
    ON cloud_batches (tenant_id, branch_id, medicine_id);
