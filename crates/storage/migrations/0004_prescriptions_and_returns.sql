PRAGMA foreign_keys = ON;

CREATE TABLE stock_movements_new (
    id TEXT PRIMARY KEY NOT NULL,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    batch_id TEXT REFERENCES batches(id),
    kind TEXT NOT NULL CHECK (
        kind IN (
            'opening',
            'purchase',
            'sale',
            'purchase_return',
            'customer_return',
            'adjustment_increase',
            'adjustment_decrease',
            'expiry_write_off'
        )
    ),
    units_delta INTEGER NOT NULL CHECK (units_delta <> 0),
    units_after INTEGER NOT NULL CHECK (units_after >= 0),
    reference TEXT,
    actor_user_id TEXT REFERENCES users(id),
    occurred_at INTEGER NOT NULL
);

INSERT INTO stock_movements_new
    (id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
     reference, actor_user_id, occurred_at)
SELECT id, branch_id, medicine_id, batch_id, kind, units_delta, units_after,
       reference, actor_user_id, occurred_at
FROM stock_movements;

DROP TABLE stock_movements;

ALTER TABLE stock_movements_new RENAME TO stock_movements;

CREATE INDEX stock_movements_medicine ON stock_movements (medicine_id, occurred_at);

CREATE TABLE prescriptions (
    id TEXT PRIMARY KEY NOT NULL,
    branch_id TEXT NOT NULL REFERENCES branches(id),
    invoice_id TEXT NOT NULL REFERENCES invoices(id),
    patient_name TEXT NOT NULL,
    patient_address TEXT,
    patient_phone TEXT,
    prescriber_name TEXT NOT NULL,
    prescriber_registration_number TEXT,
    prescription_number TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (invoice_id)
);

CREATE INDEX prescriptions_branch_created ON prescriptions (branch_id, created_at);

CREATE TABLE prescription_items (
    id TEXT PRIMARY KEY NOT NULL,
    prescription_id TEXT NOT NULL REFERENCES prescriptions(id) ON DELETE CASCADE,
    medicine_id TEXT NOT NULL REFERENCES medicines(id),
    medicine_name TEXT NOT NULL,
    schedule TEXT NOT NULL CHECK (schedule IN ('h', 'h1', 'x')),
    batch_number TEXT NOT NULL,
    units INTEGER NOT NULL CHECK (units > 0)
);

CREATE INDEX prescription_items_prescription ON prescription_items (prescription_id);
