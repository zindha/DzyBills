PRAGMA foreign_keys = ON;

-- The statutory invoice day is the local business date, not a UTC timestamp.
ALTER TABLE invoices ADD COLUMN invoice_date TEXT;
UPDATE invoices
SET invoice_date = date(created_at, 'unixepoch', '+5 hours', '+30 minutes');
