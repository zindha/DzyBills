PRAGMA foreign_keys = ON;

ALTER TABLE invoices ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE invoice_lines ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE sales_returns ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
ALTER TABLE sales_return_lines ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);
