PRAGMA foreign_keys = ON;

-- Transfers completed before partial receipt was introduced have no per-line
-- progress. Mark every line as fully received so history does not show
-- "0 received / full remaining".
UPDATE stock_transfer_lines
SET received_units = units
WHERE stock_transfer_id IN (
    SELECT id FROM stock_transfers WHERE status = 'received'
);
