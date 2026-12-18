# P1-7 Cloud Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-14).

**Goal:** Production-harden the reference cloud sync: encrypted device secrets at rest, purchase-bill projection + bootstrap mirrors, conflict resolution actions, and scheduled auto-sync — without changing topology (SQLite cloud, manual-identity provisioning remain).

**Architecture:** (1) Remote-sync settings secrets are DPAPI-protected at rest (legacy plaintext migrates on next save; non-Windows keeps a prefixed plaintext fallback). (2) Cloud materializes purchase bills; desktop pull writes read-only bootstrap mirrors for returns/purchases/audits. (3) Sync screen lists conflicts with resolve actions. (4) Startup + periodic auto push/pull through the existing remote worker.

**Tech Stack:** Rust storage/cloud/desktop, SQLite migrations, Windows DPAPI (cfg windows).

**Spec:** design approved by user 2026-12-14 ("Approve hardening slice").

## Global Constraints

- No live-table materialization on pull (bootstrap mirrors stay read-only).
- Secret handling must keep working for existing stored plaintext settings.
- TDD per task; gates in the single-job environment.

---

### Task 1: DPAPI device secrets at rest

**Files:**
- Modify: `crates/storage/src/remote_settings.rs` (encrypt on save, decrypt on load)
- Create: `crates/storage/src/secret_store.rs` (DPAPI protect/unprotect, cfg windows; prefixed fallback elsewhere)

**Interfaces:**
- Stored secret string form: `dpapi:v1:<base64>` (Windows) or legacy plaintext when read.
- `remote_sync_settings()` returns plaintext (unchanged API for worker/UI).

**Steps:**
- [x] Failing tests: save→load round-trip; raw stored JSON does not contain the secret; legacy plaintext value loads and is re-encrypted on save; clear-secret behaviour preserved.
- [x] Implement secret_store (CryptProtectData/CryptUnprotectData mirroring backup_crypto patterns, LocalFree cleanup) + settings wiring; run storage tests/clippy.

### Task 2: Purchase-bill cloud projection + bootstrap mirrors

**Files:**
- Create: `crates/cloud/migrations/0005_purchase_bills.sql`
- Modify: `crates/cloud/src/materialize.rs` (purchase_bill insert + lines)
- Create: `crates/storage/migrations/0047_bootstrap_mirrors.sql`
- Modify: `crates/storage/src/sync.rs` (apply branches for customer_return/purchase_bill/stock_audit)

**Interfaces:**
- Cloud: `cloud_purchase_bills` + `cloud_purchase_bill_lines` projected from the validated payload.
- Local: `bootstrap_purchase_bills/lines`, `bootstrap_customer_returns`, `bootstrap_stock_audits` (+lines) keyed by cloud event_id, INSERT OR IGNORE.

**Steps:**
- [x] Failing tests: cloud push of purchase bill materializes header+lines with exact amounts; pull of return/purchase/audit events writes mirrors idempotently (re-pull no duplicates).
- [x] Implement; run cloud + storage tests.

### Task 3: Conflict visibility + resolution actions

**Files:**
- Modify: `crates/storage/src/sync.rs` (list/resolve API if missing)
- Modify: `apps/desktop/src/main.rs` + `ui/main.slint` (Sync screen conflict list + resolve buttons)

**Steps:**
- [x] Storage tests for resolve transitions (keep-local / keep-remote / discard per existing SyncConflictResolution semantics).
- [x] Wire desktop list + actions; build desktop.

### Task 4: Scheduled auto-sync

**Files:**
- Modify: `apps/desktop/src/remote_ui.rs` (startup sync after login when configured; periodic timer while open, busy-guarded)

**Steps:**
- [x] Startup + interval triggers reuse existing worker actions; manual actions unchanged.
- [x] Build + desktop tests.

### Task 5: Docs + gates

- [x] `docs/remote-sync.md`, `README.md`, `progress.md`; full gates; graphify.
