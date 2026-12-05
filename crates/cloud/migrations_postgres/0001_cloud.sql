-- PostgreSQL DDL mirror only. The reference runtime uses SQLite.
-- This file has NOT been executed against a PostgreSQL server in this environment.
BEGIN;

CREATE TABLE cloud_devices (
    device_id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    secret_salt TEXT NOT NULL,
    secret_hash BYTEA NOT NULL,
    is_active SMALLINT NOT NULL DEFAULT 1 CHECK (is_active IN (0, 1))
);
CREATE TABLE cloud_sessions (
    token_hash BYTEA PRIMARY KEY,
    device_id TEXT NOT NULL REFERENCES cloud_devices(device_id),
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    expires_at BIGINT NOT NULL
);
CREATE INDEX cloud_sessions_expiry ON cloud_sessions(expires_at);

CREATE TABLE cloud_events (
    cursor BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_id TEXT NOT NULL,
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    payload_json JSONB NOT NULL,
    envelope_json JSONB NOT NULL,
    accepted_at BIGINT NOT NULL,
    UNIQUE (tenant_id, event_id)
);
CREATE INDEX cloud_events_pull ON cloud_events(tenant_id, cursor);
CREATE INDEX cloud_events_entity ON cloud_events(tenant_id, entity_type, entity_id, cursor);
CREATE TABLE cloud_conflicts (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    event_id TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    accepted_envelope_json JSONB NOT NULL,
    remote_envelope_json JSONB NOT NULL,
    created_at BIGINT NOT NULL,
    UNIQUE (tenant_id, event_id)
);

CREATE TABLE cloud_invoices (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL,
    invoice_number TEXT NOT NULL,
    payment_mode TEXT NOT NULL CHECK (payment_mode IN ('cash', 'upi', 'card', 'credit')),
    taxable_paise BIGINT NOT NULL CHECK (taxable_paise >= 0),
    cgst_paise BIGINT NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise BIGINT NOT NULL CHECK (sgst_paise >= 0),
    round_off_paise BIGINT NOT NULL,
    total_paise BIGINT NOT NULL CHECK (total_paise >= 0),
    loyalty_points_earned BIGINT NOT NULL DEFAULT 0,
    loyalty_points_redeemed BIGINT NOT NULL DEFAULT 0,
    loyalty_discount_paise BIGINT NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, id)
);
CREATE TABLE cloud_invoice_items (
    tenant_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL,
    line_index BIGINT NOT NULL,
    medicine_id TEXT NOT NULL,
    batch_id TEXT NOT NULL,
    medicine_name TEXT NOT NULL,
    hsn_code TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    expiry TEXT NOT NULL,
    units BIGINT NOT NULL CHECK (units > 0),
    free_units BIGINT NOT NULL DEFAULT 0,
    unit_price_paise BIGINT NOT NULL CHECK (unit_price_paise >= 0),
    gst_rate_percent BIGINT NOT NULL,
    taxable_paise BIGINT NOT NULL,
    cgst_paise BIGINT NOT NULL,
    sgst_paise BIGINT NOT NULL,
    total_paise BIGINT NOT NULL,
    cost_per_unit_paise BIGINT NOT NULL CHECK (cost_per_unit_paise >= 0),
    PRIMARY KEY (tenant_id, invoice_id, line_index),
    FOREIGN KEY (tenant_id, invoice_id) REFERENCES cloud_invoices(tenant_id, id)
);
CREATE TABLE cloud_payments (
    tenant_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL,
    payment_mode TEXT NOT NULL,
    amount_paise BIGINT NOT NULL CHECK (amount_paise >= 0),
    created_at BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, invoice_id),
    FOREIGN KEY (tenant_id, invoice_id) REFERENCES cloud_invoices(tenant_id, id)
);
CREATE TABLE cloud_customer_returns (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL,
    credit_note_number TEXT NOT NULL,
    invoice_line_id TEXT NOT NULL,
    medicine_id TEXT NOT NULL,
    batch_id TEXT NOT NULL,
    units BIGINT NOT NULL CHECK (units > 0),
    taxable_paise BIGINT NOT NULL,
    cgst_paise BIGINT NOT NULL,
    sgst_paise BIGINT NOT NULL,
    round_off_paise BIGINT NOT NULL,
    total_paise BIGINT NOT NULL,
    payload_json JSONB NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, id)
);
CREATE TABLE cloud_supplier_returns (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    medicine_id TEXT NOT NULL,
    batch_id TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    units BIGINT NOT NULL CHECK (units > 0),
    units_on_hand BIGINT NOT NULL CHECK (units_on_hand >= 0),
    payload_json JSONB NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, id)
);
CREATE TABLE cloud_stock_audits (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    audit_date TEXT NOT NULL,
    notes TEXT,
    total_variance BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, id)
);
CREATE TABLE cloud_stock_adjustments (
    tenant_id TEXT NOT NULL,
    audit_id TEXT NOT NULL,
    line_index BIGINT NOT NULL,
    medicine_id TEXT NOT NULL,
    batch_id TEXT NOT NULL,
    batch_number TEXT NOT NULL,
    system_units BIGINT NOT NULL CHECK (system_units >= 0),
    counted_units BIGINT NOT NULL CHECK (counted_units >= 0),
    variance BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, audit_id, line_index),
    FOREIGN KEY (tenant_id, audit_id) REFERENCES cloud_stock_audits(tenant_id, id)
);

COMMIT;
