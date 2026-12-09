PRAGMA foreign_keys = ON;

CREATE TABLE gstr9c_inputs (
    branch_id TEXT NOT NULL REFERENCES branches(id),
    financial_year TEXT NOT NULL,
    audited_turnover_paise INTEGER NOT NULL,
    audited_cgst_paise INTEGER NOT NULL,
    audited_sgst_paise INTEGER NOT NULL,
    audited_igst_paise INTEGER NOT NULL,
    audited_itc_cgst_paise INTEGER NOT NULL,
    audited_itc_sgst_paise INTEGER NOT NULL,
    audited_itc_igst_paise INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (branch_id, financial_year)
);
