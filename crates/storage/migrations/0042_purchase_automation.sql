PRAGMA foreign_keys = ON;

-- Supplier scheme/bonus quantity: received in stock but not payable.
ALTER TABLE purchase_bill_lines ADD COLUMN free_units INTEGER NOT NULL DEFAULT 0
    CHECK (free_units >= 0 AND free_units <= units);

-- OCR evidence now distinguishes the printed quantity basis (billed packs),
-- the printed pack size and a supplier discount. These remain suggestions;
-- the desktop review confirms the actual dispensing units and net cost.
ALTER TABLE mobile_bill_draft_lines ADD COLUMN free_units INTEGER
    CHECK (free_units IS NULL OR free_units BETWEEN 0 AND 9999);
ALTER TABLE mobile_bill_draft_lines ADD COLUMN discount_bp INTEGER
    CHECK (discount_bp IS NULL OR discount_bp BETWEEN 0 AND 10000);
ALTER TABLE mobile_bill_draft_lines ADD COLUMN pack_units INTEGER
    CHECK (pack_units IS NULL OR pack_units BETWEEN 1 AND 9999);
ALTER TABLE mobile_bill_draft_lines ADD COLUMN qty_basis TEXT
    CHECK (qty_basis IS NULL OR qty_basis IN ('unit', 'strip', 'box'));
ALTER TABLE mobile_bill_draft_lines ADD COLUMN gst_rate_percent INTEGER
    CHECK (gst_rate_percent IS NULL OR gst_rate_percent IN (0, 5, 12, 18));
ALTER TABLE mobile_bill_draft_lines ADD COLUMN tax_basis TEXT
    CHECK (tax_basis IS NULL OR tax_basis IN ('intra', 'inter'));

-- Stable identity generated once per phone draft, reused when a failed upload
-- is retried so the desktop can return the original upload instead of storing
-- duplicate evidence.
ALTER TABLE mobile_bill_uploads ADD COLUMN client_upload_id TEXT;
CREATE UNIQUE INDEX mobile_upload_client_identity
    ON mobile_bill_uploads(device_id, client_upload_id)
    WHERE client_upload_id IS NOT NULL;

-- Durable confirmed post identity, so a restart can retry only the status
-- acknowledgement and never needs to post the purchase again.
ALTER TABLE mobile_bill_uploads ADD COLUMN posted_bill_id TEXT;
ALTER TABLE mobile_bill_uploads ADD COLUMN posted_invoice_number TEXT;

-- Operator corrections for one pending upload and terminal. This is working
-- state, not business data: it never posts stock and is discarded with the
-- upload. One row per upload keeps reopening deterministic.
CREATE TABLE mobile_bill_reviews (
    upload_id TEXT PRIMARY KEY NOT NULL REFERENCES mobile_bill_uploads(id) ON DELETE CASCADE,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    terminal_id TEXT NOT NULL REFERENCES terminals(id),
    header_json TEXT NOT NULL CHECK (json_valid(header_json)),
    lines_json TEXT NOT NULL CHECK (json_valid(lines_json)),
    reviewed_by TEXT,
    updated_at INTEGER NOT NULL
);
CREATE INDEX mobile_reviews_scope ON mobile_bill_reviews(tenant_id, branch_id, terminal_id, updated_at);
