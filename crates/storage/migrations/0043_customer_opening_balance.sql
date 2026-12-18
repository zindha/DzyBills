PRAGMA foreign_keys = OFF;

-- Migration for shops moving from Localwell/ShopAid: an opening balance is a
-- positive credit carried into this ledger, with no invoice reference.
CREATE TABLE customer_ledger_entries_new (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    customer_id TEXT NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('credit_purchase', 'payment', 'credit_return', 'opening')),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    invoice_id TEXT REFERENCES invoices(id) ON DELETE SET NULL,
    note TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    CHECK ((kind = 'credit_purchase') = (invoice_id IS NOT NULL))
);

INSERT INTO customer_ledger_entries_new
    (id, tenant_id, branch_id, customer_id, kind, amount_paise, invoice_id, note,
     created_by_user_id, created_at)
SELECT id, tenant_id, branch_id, customer_id, kind, amount_paise, invoice_id, note,
       created_by_user_id, created_at
FROM customer_ledger_entries;

DROP TABLE customer_ledger_entries;
ALTER TABLE customer_ledger_entries_new RENAME TO customer_ledger_entries;
CREATE INDEX customer_ledger_entries_customer_time
    ON customer_ledger_entries (customer_id, created_at, id);

PRAGMA foreign_keys = ON;
