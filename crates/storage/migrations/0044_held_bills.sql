-- Durable counter drafts: a held bill keeps its cart snapshot so the
-- cashier can resume it after a restart. Payload is domain JSON; stock is
-- re-quoted on resume and never reserved while held.
CREATE TABLE held_bills (
    id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    branch_id TEXT NOT NULL REFERENCES branches(id),
    label TEXT NOT NULL DEFAULT '',
    payload TEXT NOT NULL,
    created_by_user_id TEXT REFERENCES users(id),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX held_bills_branch_time ON held_bills (branch_id, created_at DESC, id DESC);
