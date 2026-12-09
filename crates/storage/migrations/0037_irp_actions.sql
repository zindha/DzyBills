PRAGMA foreign_keys = ON;

CREATE TABLE irp_actions (
    id TEXT PRIMARY KEY NOT NULL,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('cancel')),
    status TEXT NOT NULL CHECK (status IN ('submitted', 'failed')),
    request_json TEXT NOT NULL,
    response_json TEXT,
    error TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX irp_actions_invoice ON irp_actions (branch_id, invoice_id, created_at);
