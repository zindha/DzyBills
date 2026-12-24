ALTER TABLE users ADD COLUMN credential_revision INTEGER NOT NULL DEFAULT 0
    CHECK (credential_revision >= 0);

CREATE TABLE recovery_pending (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    protected_secret BLOB NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE recovery_factors (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    protected_secret BLOB NOT NULL,
    last_step INTEGER NOT NULL CHECK (last_step >= 0)
);

CREATE TABLE recovery_backup_codes (
    user_id TEXT NOT NULL REFERENCES recovery_factors(user_id) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    code_hash TEXT NOT NULL,
    PRIMARY KEY (user_id, slot)
);

-- One installation per database. Keep the global bucket independent of branch changes.
CREATE TABLE recovery_attempts (
    scope TEXT PRIMARY KEY NOT NULL,
    failures INTEGER NOT NULL CHECK (failures > 0),
    last_failure INTEGER NOT NULL
);

-- Includes existing administrator password changes. Support requests must bind
-- the revision read at export and check it again inside the apply transaction.
CREATE TRIGGER recovery_credentials_changed
AFTER UPDATE OF password_hash, is_active ON users
WHEN OLD.password_hash <> NEW.password_hash OR OLD.is_active <> NEW.is_active
BEGIN
    UPDATE users SET credential_revision = OLD.credential_revision + 1 WHERE id = NEW.id;
    DELETE FROM recovery_pending WHERE user_id = NEW.id;
END;
