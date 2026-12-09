PRAGMA foreign_keys = ON;

CREATE TABLE mobile_returns (
    tenant_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    client_return_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'posted')),
    return_id TEXT,
    credit_note_number TEXT,
    response_json TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, branch_id, terminal_id, device_id, client_return_id)
);
