# P1-1 Persistent Held Bills + Repeat Last Bill Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-12).

**Goal:** Counter bills can be held durably (surviving restart) and resumed, and the last completed bill can be repeated into a new cart.

**Architecture:** Domain `HeldBillDraft` mirrors `InvoiceDraft` fields plus loyalty/place-of-supply. Storage migration `0044_held_bills.sql` persists branch-scoped payloads (Bill permission, newest-first, cap 100). Desktop Hold saves and clears; Billing lists held bills with Resume (re-quoted through FEFO) and Delete; Repeat last bill rebuilds the cart from the last `CompletedInvoice` (paid units aggregated per medicine).

**Tech Stack:** Rust domain/storage/desktop (Slint), SQLite migration.

**Spec:** Parity report P1 §2; design approved by user 2026-12-12. Deferred: phone drafts, replicate-by-number, order-to-bill.

## Global Constraints

- Resume never trusts stored quantities/prices: lines are re-quoted at current stock/MRP and stale medicines fail with the normal quote error.
- Drafts are branch-scoped and permission-gated (`Bill`); payload JSON is size-capped.
- TDD: failing test first per task.

---

### Task 1: Domain HeldBillDraft

**Files:**
- Create: `crates/domain/src/held_bills.rs`
- Modify: `crates/domain/src/lib.rs`

**Interfaces:**
- Produces: `HeldBillLineDraft { medicine_id, units, discount_bp }`
- Produces: `HeldBillDraft { customer_id, customer_name, customer_phone, patient_address, doctor_id, doctor_name, prescriber_registration_number, prescription_number, place_of_supply_state, payment_mode_code: String, loyalty_points: i64, lines: Vec<HeldBillLineDraft> }` (serde)
- Produces: `HeldBillError { NoLines, TooManyLines, InvalidQuantity, InvalidDiscount, DuplicateLine, InvalidPaymentMode, InvalidLoyaltyPoints, #[from] BillingError }` + `validate()` mirroring `InvoiceDraft::validate` text/phone rules, lines 1..=1000, unique medicine ids.

**Steps:**
- [x] Failing tests: valid draft passes; empty → NoLines; 1001 lines → TooManyLines; dup medicine → DuplicateLine; units 0 → InvalidQuantity; discount 10001 → InvalidDiscount; bad payment code → InvalidPaymentMode; negative loyalty → InvalidLoyaltyPoints; bad phone → Billing error.
- [x] Implement + run domain tests/clippy.

### Task 2: Storage held-bill CRUD

**Files:**
- Create: `crates/storage/migrations/0044_held_bills.sql`
- Create: `crates/storage/src/held_bills.rs`
- Modify: `crates/storage/src/lib.rs` (module + re-exports)

**Interfaces:**
- Produces: `HeldBillRecord { id, label: String, draft: HeldBillDraft, created_by_user_id: Option<String>, created_at: i64 }`
- Produces: `Database::save_held_bill(&draft, label: &str, actor) -> Result<String, StorageError>` (label trimmed ≤120 chars, default "Held bill"; payload ≤64KiB)
- Produces: `Database::held_bills(actor) -> Result<Vec<HeldBillRecord>, StorageError>` (newest first, limit 100; undecodable payloads skipped? — no: error surfaces as StorageError::Database via serde_json message)
- Produces: `Database::delete_held_bill(id, actor) -> Result<bool, StorageError>` (branch-scoped)

**Steps:**
- [x] Failing tests: save→list round-trip (all fields), branch isolation, auditor forbidden on save/list/delete, delete returns true then false, empty-lines draft rejected, label defaulting/trimming.
- [x] Implement migration + CRUD with `require_permission(Bill)`; run storage tests.

### Task 3: Desktop Hold/Resume/Delete + Repeat last bill

**Files:**
- Modify: `apps/desktop/src/main.rs` (callbacks + cart snapshot/restore helpers + repeat builder)
- Modify: `apps/desktop/ui/main.slint` (`HeldBillView`, `held-bills` property + callbacks; Billing held-bills panel; Repeat button; Hold uses the new callback)

**Steps:**
- [x] Snapshot helper: cart lines → HeldBillDraft from window properties (customer/doctor indices resolved via billing lists, payment index → code, loyalty text parsed).
- [x] Hold callback: save via runtime, clear cart, status message; load-held-bills on entering Billing; Resume re-quotes (existing candidate+quote path), restores fields (customer/doctor re-selected by id from loaded lists, payment index, loyalty text, place of supply); Delete removes + reloads.
- [x] Repeat-last-bill: aggregate last invoice batch lines by medicine (paid units = units − free_units, discount from line record), guard non-empty cart, quote + apply.
- [x] Build desktop in gate env; run desktop tests.

### Task 4: Docs + gates

- [x] `docs/pos-billing.md` held-bill section, `README.md`, `progress.md`; full gates; graphify update.
