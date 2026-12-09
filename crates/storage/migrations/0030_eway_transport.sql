PRAGMA foreign_keys = ON;

CREATE TABLE eway_transports (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    transporter_id TEXT,
    vehicle_number TEXT NOT NULL,
    distance_km INTEGER NOT NULL CHECK (distance_km BETWEEN 1 AND 100000),
    updated_by_user_id TEXT REFERENCES users(id),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (branch_id, invoice_id)
);
