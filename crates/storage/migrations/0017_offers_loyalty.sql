PRAGMA foreign_keys = ON;

-- Time-bound medicine schemes. A NULL medicine_id applies to every medicine;
-- a specific id limits the scheme to that master. Validity uses ISO dates so
-- lexicographic comparison matches calendar order.
CREATE TABLE offers (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    name TEXT NOT NULL,
    medicine_id TEXT REFERENCES medicines(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('percent', 'buy_get')),
    discount_bp INTEGER NOT NULL DEFAULT 0 CHECK (discount_bp BETWEEN 0 AND 10000),
    buy_units INTEGER NOT NULL DEFAULT 0 CHECK (buy_units BETWEEN 0 AND 1000),
    free_units INTEGER NOT NULL DEFAULT 0 CHECK (free_units BETWEEN 0 AND 1000),
    starts_on TEXT NOT NULL,
    ends_on TEXT NOT NULL,
    is_active INTEGER NOT NULL CHECK (is_active IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK (starts_on <= ends_on),
    CHECK (
        (kind = 'percent' AND discount_bp BETWEEN 1 AND 10000
            AND buy_units = 0 AND free_units = 0)
        OR
        (kind = 'buy_get' AND discount_bp = 0
            AND buy_units BETWEEN 1 AND 1000 AND free_units BETWEEN 1 AND 1000)
    )
);

CREATE INDEX offers_branch_active ON offers (branch_id, is_active, starts_on, ends_on);
CREATE INDEX offers_medicine ON offers (medicine_id);

-- Free scheme units are dispensed from stock but not charged. `units` remains
-- the total dispensed from the batch, so stock arithmetic stays simple; returns
-- use units - free_units as the paid, returnable quantity.
ALTER TABLE invoice_lines ADD COLUMN free_units INTEGER NOT NULL DEFAULT 0
    CHECK (free_units >= 0);
ALTER TABLE invoice_lines ADD COLUMN offer_name TEXT;

ALTER TABLE invoices ADD COLUMN loyalty_points_earned INTEGER NOT NULL DEFAULT 0
    CHECK (loyalty_points_earned >= 0);
ALTER TABLE invoices ADD COLUMN loyalty_points_redeemed INTEGER NOT NULL DEFAULT 0
    CHECK (loyalty_points_redeemed >= 0);
ALTER TABLE invoices ADD COLUMN loyalty_discount_paise INTEGER NOT NULL DEFAULT 0
    CHECK (loyalty_discount_paise >= 0);

-- Signed loyalty movements. Positive rows are earned points; negative rows are
-- redemptions. The balance is derived by summing, never stored.
CREATE TABLE loyalty_entries (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    customer_id TEXT NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
    invoice_id TEXT REFERENCES invoices(id) ON DELETE SET NULL,
    points_delta INTEGER NOT NULL CHECK (points_delta <> 0),
    note TEXT,
    created_at INTEGER NOT NULL
);

CREATE INDEX loyalty_entries_customer_time
    ON loyalty_entries (customer_id, created_at DESC, id DESC);
