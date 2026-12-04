PRAGMA foreign_keys = ON;

-- Customer master per branch. A credit (udhaar) account is implicit: any
-- customer may carry an outstanding balance created by `credit` invoices and
-- reduced by payments. There is no separate account table to keep the schema
-- flat and the queries single-pass.
CREATE TABLE customers (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    name TEXT NOT NULL,
    phone TEXT NOT NULL CHECK (phone = '' OR phone GLOB '[6-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]'),
    address TEXT,
    gstin TEXT,
    is_active INTEGER NOT NULL CHECK (is_active IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (branch_id, phone)
);

CREATE INDEX customers_branch_name ON customers (branch_id, name);

-- One row per credit purchase or payment on a customer account. `kind`
-- discriminates the direction: a purchase adds to the outstanding, a payment
-- reduces it. The running balance is not stored; it is derived by summing the
-- signed amounts so partial statements stay consistent under back-dated edits.
CREATE TABLE customer_ledger_entries (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    customer_id TEXT NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('credit_purchase', 'payment')),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    invoice_id TEXT REFERENCES invoices(id) ON DELETE SET NULL,
    note TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    CHECK ((kind = 'credit_purchase') = (invoice_id IS NOT NULL))
);

CREATE INDEX customer_ledger_entries_customer_time
    ON customer_ledger_entries (customer_id, created_at, id);

-- The credit invoice total at the moment it was posted. Keeping it on the
-- invoice avoids recomputing the total from lines when the ledger writer runs.
ALTER TABLE invoices ADD COLUMN customer_id TEXT REFERENCES customers(id) ON DELETE SET NULL;

CREATE INDEX invoices_branch_customer ON invoices (branch_id, customer_id);
