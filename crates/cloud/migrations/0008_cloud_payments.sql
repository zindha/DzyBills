CREATE TABLE cloud_customer_payments (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    customer_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('payment', 'opening')),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    note TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_customer_payments_customer
    ON cloud_customer_payments (tenant_id, branch_id, customer_id);

CREATE TABLE cloud_supplier_payments (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    supplier_id TEXT NOT NULL,
    purchase_order_id TEXT,
    po_number TEXT,
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    mode TEXT NOT NULL,
    reference TEXT,
    paid_on TEXT NOT NULL,
    notes TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_supplier_payments_supplier
    ON cloud_supplier_payments (tenant_id, branch_id, supplier_id);

CREATE TABLE cloud_doctor_payouts (
    tenant_id TEXT NOT NULL,
    id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    terminal_id TEXT NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    doctor_id TEXT NOT NULL,
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    mode TEXT NOT NULL,
    reference TEXT,
    note TEXT,
    paid_on TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, id)
);

CREATE INDEX cloud_doctor_payouts_doctor
    ON cloud_doctor_payouts (tenant_id, branch_id, doctor_id);
