-- Local-only mobile credentials and review queues; none are cloud sync entities.
CREATE TABLE mobile_pairing_tokens (
    token_hash TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    expires_at INTEGER NOT NULL,
    used_at INTEGER,
    created_at INTEGER NOT NULL,
    CHECK (expires_at > created_at)
);
CREATE INDEX mobile_pairing_scope ON mobile_pairing_tokens(tenant_id, branch_id, terminal_id, expires_at);

CREATE TABLE mobile_devices (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    name TEXT NOT NULL,
    token_hash TEXT UNIQUE NOT NULL,
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER,
    revoked_at INTEGER,
    CHECK (expires_at > created_at)
);
CREATE INDEX mobile_devices_scope ON mobile_devices(tenant_id, branch_id, terminal_id, revoked_at);

CREATE TABLE mobile_cart_additions (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    device_id TEXT NOT NULL REFERENCES mobile_devices(id),
    barcode TEXT NOT NULL,
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    qty INTEGER NOT NULL CHECK (qty BETWEEN 1 AND 9999),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'consumed')),
    created_at INTEGER NOT NULL,
    consumed_at INTEGER,
    CHECK ((status = 'pending' AND consumed_at IS NULL) OR (status = 'consumed' AND consumed_at IS NOT NULL))
);
CREATE INDEX mobile_cart_pending ON mobile_cart_additions(tenant_id, branch_id, terminal_id, status, created_at);
CREATE INDEX mobile_cart_device ON mobile_cart_additions(device_id, status);

CREATE TABLE mobile_bill_uploads (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    device_id TEXT NOT NULL REFERENCES mobile_devices(id),
    supplier_hint TEXT,
    invoice_hint TEXT,
    status TEXT NOT NULL DEFAULT 'needs_review' CHECK (status IN ('needs_review', 'posted', 'failed')),
    message TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX mobile_uploads_pending ON mobile_bill_uploads(tenant_id, branch_id, terminal_id, status, created_at);
CREATE INDEX mobile_uploads_device ON mobile_bill_uploads(device_id, status);

CREATE TABLE mobile_bill_pages (
    upload_id TEXT NOT NULL REFERENCES mobile_bill_uploads(id) ON DELETE CASCADE,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    page_no INTEGER NOT NULL CHECK (page_no BETWEEN 1 AND 5),
    image_path TEXT NOT NULL,
    mime TEXT NOT NULL CHECK (mime = 'image/jpeg'),
    ocr_text TEXT NOT NULL,
    blocks_json TEXT NOT NULL CHECK (json_valid(blocks_json)),
    PRIMARY KEY (upload_id, page_no)
);
CREATE INDEX mobile_pages_scope ON mobile_bill_pages(tenant_id, branch_id, terminal_id, upload_id);

CREATE TABLE mobile_bill_draft_lines (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    upload_id TEXT NOT NULL REFERENCES mobile_bill_uploads(id) ON DELETE CASCADE,
    line_no INTEGER NOT NULL CHECK (line_no > 0),
    raw_text TEXT NOT NULL,
    medicine_id TEXT REFERENCES medicines(id),
    name TEXT NOT NULL,
    qty INTEGER CHECK (qty BETWEEN 1 AND 9999),
    unit_cost_paise INTEGER CHECK (unit_cost_paise >= 0),
    mrp_paise INTEGER CHECK (mrp_paise > 0),
    batch_number TEXT,
    expiry_date TEXT,
    confidence REAL NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    needs_review INTEGER NOT NULL CHECK (needs_review IN (0, 1)),
    UNIQUE (upload_id, line_no)
);
CREATE INDEX mobile_drafts_scope ON mobile_bill_draft_lines(tenant_id, branch_id, terminal_id, upload_id, needs_review);
