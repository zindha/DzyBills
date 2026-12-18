# P1-3 Shortbook → Purchase Orders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-12, quantity rule A).

**Goal:** Medicines below their reorder level appear on a shortbook with a suggested quantity, and one click creates a purchase order per last-used supplier.

**Architecture:** New storage module `shortbook.rs`. `shortbook()` lists active medicines with `on_hand < reorder_level` (level > 0), 30-day paid sales, last supplier/cost from purchase history, and suggested units = `max(level − on_hand, sold_30d)`. `create_shortbook_orders()` groups by last supplier and reuses `create_purchase_order`. Desktop Purchasing → Purchase orders tab shows the shortbook and creation report.

**Tech Stack:** Rust storage/desktop (Slint), SQLite.

**Spec:** design approved by user 2026-12-12 ("Approve rule A: max(top-up, 30-day sales)").

## Global Constraints

- Items without a reorder level (0) or without purchase history are reported, never assigned a supplier or quantity by guessing.
- Purchase orders created here are ordinary drafts for operator review; nothing is sent to suppliers automatically.
- Permission: Purchase for both read and creation.
- TDD per task.

---

### Task 1: Storage shortbook + order creation

**Files:**
- Create: `crates/storage/src/shortbook.rs`
- Modify: `crates/storage/src/lib.rs` (module + re-exports)

**Interfaces:**
- Produces: `ShortbookItem { medicine_id, name, generic_name, manufacturer, strength, dosage_form, units_on_hand, reorder_level_units, sold_last_30d, suggested_units, last_supplier_id: Option<String>, last_supplier_name: Option<String>, last_unit_cost: Option<Money>, nearest_expiry: Option<String> }`
- Produces: `ShortbookCreatedOrder { supplier_id, supplier_name, order_number, line_count }`
- Produces: `ShortbookOrderOutcome { created: Vec<ShortbookCreatedOrder>, skipped_no_supplier: Vec<String>, failures: Vec<String> }`
- Produces: `Database::shortbook(actor)`, `Database::create_shortbook_orders(actor)`

**Steps:**
- [x] Failing tests: below-level item with sales → suggested = max(top-up, 30d sales); at/above level and level-0 items excluded; last supplier/cost from latest purchase bill; create orders groups by supplier, skips supplier-less items; auditor forbidden.
- [x] Implement single CTE query (on-hand, 30-day sales, last purchase via ROW_NUMBER) + grouped PO creation reusing `create_purchase_order`.
- [x] Run storage tests + clippy.

### Task 2: Desktop shortbook section

**Files:**
- Modify: `apps/desktop/ui/main.slint` (`ShortbookView`, `shortbook` property, callbacks `load-shortbook`, `create-shortbook-orders`, section on Purchase orders tab)
- Modify: `apps/desktop/src/main.rs` (callbacks via runtime block_on, views, report status)

**Steps:**
- [x] List loads when the orders tab is opened (Refresh button + after creation); create button runs creation and reports created order numbers / skipped names / failures, then refreshes shortbook + orders list.
- [x] Build desktop in gate env.

### Task 3: Docs + gates

- [x] `docs/purchase-bills.md` shortbook section, `README.md`, `progress.md`; fmt/check/test/clippy; graphify.
