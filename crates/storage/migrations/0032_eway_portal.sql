PRAGMA foreign_keys = ON;

CREATE TABLE eway_portal_settings (
    branch_id TEXT PRIMARY KEY NOT NULL REFERENCES branches(id),
    endpoint TEXT NOT NULL,
    token TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE eway_submissions (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    status TEXT NOT NULL CHECK (status IN ('submitted', 'failed')),
    eway_bill_no TEXT,
    eway_bill_date TEXT,
    valid_upto TEXT,
    request_json TEXT NOT NULL,
    response_json TEXT,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (branch_id, invoice_id)
);
