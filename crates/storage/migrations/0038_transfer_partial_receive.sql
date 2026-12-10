PRAGMA foreign_keys = ON;

-- Partial receipt progress per transfer line. The header remains in_transit
-- until every line is fully received.
ALTER TABLE stock_transfer_lines ADD COLUMN received_units INTEGER NOT NULL DEFAULT 0
    CHECK (received_units >= 0);
