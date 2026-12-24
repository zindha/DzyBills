-- This identifier belongs to the local installation, independent of active branch.
CREATE TABLE support_installation (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    installation_id TEXT NOT NULL UNIQUE
);
INSERT INTO support_installation VALUES (1, lower(hex(randomblob(16))));

CREATE TABLE support_enrollments (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    key_id TEXT NOT NULL,
    installation_id TEXT NOT NULL REFERENCES support_installation(installation_id),
    public_key BLOB NOT NULL CHECK (length(public_key) = 32),
    administrator_id TEXT NOT NULL REFERENCES users(id),
    enrolled_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, key_id)
);

CREATE TABLE support_requests (
    request_id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL,
    key_id TEXT NOT NULL,
    canonical_request BLOB NOT NULL,
    expires_at INTEGER NOT NULL,
    FOREIGN KEY (tenant_id, key_id) REFERENCES support_enrollments(tenant_id, key_id) ON DELETE CASCADE
);

CREATE TABLE support_consumed (
    approval_id TEXT PRIMARY KEY NOT NULL,
    request_id TEXT NOT NULL UNIQUE,
    consumed_at INTEGER NOT NULL
);
