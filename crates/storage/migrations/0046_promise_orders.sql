-- Promise orders: customer demand recorded when a medicine cannot be
-- supplied today. A promise reserves no stock; it is fulfilled by hand
-- when the medicine (or an accepted substitute) becomes available.
CREATE TABLE promise_orders (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    medicine_id TEXT REFERENCES medicines(id) ON DELETE SET NULL,
    medicine_name TEXT NOT NULL,
    quantity INTEGER NOT NULL CHECK (quantity BETWEEN 1 AND 9999),
    customer_id TEXT REFERENCES customers(id) ON DELETE SET NULL,
    customer_name TEXT,
    customer_phone TEXT,
    substitute_medicine_id TEXT REFERENCES medicines(id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'fulfilled', 'cancelled')),
    notes TEXT,
    fulfilled_invoice_number TEXT,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    fulfilled_at INTEGER
);

CREATE INDEX promise_orders_branch_status_time
    ON promise_orders (branch_id, status, created_at DESC, id DESC);
