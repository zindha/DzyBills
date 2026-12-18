-- Durable retry queue for failed e-way and IRP portal submissions/actions.

CREATE TABLE portal_retry_queue (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (
        kind IN ('eway_submit', 'eway_cancel', 'eway_update_partb', 'irp_submit', 'irp_cancel')
    ),
    request_json TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'submitted', 'abandoned')),
    last_error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (branch_id, invoice_id, kind)
);

CREATE INDEX portal_retry_due
    ON portal_retry_queue (branch_id, status, next_attempt_at);
