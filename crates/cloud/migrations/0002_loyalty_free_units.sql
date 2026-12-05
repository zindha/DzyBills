PRAGMA foreign_keys = ON;

ALTER TABLE cloud_invoices ADD COLUMN loyalty_points_earned INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cloud_invoices ADD COLUMN loyalty_points_redeemed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cloud_invoices ADD COLUMN loyalty_discount_paise INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cloud_invoice_items ADD COLUMN free_units INTEGER NOT NULL DEFAULT 0;
