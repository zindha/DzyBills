PRAGMA foreign_keys = ON;

CREATE TABLE doctors (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    name TEXT NOT NULL,
    registration_number TEXT NOT NULL DEFAULT '',
    specialty TEXT NOT NULL DEFAULT '',
    phone TEXT NOT NULL DEFAULT '',
    commission_bp INTEGER NOT NULL DEFAULT 0 CHECK (commission_bp BETWEEN 0 AND 5000),
    is_active INTEGER NOT NULL CHECK (is_active IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX doctors_branch_name ON doctors (branch_id, name);
CREATE UNIQUE INDEX doctors_branch_registration
    ON doctors (branch_id, registration_number)
    WHERE registration_number <> '';

ALTER TABLE invoices ADD COLUMN doctor_id TEXT REFERENCES doctors(id) ON DELETE SET NULL;
CREATE INDEX invoices_branch_doctor ON invoices (branch_id, doctor_id, created_at);

-- Signed commission movements. Invoice rows add commission; return rows reverse
-- it on the returned taxable value using the rate snapshotted on the invoice.
CREATE TABLE doctor_commission_entries (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    doctor_id TEXT NOT NULL REFERENCES doctors(id),
    source_type TEXT NOT NULL CHECK (source_type IN ('invoice', 'return')),
    source_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    sales_return_id TEXT REFERENCES sales_returns(id) ON DELETE CASCADE,
    basis_paise INTEGER NOT NULL CHECK (basis_paise >= 0),
    rate_bp INTEGER NOT NULL CHECK (rate_bp BETWEEN 0 AND 5000),
    amount_paise INTEGER NOT NULL CHECK (amount_paise <> 0),
    created_at INTEGER NOT NULL,
    UNIQUE (branch_id, source_type, source_id)
);

CREATE INDEX doctor_commission_doctor_time
    ON doctor_commission_entries (doctor_id, created_at);
CREATE INDEX doctor_commission_invoice
    ON doctor_commission_entries (invoice_id);

CREATE TABLE doctor_payouts (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    doctor_id TEXT NOT NULL REFERENCES doctors(id),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    mode TEXT NOT NULL CHECK (mode IN ('cash', 'bank', 'upi')),
    reference TEXT,
    note TEXT,
    paid_on TEXT NOT NULL,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL
);

CREATE INDEX doctor_payouts_doctor_time ON doctor_payouts (doctor_id, created_at);
