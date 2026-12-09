PRAGMA foreign_keys = ON;

ALTER TABLE cloud_invoices ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE cloud_invoice_items ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE cloud_customer_returns ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
