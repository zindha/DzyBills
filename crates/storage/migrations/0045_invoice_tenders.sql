-- Split tenders: each invoice's payments are stored per mode so cash,
-- UPI, card and credit portions can be totalled independently. Existing
-- invoices backfill a single tender from their payment_mode/total.
CREATE TABLE invoice_tenders (
    id TEXT PRIMARY KEY NOT NULL,
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    mode TEXT NOT NULL CHECK (mode IN ('cash', 'upi', 'card', 'credit')),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX invoice_tenders_invoice_position
    ON invoice_tenders (invoice_id, position);

INSERT INTO invoice_tenders
    (id, invoice_id, branch_id, mode, amount_paise, position, created_at)
SELECT hex(randomblob(16)), id, branch_id, payment_mode, total_paise, 0, created_at
FROM invoices
WHERE total_paise > 0;
