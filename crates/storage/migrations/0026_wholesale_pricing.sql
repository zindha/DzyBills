PRAGMA foreign_keys = ON;

ALTER TABLE medicines ADD COLUMN ptr_per_unit_paise INTEGER
    CHECK (ptr_per_unit_paise IS NULL OR ptr_per_unit_paise >= 0);
ALTER TABLE invoice_lines ADD COLUMN price_source TEXT NOT NULL DEFAULT 'mrp'
    CHECK (price_source IN ('mrp', 'ptr'));
ALTER TABLE customers ADD COLUMN minimum_order_paise INTEGER
    CHECK (minimum_order_paise IS NULL OR minimum_order_paise >= 0);
