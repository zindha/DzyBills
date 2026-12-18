-- GST supply classification (exports / SEZ) and bill-to/ship-to invoice snapshots.

ALTER TABLE invoices ADD COLUMN supply_type TEXT NOT NULL DEFAULT 'regular';
ALTER TABLE invoices ADD COLUMN ship_to_gstin TEXT;
ALTER TABLE invoices ADD COLUMN ship_to_name TEXT;
ALTER TABLE invoices ADD COLUMN ship_to_address TEXT;
ALTER TABLE invoices ADD COLUMN ship_to_state TEXT;
