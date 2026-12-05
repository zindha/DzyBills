PRAGMA foreign_keys = ON;

-- Phone-originated bills are keyed by the device-generated client sale id. The
-- row is reserved before invoice creation and marked posted only after the
-- invoice commits, so a lost response cannot silently create a second bill.
CREATE TABLE mobile_sales (
    client_sale_id TEXT NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    device_id TEXT NOT NULL REFERENCES mobile_devices(id),
    request_hash TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'posted')),
    invoice_id TEXT REFERENCES invoices(id),
    invoice_number TEXT,
    response_json TEXT CHECK (response_json IS NULL OR json_valid(response_json)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (tenant_id, branch_id, terminal_id, device_id, client_sale_id),
    CHECK (
        (status = 'pending' AND invoice_id IS NULL
            AND invoice_number IS NULL AND response_json IS NULL)
        OR
        (status = 'posted' AND invoice_id IS NOT NULL
            AND invoice_number IS NOT NULL AND response_json IS NOT NULL)
    )
);

CREATE INDEX mobile_sales_invoice ON mobile_sales(invoice_id);
