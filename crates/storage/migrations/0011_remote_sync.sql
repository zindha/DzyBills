-- Reference implementation limitation: device_secret is plaintext at rest.
-- Protect this file with the operating system account; replace with an OS vault
-- before production deployment. Bearer session tokens are never stored locally.
CREATE TABLE remote_sync_settings (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    endpoint TEXT NOT NULL,
    device_id TEXT NOT NULL,
    device_secret TEXT NOT NULL,
    pull_cursor INTEGER NOT NULL DEFAULT 0 CHECK (pull_cursor >= 0),
    last_error TEXT,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, branch_id, terminal_id)
);
