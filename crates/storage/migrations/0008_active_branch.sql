PRAGMA foreign_keys = ON;

CREATE TABLE app_settings (
    setting_key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
