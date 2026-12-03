-- Global reference products; tenant medicines and their edits remain separate.
CREATE TABLE medicine_catalog (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    normalized_name TEXT NOT NULL,
    mrp_paise INTEGER NOT NULL CHECK (mrp_paise > 0),
    manufacturer TEXT NOT NULL,
    pack TEXT NOT NULL,
    composition TEXT NOT NULL,
    catalog_version INTEGER NOT NULL CHECK (catalog_version > 0),
    UNIQUE (name, pack, catalog_version)
);

CREATE INDEX medicine_catalog_normalized_name
    ON medicine_catalog (normalized_name COLLATE NOCASE);
CREATE INDEX medicine_catalog_composition
    ON medicine_catalog (composition COLLATE NOCASE);
