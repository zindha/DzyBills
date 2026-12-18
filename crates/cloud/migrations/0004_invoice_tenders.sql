CREATE TABLE cloud_invoice_tenders (
    tenant_id TEXT NOT NULL,
    invoice_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('cash', 'upi', 'card', 'credit')),
    amount_paise INTEGER NOT NULL CHECK (amount_paise > 0),
    PRIMARY KEY (tenant_id, invoice_id, position),
    FOREIGN KEY (tenant_id, invoice_id) REFERENCES cloud_invoices(tenant_id, id)
);

CREATE INDEX cloud_invoice_tenders_invoice
    ON cloud_invoice_tenders (tenant_id, invoice_id);
