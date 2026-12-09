PRAGMA foreign_keys = ON;

ALTER TABLE purchase_bills ADD COLUMN supplier_gstin TEXT;
ALTER TABLE purchase_bill_lines ADD COLUMN gst_rate INTEGER NOT NULL DEFAULT 0
    CHECK (gst_rate IN (0, 5, 12, 18));
ALTER TABLE purchase_bill_lines ADD COLUMN inter_state INTEGER NOT NULL DEFAULT 0
    CHECK (inter_state IN (0, 1));
ALTER TABLE purchase_bill_lines ADD COLUMN taxable_paise INTEGER NOT NULL DEFAULT 0
    CHECK (taxable_paise >= 0);
ALTER TABLE purchase_bill_lines ADD COLUMN cgst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (cgst_paise >= 0);
ALTER TABLE purchase_bill_lines ADD COLUMN sgst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (sgst_paise >= 0);
ALTER TABLE purchase_bill_lines ADD COLUMN igst_paise INTEGER NOT NULL DEFAULT 0
    CHECK (igst_paise >= 0);

UPDATE purchase_bills
SET supplier_gstin = (SELECT s.gstin FROM suppliers s WHERE s.id = purchase_bills.supplier_id);

-- Existing bills had no GST capture; their line total is treated as taxable.
UPDATE purchase_bill_lines SET taxable_paise = line_total_paise;
