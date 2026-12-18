# P1-9 Phase B2 Live Financial Materialization Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-14).

**Goal:** Pulled invoices, customer returns and stock audits apply into live tables with their stock/ledger/loyalty/commission effects, without invoice-number collisions across terminals.

**Architecture:** Stage 1 — terminal-suffixed invoice series (`{prefix}-{code}/{FY}/{seq:04}`) when the branch has multiple terminals or remote sync is configured for this terminal (single offline terminals unchanged); invoice payload extended with customer/patient/prescriber/fiscal/channel/commission fields and per-line `id` + `schedule_code`. Stage 2 — live invoice apply: id-guarded insert of invoice/lines/tenders, clamped stock decrement with Sale movements, prescription rebuild, exact commission/loyalty/credit entries when doctor/customer replicated locally (medicine missing → mirror fallback). Stage 3 — live customer returns (cumulative ledger/loyalty/commission reversals recomputed from local state, restock) and stock audits (absolute counted on-hand, local variance movements).

**Tech Stack:** Rust storage/cloud/domain, SQLite.

**Spec:** design approved by user 2026-12-14 ("Approve staged B2 as proposed").

## Global Constraints

- Existing single-terminal offline invoice numbering unchanged.
- Live effects apply exactly once (guarded by live-row insertion inside the applied-ledger transaction); prerequisite-missing cases skip live effects and keep the bootstrap mirror — pull never stalls on divergence (stock decrement clamps at the `units_on_hand >= 0` CHECK).
- Legacy payloads (pre-extension) still apply: new fields optional, single synthesized tender, invoice-line id resolved by invoice/medicine/batch fallback.

---

### Task 1: Numbering policy + invoice payload extension

**Files:**
- Modify: `crates/domain/src/billing.rs` (`format_invoice_number_with_code`)
- Modify: `crates/storage/src/billing.rs` (multi-terminal detection, line `id`/`schedule_code`, commission capture, payload fields)

**Steps:**
- [x] Failing tests: domain suffixed format; invoice number suffixed when sync settings exist / second terminal present, plain otherwise; payload carries customer_id, line ids stable between invoice_lines and payload.
- [x] Implement; run domain + billing tests.

### Task 2: Live invoice apply

**Files:**
- Modify: `crates/storage/src/sync.rs` (dispatch + `apply_invoice_live`)

**Steps:**
- [x] Failing tests: remote invoice applies live (rows, tenders, clamped stock + movements, prescription, commission, loyalty, credit); number collision disambiguates; re-apply idempotent; legacy payload applies.
- [x] Implement; run storage tests.

### Task 3: Live customer-return + stock-audit apply

**Files:**
- Modify: `crates/storage/src/sync.rs` (dispatch + `apply_customer_return_live`, `apply_stock_audit_live`)

**Steps:**
- [x] Failing tests: return after live invoice restocks and reverses credit/loyalty/commission cumulatively; audit sets absolute on-hand with local variance; missing invoice/batch fall back to mirror.
- [x] Implement; run storage tests.

### Task 4: Docs + gates

- [x] `docs/remote-sync.md`, `progress.md`; full gates (split core/desktop); graphify.
