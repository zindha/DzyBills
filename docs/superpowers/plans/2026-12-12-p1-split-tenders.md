# P1-2 Split Tenders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-12).

**Goal:** One bill can be paid with several tenders (cash/UPI/card/credit) whose sum equals the payable amount, with ledger, daybook, reports, receipts and refunds following the split.

**Architecture:** `invoices.payment_mode` remains the main (first) tender. New `invoice_tenders` table stores every tender (backfilled from existing invoices). `InvoiceDraft.tenders` is optional (empty = legacy single mode). Storage resolves tenders at checkout, hard-validates the exact sum, posts only the credit portion to the customer ledger, and inserts tender rows atomically. Refunds allocate proportionally across tenders with cumulative rounding. Desktop gets a split-tender payment section; bridge accepts optional `tenders[]`; Android split UI deferred.

**Tech Stack:** Rust domain/storage/desktop/bridge/cloud, SQLite migration 0045.

**Spec:** design approved by user 2026-12-12 ("Approve split tenders as designed").

## Global Constraints

- Tender amounts > 0, modes unique, first tender mode == `payment_mode`; resolved sum == post-loyalty payable or the sale rolls back (`TenderMismatch`).
- Zero-payable bills carry no tender rows.
- Existing single-mode payloads/rows keep working via backfill + legacy resolution.
- TDD per task.

---

### Task 1: Domain TenderDraft + InvoiceDraft.tenders

**Files:**
- Modify: `crates/domain/src/billing.rs` (TenderDraft, fields, validate, tests)
- Fix literals: all `InvoiceDraft { .. }` sites (grep-driven)

**Interfaces:**
- Produces: `pub struct TenderDraft { pub mode: PaymentMode, pub amount: Money }`
- `InvoiceDraft.tenders: Vec<TenderDraft>`; validate: each amount > 0 (`InvalidTenderAmount`), modes unique (`DuplicateTender`), first tender mode == payment_mode (`TenderModeMismatch`).

**Steps:**
- [x] Failing tests for the three rules + empty tenders valid.
- [x] Implement; fix all literal sites with `tenders: Vec::new()`; run domain tests + clippy.

### Task 2: Storage tenders (migration, resolve, insert, read)

**Files:**
- Create: `crates/storage/migrations/0045_invoice_tenders.sql`
- Modify: `crates/storage/src/billing.rs` (resolve at checkout, credit limit/ledger on credit portion, insert rows, load tenders into records, `TenderMismatch` error in lib.rs)
- Modify: `crates/storage/src/lib.rs` (error variant, `TenderRecord` re-export)

**Interfaces:**
- Produces: `pub struct TenderRecord { pub mode_code: String, pub amount: Money }`; `InvoiceRecord.tenders: Vec<TenderRecord>`; `CompletedInvoice.invoice.tenders` populated on create + read paths.
- Produces: `pub(crate) fn resolve_tenders(draft, payable) -> Result<Vec<TenderDraft>, StorageError>` and `pub(crate) fn tender_share_cumulative(total_refunded: i64, invoice_total: i64, tender_amount: i64) -> i64`.

**Steps:**
- [x] Failing tests: split sale posts 2 tender rows + main mode = first; mismatch rolls back (stock unchanged, no invoice); credit split posts only credit portion to ledger; credit-limit uses credit portion; full-loyalty zero payable has no tenders; legacy single-mode stores one tender.
- [x] Implement migration (backfill `total_paise > 0`), resolution, inserts, record loading.
- [x] Run storage tests.

### Task 3: Refunds + daybook + payment-split report follow tenders

**Files:**
- Modify: `crates/storage/src/returns.rs` (credit-return ledger = credit share of refund, cumulative)
- Modify: `crates/storage/src/daybook.rs` (cash sales = cash tenders; cash refunds = cash share cumulative)
- Modify: `crates/storage/src/reports.rs` (PaymentSplit from tenders)

**Steps:**
- [x] Failing tests: half-cash/half-card invoice partial return → drawer cash refund is the cash share; second partial return completes the exact cash total; credit-split return reduces udhaar by credit share only; payment split report sums tenders.
- [x] Implement with `tender_share_cumulative`; run storage tests.

### Task 4: Receipt + sync/cloud payload

**Files:**
- Modify: `crates/domain/src/printing.rs` (`Receipt.tenders`, render split lines; fix literals)
- Modify: `crates/storage/src/billing.rs` sync payload (`tenders` array), `crates/cloud/src/materialize.rs` (validate sum when present; tolerate legacy)
- Modify: bridge/desktop receipt builders (`crates/bridge/src/sales.rs`, `apps/desktop/src/main.rs` completed_receipt)

**Steps:**
- [x] Failing tests: domain render shows split lines only when >1 tender; cloud replay accepts split payload, rejects mismatched sum.
- [x] Implement; run domain/cloud/bridge tests.

### Task 5: Desktop split UI + held/repeat restore + bridge API

**Files:**
- Modify: `apps/desktop/ui/main.slint` (split toggle + 4 amount entries + remaining indicator; held draft carries tenders)
- Modify: `apps/desktop/src/main.rs` (complete-bill reads tender fields, credit-tender customer rule, remaining calculator callback, snapshot/resume/repeat restore tenders)
- Modify: `crates/bridge/src/sales.rs` + Android Requests unchanged (optional tenders decode; phone UI deferred)
- Modify: `crates/domain/src/held_bills.rs` (`HeldBillTender { mode_code, amount_paise }`, `tenders` field default empty)

**Steps:**
- [x] Bridge test: split sale via /v1/sales posts tenders; mismatch → 422.
- [x] Implement UI + wiring; desktop check in gate env.

### Task 6: Docs + full gates

- [x] `docs/pos-billing.md`, `docs/mobile-companion.md`, `README.md`, `progress.md`; fmt/check/test/clippy; graphify.
