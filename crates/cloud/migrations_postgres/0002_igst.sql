ALTER TABLE cloud_invoices ADD COLUMN IF NOT EXISTS igst_paise BIGINT NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE cloud_invoice_items ADD COLUMN IF NOT EXISTS igst_paise BIGINT NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE cloud_customer_returns ADD COLUMN IF NOT EXISTS igst_paise BIGINT NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
