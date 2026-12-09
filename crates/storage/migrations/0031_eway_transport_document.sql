PRAGMA foreign_keys = ON;

ALTER TABLE eway_transports ADD COLUMN transport_document_number TEXT;
ALTER TABLE eway_transports ADD COLUMN transport_document_date TEXT;
