# P1-8 Phase A Master-Data Replication Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-14).

**Goal:** Medicine, customer, supplier and doctor masters replicate through the cloud sync with their original IDs, so a second terminal of the same branch resolves the same masters locally.

**Architecture:** Storage master create/update transactions enqueue full-snapshot sync events (`medicine/create`, `customer/create|update`, `supplier/create`, `doctor/create|update`). The cloud validates snapshots with domain draft rules and stores them in `cloud_medicines`(+barcodes)/`cloud_customers`/`cloud_suppliers`/`cloud_doctors`. Pull applies descriptive masters into live tables by ID (insert-or-update; skipped when the origin branch is unknown locally), never touching stock, batches or ledgers.

**Tech Stack:** Rust storage/cloud, SQLite migrations (cloud 0006, storage none — live tables exist).

**Spec:** design approved by user 2026-12-14 ("Approve Phase A masters"). Phase B (batches + live financials) is a follow-up slice.

## Global Constraints

- Masters apply descriptive fields only; local stock/batches/ledgers are never overwritten by master events.
- Events carry the origin tenant/branch in the envelope; apply only when that branch exists locally.
- Idempotent by entity ID + event id (existing applied-ledger + conflict machinery unchanged).
- TDD per task.

---

### Task 1: Medicine replication (emit → cloud → apply)

**Files:**
- Modify: `crates/storage/src/inventory.rs` (enqueue on create; location/PTR update events if a simple update path exists)
- Create: `crates/cloud/migrations/0006_cloud_masters.sql` (medicines+barcodes tables; customers/suppliers/doctors added in later tasks' migrations or same file split per task)
- Modify: `crates/cloud/src/materialize.rs` (validate + insert medicine)
- Modify: `crates/storage/src/sync.rs` (apply medicine master)
- Tests: cloud store + storage sync apply

**Steps:**
- [x] Failing tests: cloud push validates/materializes medicine+barcodes, invalid GST rejected; local apply creates then updates descriptive fields by ID, second terminal branch-missing skip; barcode owned by another local medicine is not stolen.
- [x] Implement emit (in create tx), cloud tables/validation/insert, local apply; run cloud+storage tests.

### Task 2: Customer + supplier replication

**Files:**
- Modify: `crates/storage/src/customers.rs`, `crates/storage/src/purchasing.rs` (emit on create/update)
- Modify: `crates/cloud/migrations/0006_cloud_masters.sql`, `crates/cloud/src/materialize.rs`, `crates/storage/src/sync.rs`

**Steps:**
- [x] Failing tests: cloud materializes customer/supplier; local apply insert→update rename; invalid phone/GSTIN rejected at cloud.
- [x] Implement; run tests.

### Task 3: Doctor replication

**Files:**
- Modify: `crates/storage/src/doctors.rs`, cloud migration/materialize, storage sync apply (same pattern)

**Steps:**
- [x] Failing tests + implement commission snapshot replication.

### Task 4: Two-client integration + docs + gates

- [x] Extend `crates/storage/tests/remote.rs`: create masters on client A → push → client B pull → live masters with same IDs on B; update on A → push → B updated.
- [x] `docs/remote-sync.md`, `progress.md`; full gates; graphify.
