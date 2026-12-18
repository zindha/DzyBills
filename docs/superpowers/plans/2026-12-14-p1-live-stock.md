# P1-9 Phase B1 Live Stock-In Replication Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-14).

**Goal:** Batches replicate, and pulled purchase bills / standalone stock receipts / supplier returns apply their stock effects live on the receiving terminal.

**Architecture:** `upsert_received_batch` emits `batch/upsert` (master fields + cumulative received) in-transaction; standalone `receive_stock` emits `stock_receipt/create`. Cloud validates and stores batches (`cloud_batches` migration 0007); stock receipts stay envelope-only. Pull applies batch masters (on-hand untouched), then purchase/stock-receipt lines increment batch on-hand + received with movements (guarded by actual bill insert), and supplier returns set absolute on-hand from the payload snapshot. Invoice numbering policy and invoice/return/audit live apply remain Phase B2.

**Tech Stack:** Rust storage/cloud, SQLite migrations.

**Spec:** design approved by user 2026-12-14 ("Approve B1 stock-in replication").

## Global Constraints

- Stock effects apply exactly once per bill/receipt (guarded by live-row insertion), inside the existing applied-ledger transaction.
- Batch master apply never changes `units_on_hand`; only financial events do.
- Cross-terminal stock is last-applier-wins by cloud cursor order; documented, not transactional across terminals.

---

### Task 1: Batch + stock-receipt events (emit, cloud, apply masters)

**Files:**
- Modify: `crates/storage/src/inventory.rs` (emit in `upsert_received_batch` + `receive_stock`)
- Create: `crates/cloud/migrations/0007_cloud_batches.sql`
- Modify: `crates/cloud/src/materialize.rs` (validate/store batch; stock_receipt validate, envelope-only)
- Modify: `crates/storage/src/sync.rs` (apply batch master)

**Steps:**
- [x] Failing tests: receive_stock emits batch+receipt events pending; cloud stores batch, rejects bad expiry; local apply creates batch with on_hand 0, top-up update adopts cost/mrp and cumulative received without touching on-hand.
- [x] Implement; run storage/cloud tests.

### Task 2: Live purchase / receipt / supplier-return apply

**Files:**
- Modify: `crates/storage/src/sync.rs` (apply_purchase_bill_live, apply_stock_receipt_live, apply_supplier_return_live + dispatch)

**Steps:**
- [x] Failing tests: pulled purchase bill inserts bill+lines, increments batch on-hand/received and writes movement, idempotent on re-apply (AlreadyApplied); stock receipt increments; supplier return sets absolute on-hand; missing batch in purchase line is created from line data.
- [x] Implement with insert-guard for stock effects; run storage tests.

### Task 3: Docs + gates

- [x] `docs/remote-sync.md`, `progress.md`; full gates (split core/desktop); graphify.
