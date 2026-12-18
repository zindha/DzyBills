-- GSTR-2B statement archive and the manual ITC reversal register.

CREATE TABLE gstr2b_statements (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    period TEXT NOT NULL,
    source TEXT NOT NULL,
    gstin TEXT,
    file_name TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    imported_by_user_id TEXT REFERENCES users(id),
    imported_at INTEGER NOT NULL,
    document_count INTEGER NOT NULL,
    taxable_paise INTEGER NOT NULL,
    cgst_paise INTEGER NOT NULL,
    sgst_paise INTEGER NOT NULL,
    igst_paise INTEGER NOT NULL,
    UNIQUE (branch_id, period, sha256)
);

CREATE INDEX gstr2b_statements_branch_period
    ON gstr2b_statements (branch_id, period, imported_at);

CREATE TABLE gstr2b_documents (
    id TEXT PRIMARY KEY NOT NULL,
    statement_id TEXT NOT NULL REFERENCES gstr2b_statements(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('invoice', 'amendment', 'credit_note', 'debit_note')),
    supplier_gstin TEXT NOT NULL,
    supplier_name TEXT NOT NULL,
    invoice_number TEXT NOT NULL,
    invoice_date TEXT NOT NULL,
    invoice_value_paise INTEGER NOT NULL,
    taxable_paise INTEGER NOT NULL,
    cgst_paise INTEGER NOT NULL,
    sgst_paise INTEGER NOT NULL,
    igst_paise INTEGER NOT NULL,
    cess_paise INTEGER NOT NULL,
    itc_available INTEGER NOT NULL CHECK (itc_available IN (0, 1)),
    reverse_charge INTEGER NOT NULL CHECK (reverse_charge IN (0, 1)),
    reason TEXT NOT NULL
);

CREATE INDEX gstr2b_documents_statement
    ON gstr2b_documents (statement_id, seq);

CREATE TABLE itc_reversals (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    period TEXT NOT NULL,
    source_document_id TEXT REFERENCES gstr2b_documents(id) ON DELETE SET NULL,
    document_label TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (
        reason IN ('rule37', 'rule42', 'rule43', 'ineligible', 'other')
    ),
    note TEXT,
    cgst_paise INTEGER NOT NULL CHECK (cgst_paise >= 0),
    sgst_paise INTEGER NOT NULL CHECK (sgst_paise >= 0),
    igst_paise INTEGER NOT NULL CHECK (igst_paise >= 0),
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    CHECK (cgst_paise + sgst_paise + igst_paise > 0)
);

CREATE INDEX itc_reversals_branch_period
    ON itc_reversals (branch_id, period, created_at);
