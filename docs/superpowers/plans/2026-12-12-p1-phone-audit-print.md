# P1-5 Phone Stock Audit + Bluetooth Printing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-13).

**Goal:** Count stock on the shop floor with the phone (scan → batches → counted basket → one audit posting) and print a posted phone-sale receipt to a bonded Bluetooth thermal printer.

**Architecture:** Bridge gains `GET /v1/medicines/{id}/batches` and `POST /v1/stock/audit` (ManageInventory, reuses storage `create_stock_audit`). Android adds an audit screen with a counted-lines basket, and a pure-Kotlin ESC/POS encoder + SPP socket print behind a bonded-printer picker with `BLUETOOTH_CONNECT` runtime permission and a remembered last printer.

**Tech Stack:** Rust bridge/storage, Kotlin/Compose Android (Bluetooth RFCOMM SPP).

**Spec:** design approved by user 2026-12-13 ("Approve audit + Bluetooth").

## Global Constraints

- Audit lines are keyed by medicine + batch number exactly like the desktop audit (storage resolves the lot).
- Printing never blocks or alters a sale: failures only report on the phone; the sale already posted on the desktop.
- Printers must be bonded in Android Settings first; the app never discovers/pairs devices itself.
- TDD for pure logic (bridge endpoints, Android encoder/requests).

---

### Task 1: Bridge audit endpoints

**Files:**
- Modify: `crates/bridge/src/routes.rs` (batches route + audit handler, `BatchNotFound`→422 mapping)
- Test: `crates/bridge/tests/bridge.rs`

**Interfaces:**
- Produces: `GET /v1/medicines/{id}/batches` → `[{batch_id, batch_number, expiry, units_on_hand, mrp_paise}]` (ManageInventory; unknown medicine 422)
- Produces: `POST /v1/stock/audit {lines:[{medicine_id, batch_number, counted_units}]}` → `{ok, audit_id, audit_date, line_count, total_variance}` (1..=500 lines, counted ≥ 0)

**Steps:**
- [x] Failing bridge tests: batches list after stock scan; audit posts variance and updates on-hand; unknown batch 422; empty lines 422; unauthenticated 401.
- [x] Implement using `Database::business_date` + `create_stock_audit`; run bridge tests.

### Task 2: Android audit flow

**Files:**
- Modify: `core/Models.kt` (`AuditBatch`, `AuditBasketLine`, `AuditReceipt`), `core/Requests.kt` (`audit`), `core/ApiClient.kt` (`medicineBatches`, `submitAudit`)
- Modify: `CompanionViewModel.kt` (`Screen.AUDIT`, audit state + load/add/submit), `ui/ProductScreens.kt` (`AuditScreen`), `ui/CompanionApp.kt` (title/route), `ui/PairAndHome.kt` (home tile)
- Test: `ProtocolTest.kt`, `ApiClientTest.kt` additions

**Steps:**
- [x] Failing protocol/client tests for batches + audit payloads.
- [x] Implement flow: scan (stock mode) → batches with system qty → counted entry per batch → basket (replace same medicine+batch) → submit once → variance notice, basket cleared.

### Task 3: Bluetooth printing

**Files:**
- Create: `core/EscPos.kt` (pure encoder), `data/BluetoothPrint.kt` (bonded list + SPP write), `core/BluetoothPrintTest.kt`
- Modify: `AndroidManifest.xml` (BLUETOOTH_CONNECT/BLUETOOTH permissions), `data/CompanionStore.kt` (last printer address), `CompanionViewModel.kt` (picker state, load/choose/print), `ui/ProductScreens.kt` (Print via Bluetooth on receipt + picker dialog + permission launcher)

**Interfaces:**
- Produces: `EscPos.receipt(text: String): ByteArray` — ESC @, ESC t 0, lines with `₹`→`Rs.` and non-CP437→`?`, feed, GS V 0.
- Produces: `BluetoothPrint.bondedPrinters(context): List<BondedPrinter>`, `BluetoothPrint.print(context, address, bytes)` (SPP UUID `00001101-0000-1000-8000-00805F9B34FB`).

**Steps:**
- [x] Failing encoder tests (init bytes, rupee transliteration, glyph replacement, cut sequence, line endings).
- [x] Implement encoder + socket print + picker/permission UI (remembered last printer pre-selected).
- [x] Android tests + lint + assemble.

### Task 4: Docs + gates

- [x] `docs/mobile-companion.md`, `docs/mobile-bridge.md`, `README.md`, `progress.md`; full Rust gates + Android; graphify.
