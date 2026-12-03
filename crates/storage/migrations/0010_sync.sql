PRAGMA foreign_keys = ON;

CREATE TABLE sync_outbox (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL UNIQUE,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT REFERENCES terminals(id),
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL CHECK (operation IN ('create', 'update', 'delete')),
    payload_json TEXT NOT NULL CHECK (json_valid(payload_json)),
    status TEXT NOT NULL CHECK (status IN ('pending', 'sent', 'failed', 'applied')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_error TEXT,
    created_at INTEGER NOT NULL,
    sent_at INTEGER,
    applied_at INTEGER
);

CREATE INDEX sync_outbox_pending ON sync_outbox (tenant_id, status, created_at);
CREATE INDEX sync_outbox_entity ON sync_outbox (tenant_id, entity_type, entity_id);

CREATE TABLE sync_cursors (
    scope_key TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT REFERENCES branches(id),
    terminal_id TEXT REFERENCES terminals(id),
    cursor_value INTEGER NOT NULL CHECK (cursor_value >= 0),
    updated_at INTEGER NOT NULL
);

CREATE TABLE sync_conflicts (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL UNIQUE,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT REFERENCES terminals(id),
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL CHECK (operation IN ('create', 'update', 'delete')),
    local_payload_json TEXT NOT NULL CHECK (json_valid(local_payload_json)),
    remote_payload_json TEXT NOT NULL CHECK (json_valid(remote_payload_json)),
    resolution TEXT NOT NULL DEFAULT 'pending'
        CHECK (resolution IN ('pending', 'local', 'remote', 'merged')),
    created_at INTEGER NOT NULL,
    resolved_at INTEGER
);

CREATE INDEX sync_conflicts_pending ON sync_conflicts (tenant_id, resolution, created_at);

INSERT OR IGNORE INTO roles (id, tenant_id, code, name, created_at)
SELECT lower(hex(randomblob(16))), t.id, 'AUDITOR', 'Auditor', 0 FROM tenants t;
