PRAGMA foreign_keys = ON;

INSERT OR IGNORE INTO roles (id, tenant_id, code, name, created_at)
SELECT lower(hex(randomblob(16))), t.id, 'PHARMACIST', 'Pharmacist', 0 FROM tenants t;

INSERT OR IGNORE INTO roles (id, tenant_id, code, name, created_at)
SELECT lower(hex(randomblob(16))), t.id, 'CASHIER', 'Cashier', 0 FROM tenants t;

INSERT OR IGNORE INTO roles (id, tenant_id, code, name, created_at)
SELECT lower(hex(randomblob(16))), t.id, 'MANAGER', 'Manager', 0 FROM tenants t;
