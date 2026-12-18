# P0-1 Scan Parity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-12) to implement this plan task-by-task.

**Goal:** Android sale/stock flows no longer dead-end on an unknown barcode, and batch numbers printed on packs can be read by photo — Marg All Scan equivalents, without guessing any clinical/GST data.

**Architecture:** Storage gains `register_barcode` (existing `medicine_barcodes` uniqueness, ManageInventory, audit) and `medicines_by_batch_number` (branch-scoped, unexpired, on-hand candidates). Bridge exposes `POST /v1/barcodes/register`, `GET /v1/medicines/branch-search`, `POST /v1/scan/batch`. Android adds a pure-Kotlin labelled-batch OCR parser, register-by-search UI on unknown scan, pack-photo batch read on Stock, and batch-identify on Sale. Scan-to-*create* a medicine stays desktop-only (explicit GST/HSN/schedule confirmation).

**Tech Stack:** Rust (domain/storage/bridge, sqlx/SQLite), Kotlin/Compose Android, ML Kit Latin OCR (existing dependency).

**Spec:** Parity report P0 §2.1–2.3 (2026-12-12 chat report); design approved by user 2026-12-12 ("Approve P0-1 as designed").

## Global Constraints

- Barcode rule is unchanged everywhere: trimmed, 6–20 ASCII letters/digits, leading zeros preserved (`InventoryError::InvalidBarcode` in `crates/domain/src/inventory.rs`).
- Nothing is inferred: medicines, GST, schedules, quantities and prices are never guessed from a scan; batch OCR only returns explicitly labelled values.
- Bridge stays plain-LAN-HTTP with bearer device tokens; new endpoints follow existing auth/permission patterns (`authorize_actor`, `map_storage`).
- Money stays integer paise; quantities positive ints (1–9999 on bridge).
- All new behaviour is TDD: failing test first, watched failing, then minimal code.

---

### Task 1: Storage — register_barcode + medicines_by_batch_number

**Files:**
- Modify: `crates/storage/src/inventory.rs` (implementation after `medicine_by_barcode`, ~line 395; tests in same file's test module)
- Export: `crates/storage/src/lib.rs` if records are re-exported there (check existing `MedicineRecord` re-export pattern)

**Interfaces:**
- Produces: `pub async fn register_barcode(&self, medicine_id: &str, barcode: &str, actor_user_id: Option<&str>) -> Result<BarcodeRegistration, StorageError>`
- Produces: `pub struct BarcodeRegistration { pub medicine_id: String, pub barcode: String, pub already_registered: bool }`
- Produces: `pub async fn medicines_by_batch_number(&self, batch_number: &str, actor_user_id: Option<&str>) -> Result<Vec<BatchCandidate>, StorageError>`
- Produces: `pub struct BatchCandidate { medicine_id, medicine_name, generic_name: Option<String>, manufacturer: Option<String>, batch_number, expiry_date, units_on_hand: i64, mrp_per_unit: Money, barcodes: Vec<String> }`

**Steps:**
- [x] Write failing tests in `inventory.rs` tests: register succeeds and `medicine_by_barcode` finds it; re-register same pair → `already_registered=true`, no error, no duplicate row; register barcode owned by another medicine → `StorageError::DuplicateBarcode`; invalid barcode ("123", "has space", 21 chars) → `StorageError::Inventory(InvalidBarcode)`; unknown/inactive medicine → `MedicineNotFound`; actor without ManageInventory → `Forbidden` (use existing test actor helpers); batch lookup returns only branch batches with matching exact batch number, unexpired, on-hand > 0, ordered by expiry; empty batch → empty vec.
- [x] Run: `cargo test -p dzybills-storage register_barcode medicines_by_batch` — expect compile failure (methods missing).
- [x] Implement: `require_permission(actor, Permission::ManageInventory)`; trim+validate barcode (6–20 ASCII alphanumerics, else `InventoryError::InvalidBarcode.into()`); `ensure_medicine` existence via existing helper; transaction: select owner from `medicine_barcodes` by branch+barcode — same medicine → return `already_registered=true`; other → `DuplicateBarcode`; none → insert row + `record_audit(..., "BARCODE_REGISTERED", "medicine", medicine_id, json, None, now)`; commit.
- [x] Implement batch lookup: `branch_context`, exact `b.batch_number = ?` (trimmed), `b.branch_id = ?`, `b.units_on_hand > 0`, `b.expiry_date >= date('now','localtime')`, `m.is_active = 1`, order by expiry; attach barcodes via existing `barcodes(branch_id)` helper.
- [x] Run storage tests + `cargo clippy -p dzybills-storage --all-targets -- -D warnings`; commit.

### Task 2: Bridge — register / branch-search / scan-batch endpoints

**Files:**
- Modify: `crates/bridge/src/routes.rs` (routes in `route()` match; handlers near `stock()`; map `DuplicateBarcode`→`BridgeError::Conflict`)
- Test: `crates/bridge/tests/bridge.rs`

**Interfaces:**
- Consumes Task 1 methods.
- Produces: `POST /v1/barcodes/register {barcode, medicine_id}` → `{ok, medicine_id, barcode, already_registered, medicine_name}` (ManageInventory)
- Produces: `GET /v1/medicines/branch-search?q=` → `[{id,name,pack,mrp_paise,composition,manufacturer}]` branch masters via `search_medicines(q, 8, actor)` (Bill-or-Inventory enforced by storage)
- Produces: `POST /v1/scan/batch {batch_number}` → `{found, candidates:[{medicine:{…same view shape}, batch_number, expiry, units_on_hand, mrp_paise, barcodes:[]}]}` (Bill or ManageInventory via storage call)

**Steps:**
- [x] Write failing bridge tests: pair → register barcode to seeded medicine → `POST /v1/scan` finds it; duplicate-other → 409; invalid barcode → 422; branch-search returns seeded branch medicine and NOT catalogue-only rows; scan/batch returns the seeded batch candidate; unknown batch → empty candidates; unauthenticated → 401.
- [x] Run bridge tests — expect fail (unknown route 400).
- [x] Implement routes/handlers following `stock()`/`sale()` patterns: `deny_unknown_fields` request structs, `authorize_actor` + storage permission, `search_query()` reuse for branch-search, `map_storage` plus `DuplicateBarcode`→Conflict arm.
- [x] Run: `cargo test -p dzybills-bridge` + clippy; commit.

### Task 3: Android core — BatchScan parser, requests, models, ApiClient

**Files:**
- Create: `apps/mobile/app/src/main/java/com/dzybills/companion/core/BatchScan.kt`
- Modify: `core/Requests.kt` (`registerBarcode`, `scanBatch`), `core/Models.kt` (`BatchCandidate`, `BarcodeRegistration`), `core/ApiClient.kt` (`registerBarcode`, `branchMedicines`, `scanBatch`)
- Test: `app/src/test/java/com/dzybills/companion/core/BatchScanTest.kt` (new), `ProtocolTest.kt`, `ApiClientTest.kt` additions

**Interfaces:**
- Produces: `object BatchScan { fun parse(text: String): BatchScanResult }`, `data class BatchScanResult(val batchNo: String?, val expiryIso: String?)`
- Parser rules: labelled batch only — regex `(?:B\.?\s*No\.?|Batch\s*No\.?|Batch)[:#\-]?\s*([A-Za-z0-9][A-Za-z0-9\-/]{2,39})` case-insensitive; expiry labelled `EXP`/`Expiry` with `MM/YY`, `MM/YYYY`, or `YYYY-MM-DD` → ISO last-day-of-month for month-only forms; unlabelled/shifted text → nulls. Never invents values.

**Steps:**
- [x] Write failing `BatchScanTest`: "B.No: AB1234 EXP 02/27" → batch AB1234, expiry 2027-02-28; "Batch No - XK-991" → XK-991, expiry null; unlabelled numbers only → both null; "EXP 11/2026" → 2026-11-30; trailing punctuation trimmed.
- [x] Run `:app:testDebugUnitTest` — expect compile failure.
- [x] Implement parser + Requests/Models/ApiClient methods mirroring existing patterns (`validBarcode` reuse; batch_number 1–40 chars, no controls).
- [x] Add ProtocolTest/ApiClientTest cases (MockWebServer routes/bodies). Run tests; commit.

### Task 4: Android UI — unknown-barcode registration, pack-photo batch read, sale batch-identify

**Files:**
- Modify: `CompanionViewModel.kt` (state: `branchMedicines`, `batchCandidates`, `packBatch`; functions `searchBranchMedicines`, `registerScannedBarcode`, `readPackPhoto`, `acceptBatchCandidate`)
- Modify: `data/ImageProcessor.kt` (`recognizeUri(uri): String` reusing `import`+`recognize`, deleting temp file)
- Modify: `ui/ProductScreens.kt` (shared `UnknownBarcodeRegister` section on Sale+Stock; Stock "Read batch/expiry from pack photo" button filling fields from `state.packBatch`; Sale "Scan batch number" button + candidate list)
- Modify: `ui/CompanionApp.kt` + `MainActivity.kt` (new `onPackPhoto: (purpose: String) -> Unit` launcher → `model.readPackPhoto(uri, purpose)`)

**Interfaces:**
- Consumes Task 3 `ApiClient` methods; `acceptBatchCandidate` sets `lookup = ScanLookup(found=true, medicine, needsBatch = candidate.unitsOnHand == 0)` and `selection.barcode = candidate.barcodes.firstOrNull() ?: ""` so existing `addSaleLine` works unchanged.
- Stock prefill: initialise batch/expiry `rememberSaveable` keys with `state.packBatch` values when barcode unchanged.

**Steps:**
- [x] Write/extend ViewModel-adjacent JVM tests where feasible (parser already covered; protocol covered in Task 3). UI verified by compile + lint.
- [x] Implement ViewModel functions + ImageProcessor; implement UI sections; wire launcher (mode saved in `savedInstanceState` like existing `photo_scan_mode`).
- [x] Run: `.\gradlew.bat :app:testDebugUnitTest :app:lintDebug :app:assembleDebug` in `apps/mobile` — expect green. Commit.

### Task 5: Docs + full gates

**Files:**
- Modify: `docs/mobile-companion.md`, `docs/mobile-bridge.md` (new endpoints), `docs/purchase-bills.md` not touched, `README.md` phone row, `task_plan.md`/`progress.md` (P0-1 entry)

**Steps:**
- [x] Document endpoints, permission requirements, and the desktop-only scan-to-create limitation.
- [x] Run gates: `cargo fmt --all -- --check`, `cargo check --workspace --offline`, `cargo test --workspace --offline`, clippy on domain/storage/cloud/bridge `-D warnings`, Android test+lint+assembleDebug.
- [x] Run `graphify update .`. Commit.
