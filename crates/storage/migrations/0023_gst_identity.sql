PRAGMA foreign_keys = ON;

-- Snapshot the recipient and place of supply on the tax invoice so later
-- customer edits cannot rewrite historical statutory returns.
ALTER TABLE invoices ADD COLUMN customer_gstin TEXT;
ALTER TABLE invoices ADD COLUMN place_of_supply TEXT NOT NULL DEFAULT '33';

UPDATE invoices
SET customer_gstin = (
    SELECT c.gstin FROM customers c WHERE c.id = invoices.customer_id
)
WHERE customer_id IS NOT NULL;

UPDATE invoices
SET place_of_supply = COALESCE(
    substr((SELECT b.gstin FROM branches b WHERE b.id = invoices.branch_id), 1, 2),
    '33'
);
