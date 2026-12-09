PRAGMA foreign_keys = ON;

ALTER TABLE purchase_bills ADD COLUMN tax_paise INTEGER NOT NULL DEFAULT 0
    CHECK (tax_paise >= 0);
ALTER TABLE purchase_bills ADD COLUMN grand_total_paise INTEGER NOT NULL DEFAULT 0
    CHECK (grand_total_paise >= 0);

UPDATE purchase_bills SET grand_total_paise = total_paise WHERE grand_total_paise = 0;
