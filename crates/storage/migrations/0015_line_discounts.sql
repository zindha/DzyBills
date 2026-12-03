PRAGMA foreign_keys = ON;

ALTER TABLE invoices ADD COLUMN discount_bp INTEGER NOT NULL DEFAULT 0
    CHECK (discount_bp BETWEEN 0 AND 10000);
ALTER TABLE invoices ADD COLUMN discount_paise INTEGER NOT NULL DEFAULT 0
    CHECK (discount_paise >= 0);

ALTER TABLE invoice_lines ADD COLUMN discount_bp INTEGER NOT NULL DEFAULT 0
    CHECK (discount_bp BETWEEN 0 AND 10000);
ALTER TABLE invoice_lines ADD COLUMN discount_paise INTEGER NOT NULL DEFAULT 0
    CHECK (discount_paise >= 0);
