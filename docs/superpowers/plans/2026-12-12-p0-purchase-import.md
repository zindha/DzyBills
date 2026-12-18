# P0-2 Purchase-Bill File Import Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline, approved by user 2026-12-12) to implement this plan task-by-task.

**Goal:** Distributor purchase bills supplied as CSV/TSV/XLSX files import into the existing purchase-bill draft for review and posting — no stock is received at import time.

**Architecture:** New pure domain module `purchase_import` parses header-mapped records (synonym headers, per-row errors collected) into `ImportedPurchaseLine`s. The desktop loads CSV/TSV text or XLSX/ODS cells (calamine) into the same records, matches each line to exactly one active branch medicine (barcode or unique name+manufacturer), converts qty basis via the master pack, and appends matched lines to the existing `PurchaseState.lines` through the purchasing worker. Ambiguous/unmatched lines and row errors are reported, never guessed.

**Tech Stack:** Rust domain/storage/desktop (Slint), calamine 0.40 for spreadsheets.

**Spec:** Parity report P0 §2.1; design approved by user 2026-12-12 ("Approve P0-2 as designed", PDF deferred).

## Global Constraints

- Nothing posts at import: lines land in the existing draft and the operator posts via the current flow with its duplicate-invoice and validation checks.
- Ambiguous matches are declined (listed for manual entry), mirroring the OCR parser contract.
- Money is integer paise via `Money::parse_rupees`; expiry via ISO, `DD/MM/YYYY`, `DD-MM-YYYY`, or `BusinessDate::parse_expiry` month forms.
- TDD: failing test first for every task.

---

### Task 1: Domain purchase_import parser

**Files:**
- Create: `crates/domain/src/purchase_import.rs`
- Modify: `crates/domain/src/csv_import.rs` (`parse_records` gains a delimiter parameter, medicine CSV keeps `','`)
- Modify: `crates/domain/src/lib.rs` (module + re-exports)

**Interfaces:**
- Produces: `pub enum QtyBasis { Unit, Strips, Boxes }` with `pub fn to_dispensing_units(self, raw: i64, units_per_strip: i64, strips_per_box: i64) -> Option<i64>`
- Produces: `pub struct ImportedPurchaseLine { name, manufacturer: Option<String>, barcode: Option<String>, quantity: i64, basis: QtyBasis, free_units: i64, unit_cost: Money, mrp: Money, batch_number: String, expiry: BusinessDate, gst_rate_percent: Option<u8>, inter_state: Option<bool> }`
- Produces: `pub struct PurchaseImport { lines: Vec<ImportedPurchaseLine>, errors: Vec<PurchaseImportRowError> }`, `pub struct PurchaseImportRowError { row: usize, message: String }`
- Produces: `pub enum PurchaseImportError { Empty, MissingColumns { columns: Vec<&'static str> } }`
- Produces: `pub fn parse_purchase_records(records: &[Vec<String>]) -> Result<PurchaseImport, PurchaseImportError>`
- Produces: `pub fn parse_purchase_text(text: &str) -> Result<PurchaseImport, PurchaseImportError>` (tab if first line contains a tab, else comma)

**Steps:**
- [x] Write failing tests: synonym headers parse; money `₹1,250.50`→paise; expiry `02/27`→2027-02-28, `31/01/2028`→2028-01-31, ISO kept; bad GST/free>qty/missing batch → per-row errors with row numbers while valid rows import; missing required columns → `MissingColumns`; empty → `Empty`; `QtyBasis::to_dispensing_units` strip/box math + overflow → None.
- [x] Run `cargo test -p dzybills-domain purchase_import` — expect compile failure.
- [x] Implement header normalisation + synonym map; required columns name/qty/rate/mrp/batch/expiry; row validation reusing `StockReceipt::validate` and `Money::parse_rupees` (strip `₹`/`Rs.` prefix and thousands commas).
- [x] Run domain tests + clippy + fmt check; commit (deferred: pre-existing dirty tree).

### Task 2: Desktop file loader + line matching (ui_support)

**Files:**
- Modify: `apps/desktop/Cargo.toml` (add `calamine = "0.40"`)
- Modify: `apps/desktop/src/ui_support.rs` (loader, matcher, draft builder, outcome struct + unit tests)

**Interfaces:**
- Produces: `pub(super) fn load_purchase_import_file(path: &str) -> Result<PurchaseImport, String>` (csv/tsv/txt text; xlsx/xls/ods via calamine first sheet; other extensions error)
- Produces: `fn match_imported_line<'a>(line: &ImportedPurchaseLine, medicines: &'a [MedicineRecord]) -> Option<&'a MedicineRecord>` (exact barcode wins; else unique case-insensitive name + manufacturer when the file names one)
- Produces: `fn imported_line_draft(line: &ImportedPurchaseLine, medicine: &MedicineRecord) -> Result<PurchaseBillLineDraft, String>` (basis conversion for units and free units; GST falls back to master rate, inter-state falls back to `false` — both visible in the draft for operator review)
- Produces: `struct PurchaseImportOutcome { added: Vec<PurchaseLineState>, unmatched: Vec<String>, errors: Vec<String> }` + `fn build_import_outcome(import: &PurchaseImport, medicines: &[MedicineRecord]) -> PurchaseImportOutcome`

**Steps:**
- [x] Write failing tests: barcode match beats name ambiguity; unique name+manufacturer match; ambiguous name → unmatched; strips basis converts via master pack (10 strips × 10 = 100 units, free likewise); generated XLSX fixture loads through `load_purchase_import_file` (calamine round-trip in test via tempdir).
- [x] Run desktop tests — expect failures.
- [x] Implement loader (cell formatting: floats that are whole numbers render as integers, date cells as ISO) + matcher + builder.
- [x] Run desktop tests + clippy; commit (deferred).

### Task 3: Purchasing worker + Slint import row

**Files:**
- Modify: `apps/desktop/src/ui_support.rs` (`PurchaseJob::Import`, `PurchaseReply::Imported`, callback `on_import_purchase_file`, `handle()` arm appending lines + report)
- Modify: `apps/desktop/ui/main.slint` (`purchase-import-path`, `purchase-import-report` properties; `import-purchase-file` callback; import row with path entry + button + report notice in the Purchase bill tab)

**Steps:**
- [x] Implement worker job: actor + busy guards, path required, spawn → load file → `db.medicines()` → `build_import_outcome`; reply appends lines after `purchase_total` validation and renders the report summary (added count, unmatched names capped, row errors capped).
- [x] Run `cargo check -p dzybills-desktop`, desktop tests, clippy on desktop-applicable crates; commit (deferred).

### Task 4: Docs + gates

**Files:**
- Modify: `docs/purchase-bills.md` (import section: formats, headers, matching rules, PDF boundary), `README.md`, `progress.md`

**Steps:**
- [x] Document the supported headers and the deferred-PDF boundary. A CSV template is created at `%LOCALAPPDATA%\DzyBills\import\purchase-bill.csv` on first import click when missing (mirrors the medicine-import template flow).
- [x] Full gates: fmt check, workspace check, workspace tests, clippy domain/storage/cloud/bridge, desktop build, Android tests still green (untouched), `graphify update .`.
