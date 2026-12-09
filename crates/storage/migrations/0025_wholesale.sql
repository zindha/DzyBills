PRAGMA foreign_keys = ON;

ALTER TABLE customers ADD COLUMN account_type TEXT NOT NULL DEFAULT 'retail'
    CHECK (account_type IN ('retail', 'wholesale'));
ALTER TABLE customers ADD COLUMN trade_discount_bp INTEGER NOT NULL DEFAULT 0
    CHECK (trade_discount_bp BETWEEN 0 AND 5000);
ALTER TABLE customers ADD COLUMN credit_limit_paise INTEGER
    CHECK (credit_limit_paise IS NULL OR credit_limit_paise >= 0);

ALTER TABLE invoices ADD COLUMN channel TEXT NOT NULL DEFAULT 'retail'
    CHECK (channel IN ('retail', 'wholesale'));
ALTER TABLE invoices ADD COLUMN trade_discount_bp INTEGER NOT NULL DEFAULT 0
    CHECK (trade_discount_bp BETWEEN 0 AND 5000);
