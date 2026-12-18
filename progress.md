# Progress log

## 2026-12-18 (P1-17 exports/SEZ + bill-to/ship-to GST)
- Domain `supply.rs`: `SupplyType` (`regular|export_with_igst|export_under_lut|sez_with_igst|sez_under_lut`), `SupplyDetails::resolve` (exports fix place of supply `96`, clear buyer GSTIN, reject ship-to; SEZ requires buyer GSTIN and ship-to/buyer state; regular ship-to requires buyer GSTIN and drives expected place of supply; `*UnderLut` zero-rated), `GstSplit`; new `BillingError` variants; `tax_inclusive_line_with_split` (zero-rated: discounted price is taxable value, no tax). GSTR-1 `Gstr1Invoice` carries supply/ship-to; `exp` WPAY/WOPAY, SEZ `b2b` `inv_typ: S`, CSV EXP/SEZ sections; GSTR-3B `zero_rated_taxable`/`zero_rated_igst` 3.1(b); `EInvoiceData` supply/ship-to; INV-01 `SupTyp` EXPWP/EXPWOP + `ShipDtls` + `URP`; e-way `subSupplyType` 3/`Export`.
- Storage migration 0050: invoices add `supply_type`, `ship_to_gstin/name/address/state`. New `quote_invoice_with_supply`, `create_invoice_with_loyalty_and_supply`, `create_invoice_with_doctor_and_supply` (existing place methods wrap Regular defaults); line pricing/returns use `GstSplit`; invoice snapshot + sync payload carry the new fields; `apply_invoice_live` binds them with defaults; cloud validates optional `supply_type`.
- Storage statutory: GSTR-1 reads supply/ship-to and classifies export/SEZ HSN as B2B; GSTR-3B excludes export/SEZ from 3.1(a)/3.2 and reports 3.1(b) net of zero-rated credit notes; `einvoice_data` snapshots supply/ship-to.
- Desktop: Billing card gains the Supply selector (Regular / Export with IGST / Export under LUT / SEZ with IGST / SEZ under LUT) and ship-to GSTIN/name/address entries; quote/create use the supply methods; fields reset on bill clear; card height adjusted.
- Tests: domain +6 (supply resolve rules, GSTR-1 export/SEZ schema validation, e-invoice/e-way ship-to/export); storage +1 end-to-end (export LUT/IGST, ship-to B2B with cross-state IGST, ship-to-without-GSTIN rejection, zero-rated return, GSTR-1/3B, e-invoice, sync payload).
- Gates: fmt clean; **544 workspace tests passed** (domain 179, storage 220+5, desktop 67, bridge 9+37, cloud 27); clippy core `-D warnings` clean; desktop compiles/tests with no warnings. No live UI capture. Mobile/bridge remain Regular-only; port/shipping-bill details and export credit-note section remain out of scope.

## 2026-12-18 (P1-16 portal submission retry queue)
- Storage migration 0049 adds `portal_retry_queue` (kind `eway_submit|eway_cancel|eway_update_partb|irp_submit|irp_cancel`, exact `request_json`, `attempts`, `next_attempt_at`, status `pending|submitted|abandoned`, `last_error`; unique per branch+invoice+kind). New `portal_retry.rs`: `PortalRetryKind`/`PortalRetryRecord`/`PortalRetryReport`; enqueue on failure with backoff 1m/5m/15m/1h/6h and abandon at 8 attempts; mark submitted on success; `portal_retry_queue`, `retry_due_portal_operations`, `retry_portal_operations_now` (resets pending + abandoned to due now).
- Adapters: e-way and IRP now share one post helper per portal (`post_eway_request`, `post_irp_request`) between immediate calls and retries; immediate failures enqueue, successes clear pending rows; retries replay stored payloads, upsert `eway_submissions`/`irp_submissions` or insert `eway_actions`/`irp_actions`. Removed now-unfulfilled length expectations on the shortened submit/cancel functions.
- Desktop: Slint `PortalRetryPanel` on the E-way screen (operation, invoice, attempts, next attempt, status, last error; Refresh queue, Retry all now); Rust handlers + a 5-minute signed-in `slint::Timer` running the due-retry pass.
- Tests: storage +3 — failed e-way submit queues + not-yet-due skip + failed manual retry + success clears queue and updates `eway_submissions`; IRP cancel failure queues and retry inserts a submitted `irp_actions` row; eight failures abandon then manual retry recovers.
- Gates: fmt clean; **537 workspace tests passed** (domain 173, storage 219+5, desktop 67, bridge 9+37, cloud 27); clippy core (lib targets) `-D warnings` clean; desktop compiles/tests with no warnings. No live UI capture; the 5-minute timer itself is not exercised by tests (the due pass is).

## 2026-12-17 (P1-15 backup & restore polish)
- Phone evidence in backups: `create_backup_with_settings` copies strict-shaped evidence (`mobile/bills/<uuid>/page-N.jpg`, regular files <= 750 KB) into `mobile-evidence/<uuid>/page-N.jpg`; encrypted backups write `page-N.jpg.enc` with the backup key and leave no plaintext `.jpg`; off-site copies include the tree; `backup.json` records `evidence_files` (serde default keeps old manifests readable).
- Restore/staging: `resolve_restore_input` accepts a folder, database file or `backup.json` (maps to its folder); `stage_restore` strictly validates `mobile-evidence` (uuid dirs, `page-N.jpg`/`.jpg.enc`), decrypts when needed into `restore/mobile-evidence`, rejects out-of-shape or oversized files, records `evidence_files` in `restore.json`; older backups stage with zero images.
- Apply at restart: new storage helper `retarget_mobile_evidence_paths` rewrites staged `mobile_bill_pages.image_path` to this machine's `<data root>/mobile/bills/...` root (checkpoints WAL, tolerates old schemas without the table); live `mobile/bills` is renamed to `mobile/bills.pre-restore-<ts>` and staged evidence moved into place; any rename failure rolls back both DB and evidence swaps; pre-restore evidence retained.
- Native picker: `Browse...` on the restore card uses Windows `GetOpenFileNameW` via windows-sys feature `Win32_UI_Controls_Dialogs` (filters `dzybills.sqlite`, `.enc`, `backup.json`), with `#[allow(unsafe_code)]` and SAFETY comments; non-Windows returns a clear message. Slint backup/restore copy updated (evidence included; picker).
- Tests: storage retarget test (rows rewritten, no `-wal`, old schema returns 0); desktop evidence round-trip (manifest/staged counts, old evidence retained aside), encrypted-evidence `.jpg.enc` only + decrypted staging assertion, `backup.json` resolution.
- Gates: fmt clean; **534 workspace tests passed** (domain 173, storage 216+5, desktop 67, bridge 9+37, cloud 27); clippy core (lib targets) `-D warnings` clean; desktop compiles/tests with no warnings. No live UI screenshot capture; the Windows file dialog itself is thin FFI (not auto-tested).

## 2026-12-17 (P1-14 GST 2B archive + ITC reversal + GSTR-3B 3.2/4B)
- 2B archive: migration 0048 adds `gstr2b_statements` (branch+period+file SHA-256 unique, source/GSTIN/file/imported-by/at/count/totals) and `gstr2b_documents` (normalized kind/supplier/invoice/date/values/tax split/ITC-available/reverse-charge/reason). `archive_gstr2_statement` (ViewReports; identical re-import is a no-op; newest snapshot by `imported_at, rowid`), `gstr2_archived_statement`, `gstr2_archive_periods`. Domain gains `Gstr2DocumentKind::code/from_code` and `gstr2_fingerprint` (SHA-256 hex). Desktop import reconciles then archives and reports archive state; **Load archived** re-runs reconciliation from the stored snapshot without the file.
- ITC reversal register: migration 0048 adds `itc_reversals` (period, optional `source_document_id` FK, label, reason `rule37|rule42|rule43|ineligible|other`, note, CGST/SGST/IGST, actor/time). Domain `ItcReversalDraft`/`ItcReversalReason` validation. Storage `save_itc_reversal` (Bill; links to the latest archived 2B invoice/amendment when supplier GSTIN + invoice match), `itc_reversals(period)`, `delete_itc_reversal`, `itc_reversal_totals`. Desktop GST screen gains the **ITC reversal register (GSTR-3B 4B)** panel (form + list + Delete) and a one-click **Add reversal** on reviewable 2B rows prefilled from the portal tax split (linked; never auto-posted).
- GSTR-3B: `Gstr3bReport` gains inter/intra-state 3.2 figures and 4(B) reversed / 4(D) net ITC per tax head. `gstr3b_report` splits outward (net of credit notes) by place of supply vs branch GSTIN state code; 4(B) = manual register + rule-based blocked 2B invoices/amendments excluding manually reversed documents (notes excluded; no cess column). JSON adds `sup_details.inter_sup`/`intra_sup` and `itc_elg.itc_rev`/`itc_net`; CSV adds 3.2/4B/4D rows (still a working export).
- Tests: domain +3 (reversal draft/reasons, 2B codes+fingerprint, 3B JSON/CSV), storage +2 (archive idempotency/latest/reload+GSTIN guard; reversal link/totals/rule-based exclusion/delete + 3B figures) plus inter-state 3.2 assertions on the existing IGST fixture.
- Gates: fmt clean; **531 workspace tests passed** (domain 173, storage 215+5, desktop 65, bridge 9+37, cloud 27) after final re-runs; clippy core (lib targets) `-D warnings` clean. Desktop test build hit one transient OOM while a foreign Tauri build from another project was competing for RAM; retried once it freed and passed. No UI screenshot capture this slice.

## 2026-12-16 (P1-13 Phase C3 stock-transfer replication)
- Emit: `send_stock_transfer` enqueues `stock_transfer/create` with full line snapshots; each `receive_stock_transfer_quantities` call enqueues `stock_transfer/update` carrying receiver-chosen destination medicine/batch ids + descriptive snapshots (partial and full alike); `cancel_stock_transfer` enqueues an update with per-line restore units.
- Cloud migration 0010: `cloud_stock_transfers` + `cloud_stock_transfer_lines` (header upsert-or-ignore; lines inserted on create, `received_units` incremented on receive; status follows payload). Transfer numbers come from per-terminal counters — same-number collisions from two terminals in one branch record-only on apply (documented, numbering unchanged).
- Live apply is role-based (payload from/to vs active branch): origin replays clamped FEFO stock-out (`transfer_out`) and cancel restores (`transfer_cancel`); destination ensures medicine/batch by payload ids and replays stock-in (`transfer_in`) incl. barcode copying; both sides converge status/received units; third branches skip; missing source lots record-only.
- Conflict-gate repair: lifecycle follow-ups (update/delete on evolving types �?" also promise updates and expense deletes from C2) no longer false-conflict against the terminal's own `sent` create event; they apply in cursor order. Create-vs-create conflicts unchanged.
- Tests: emit on the two-branch fixture (quantities converge), origin replay + cancel restore + re-apply no-op, destination stock-in replay, origin descriptive receive with a pending local create, cloud materialization + rejections.
- Gates: fmt clean; **526 workspace tests passed** (domain 170, storage 213+5, desktop 65, bridge 9+37, cloud 27); clippy core (lib targets) `-D warnings` clean. With C3, every local writer now emits sync events except audit-only paths.

## 2026-12-16 (P1-12 Phase C2 daybook & promise replication)
- Emit: expenses enqueue `expense/create|delete` in-transaction; `save_cash_reconciliation` enqueues `cash_reconciliation/create` (first save) or `update` (re-save) with the stable row id and full component snapshot; promise orders enqueue `promise_order/create` and full-snapshot `promise_order/update` on fulfil/cancel only when a row changed (create/fulfil/cancel refactored to transactions).
- Cloud migration 0009: `cloud_expenses` (delete removes the row), `cloud_cash_reconciliations` (unique per tenant/branch/date, upsert), `cloud_promise_orders` (upsert by id), all strictly validated. Cloud store lifecycle exemption widened: expense deletes, promise transitions and reconciliation re-saves upsert instead of conflicting (other financials stay immutable).
- Live apply: expense insert/delete by id (no day-open recheck on pull); reconciliation upserts by (branch, ledger_date) keeping the first row id; promise orders upsert by id with medicine/customer links kept only when the master exists locally (snapshot names always land). Clippy line limits: cloud `insert()` side effects and the reconciliation upsert extracted to helpers (params struct for the latter).
- Tests: storage emit (create+delete, reconciliation create+update sharing the row id, promise fulfil with no event for a no-op cancel), cross-terminal apply (delete cannot resurrect, reconciliation converges keeping first id, promise snapshot with unknown medicine then fulfil), cloud materialization + rejections.
- Gates: fmt clean; **521 workspace tests passed** (domain 170, storage 209+5, desktop 65, bridge 9+37, cloud 26); clippy core (lib targets) `-D warnings` clean. Stock transfers still emit nothing (cross-branch; own slice).

## 2026-12-16 (P1-11 Phase C ledger payments replication)
- Emit: `record_customer_payment`, `record_customer_opening_balance`, `record_supplier_payment` and `record_doctor_payout` now enqueue `customer_payment` / `customer_opening_balance` / `supplier_payment` / `doctor_payout` create events in the same transaction as the write (payout refactored from pool writes to one transaction; `audit_doctor` generalized over executors). Payloads carry the original row id as `entity_id` plus amount/mode/reference/paid_on/note and `created_at`.
- Cloud migration 0008: `cloud_customer_payments` (kind payment/opening), `cloud_supplier_payments`, `cloud_doctor_payouts` with strict validation (positive amount, cash/bank/upi modes for supplier/doctor, valid paid_on); PostgreSQL DDL mirror still lags (as for batches).
- Live apply: id-guarded inserts by original id with `created_by_user_id` NULL; no balance recompute (outstandings/ageing/payout totals derive from those rows at read time, so balances now converge across terminals). Master-missing events record without applying (B2 tolerance); opening balances are first-wins; supplier payments keep `purchase_order_id` only when the PO exists locally (POs still do not replicate; `po_number` rides in the payload). Clippy line limit: supplier-payment payload/PO lookup extracted to helpers.
- Tests: storage emit + two-terminal apply sequence (convergence to a 3000 outstanding, re-apply no-op, opening first-wins, ghost-customer skip), cloud materialization + rejection cases.
- Gates: fmt clean; **518 workspace tests passed** (domain 170, storage 207+5, desktop 65, bridge 9+37, cloud 25); clippy core (lib targets) `-D warnings` clean. Android untouched this slice (70 tests stand from P1-10). Daybook expenses, stock transfers and promise orders still emit nothing (Phase C2 candidates).

## 2026-12-16 (P1-10 Android split tenders + held bills)
- Bridge: `GET/POST/DELETE /v1/held-bills` under **Bill** permission, reusing the storage `held_bills` rows shared with the desktop counter (label trimmed by storage, domain draft validated, payload/line caps inherited; invalid draft -> 422, delete idempotent `{ok,deleted}`). The HTTP parser now accepts `DELETE` (bodyless, 16 KiB small-body cap) and the health test covers all three routes bearer-less. `route()` hit clippy's 100-line limit, so held-bill dispatch moved to a `held_bills_route` helper.
- Android: `SplitPayment` (unique modes, positive parts, exact-sum vs quoted payable, credit part needs a customer; first non-zero mode in cash/UPI/card/credit order is the headline mode) wired through quote/create `tenders` and the payment UI (per-mode amount fields with remaining/problem line; Complete disabled until the parts sum exactly). Held bills: hold with label -> list -> resume (re-quotes first, and only then deletes the parked copy, so a failed quote never loses it) or delete; drafts store medicine id + units only, names refilled from the fresh quote. Repeat last bill keeps a local SharedPreferences copy after a posted/queued sale, cleared on unpair and on pairing to a different desktop.
- Tests: bridge +1 (37), Android +12 (`SplitPaymentTest` 4, `HeldBillsTest` 7, `ApiClientTest` held-bill paths/body 1) = 70.
- Gates: fmt clean; **515 workspace tests passed** (domain 170, storage 205+5, desktop 65, bridge 9+37, cloud 24) and **70 Android unit tests passed**; clippy core (lib targets) `-D warnings` clean. Note: clippy `--all-targets` additionally flags 3 pre-existing B2 test-code lints in storage `sync.rs` (similar binding names, one 104-line test) �?" untouched by this slice.

## 2026-12-16 (P1-9 Phase B2 live financial materialization)
- Numbering: `format_invoice_number_with_code` in domain; `terminal_series_code()` in storage switches the series to `{prefix}-{CODE}/{FY}/{seq:04}` (e.g. `B1P1-POS-01/26-27/0001`) only when the branch has more than one terminal or remote sync is configured for this terminal — single offline terminals keep the plain series and printed output. Invoice payload extended with `customer_id`, patient address, prescriber name/registration, prescription number, fiscal year, invoice date, customer GSTIN, place of supply, channel, trade discount, commission and loyalty fields, plus stable per-line `id` and `schedule_code` (`#![recursion_limit = "256"]` in storage for the grown payload).
- Live invoice apply: id-guarded insert of invoice, lines (by payload line id) and tenders (single synthesized tender for legacy payloads), clamped batch decrement with `sale` movements, prescription rebuild, and exact commission/loyalty/credit entries when the doctor/customer are replicated locally; invoice numbers that collide with a local one append the origin terminal code. Re-apply reports `AlreadyApplied` and changes nothing (guarded by the invoice insert inside the applied-ledger transaction).
- Live customer-return and stock-audit apply: returns restock the batch, write the return + lines, and recompute ledger credit, loyalty and doctor commission reversals cumulatively from local state (verified for a half return of a 4-point bill: 200 paise credit, -2 points, negative commission row); audits set absolute counted on-hand and write local variance movements. Payloads missing a prerequisite, and structurally non-materializable legacy payloads, stay mirror-only so pull never stalls (found when a pre-B2 count test's toy invoice payload began hitting the new parser).
- Tests: 3 new storage tests (invoice all-effects + idempotent re-apply, terminal disambiguation of a colliding number, return→audit sequence), 1 domain numbering test, 2 billing tests (suffixed vs plain series, payload customer/line ids).
- Gates: fmt clean; **514 workspace tests passed** (domain 170, storage 205+5, desktop 65, bridge 9+36, cloud 24), 0 failed; clippy core `-D warnings` clean. Desktop gate had to be restarted (the earlier background run was lost and the old log showed an allocation-failure crash) after freeing rebuildable caches on D:; another session's full-workspace `target/plus-base` build was left untouched.

## 2026-12-14 (P1-9 Phase B1 live stock-in replication)
- Batches replicate as masters: every stock receipt (standalone `receive_stock` and each purchase-bill line via `upsert_received_batch`) emits `batch/create|update` in-transaction (master fields + cumulative `units_received`); `receive_stock` also emits `stock_receipt/create`. Sync envelopes only allow create/update/delete, so batch uses create/update by existence; the cloud store now treats a later master `update` for the same entity as validate+upsert instead of a conflict (financial entities stay immutable).
- Cloud migration 0007 `cloud_batches`: validates batch/receipt payloads (dates, non-negative/positive amounts) and upserts batches (`units_received` absolute, `received_on` earliest); stock receipts are envelope-only in the cloud.
- Pull apply: batch masters land by original ID (descriptive fields + cumulative received via `MAX`, `units_on_hand` untouched, skipped if the medicine hasn't replicated). Live stock effects: purchase bills insert bill+lines, create missing batches from line data, then increment on-hand with purchase movements — guarded by the bill insert so re-apply never double-counts (own events echoed back are already stopped by the event-id ledger check). Stock receipts increment the same way; supplier returns set absolute on-hand from the payload snapshot. If supplier/medicines aren't replicated locally yet, live apply skips and the bootstrap mirror remains the record (`units_received > 0` check on `batches` shaped the design: batch events carry the cumulative, financial applies move on-hand only). Cross-terminal stock is last-applier-wins in cursor order.
- Tests: cloud batch materialization + bad-expiry rejection + receipt pass-through; storage batch-master apply (on-hand untouched) and full purchase→receipt→supplier-return live sequence with re-apply idempotency; older count-based tests updated (purchase bill = 2 batch + 1 bill events; prepared() now yields medicine+batch+receipt+invoice = 4 pending). `remote_non_invoice_events...` needed the prerequisite guard (FK on supplier/medicine).
- Gates: fmt clean; **508 workspace tests passed** (domain 169, storage 200+5, desktop 65, bridge 9+36, cloud 24), 0 failed; clippy core `-D warnings` clean (added too-many-lines/arguments allows on the grown apply helpers and two long scenario tests).

## 2026-12-14 (P1-8 Phase A master-data replication)
- Storage emits full-snapshot sync events in the same transactions as master writes: `medicine/create` (incl. import and location/PTR `update`), `customer/create|update`, `supplier/create`, `doctor/create|update`.
- Cloud (migration 0006): validates snapshots with domain draft rules and stores `cloud_medicines`(+barcodes, replaced per update), `cloud_customers`, `cloud_suppliers`, `cloud_doctors` as upserts by tenant+id.
- Pull: masters apply into live tables by original ID (descriptive fields only; barcodes replaced per medicine with INSERT OR IGNORE so another local medicine's barcode is never stolen; customer phone / doctor registration collisions skip the apply). The existing pull gate (origin branch must exist locally) bounds where masters land.
- Tests: cloud materialization for all four masters (+bad GST/phone rejection), storage apply create→update for medicine, live apply + phone-clash skip for customers, supplier/doctor apply; two-client remote integration updated (medicine+invoice events). Six older count-based tests updated to filter by entity type now that master events are pending.
- Gates: fmt clean; **505 workspace tests passed** (domain 169, storage 198+5, desktop 65, bridge 9+36, cloud 23), 0 failed; clippy core `-D warnings` clean. One desktop backup test flaked on orphaned build-process file locks (killed strays; passes on re-run); D: filled mid-gate once more — freed rebuildable incremental caches.

## 2026-12-14 (P1-7 cloud hardening: DPAPI secrets, purchase projection, mirrors, auto-sync)
- Device secrets at rest: new `secret_store` (Windows DPAPI `dpapi:v1:` + base64; legacy plaintext loads and re-protects on next save; non-Windows prefixed fallback). `remote_sync_settings` save stores protected form, load decrypts transparently, and `record_remote_sync_result` compares decrypted secrets in Rust (DPAPI blobs are not equality-stable). 3 new tests (round-trip, raw-store contains no plaintext, legacy load + re-protect).
- Cloud: purchase bills now materialize (`cloud_purchase_bills`/`cloud_purchase_bill_lines`, migration 0005) with the existing domain validation; legacy single payment rows remain for payloads without tenders.
- Local pull: read-only bootstrap mirrors for customer returns, purchase bills and stock audits (migration 0047), idempotent by cloud event id alongside the existing invoice mirror.
- Conflict UI already existed (Sync screen list + Local/Remote/Merged resolve); verified mapping, no new code needed.
- Auto-sync: worker action 4 (push then pull, quiet when unconfigured) triggered at sign-in (after permissions apply) and by a 15-minute timer while signed in, sharing the existing busy guard; timer owned by `RemoteUiWorker` and stopped on drop.
- Gates: fmt clean; workspace check clean; **501 workspace tests passed** (domain 169, storage 196+5, desktop 65, bridge 9+36, cloud 21), 0 failed; clippy core `-D warnings` clean. One desktop backup test flaked once on a stray-process file lock from timed-out runs (orphan cargo/rustc killed; passes clean on re-run).

## 2026-12-14 (P1-6 trading & profit summary)
- Domain: `TradingReport`/`BranchTradingSummary`/`ExpenseCategoryTotal` (per-branch + consolidated; gross profit on the ex-GST taxable basis, margin in basis points).
- Storage: `trading_report(filter, actor)` (ViewReports) — net sales/GST net of credit notes, COGS from line costs (free units included) net of return reversals, purchases + ITC context, daybook expenses by category, net profit; consolidated row merges categories. `trading_report_csv` in the existing reports CSV shape. 1 new test with hand-checked figures (2 bills, full return of one, purchase bill, rent expense → net profit ₹127.57, margin 9943bp) plus auditor-forbidden.
- Desktop: Reports gains a **Trading & profit** tab (loaded with the shared report filter) and **Export trading CSV**.
- Boundary (documented): management summary only — no trial balance/balance sheet/bank reconciliation (DzyBills is not double-entry); customer/supplier payments are balance-sheet flows and excluded from profit.
- Gates: fmt clean; workspace check clean; **496 workspace tests passed** (domain 169, storage 192+5, desktop 65, bridge 9+36, cloud 20), 0 failed; clippy core `-D warnings` clean. Test runs split core/desktop to fit tool timeouts at `-j1`.

## 2026-12-13 (P1-5 phone stock audit + Bluetooth printing)
- Bridge: `GET /v1/medicines/{id}/batches` and `POST /v1/stock/audit` (ManageInventory; audit reuses the desktop `create_stock_audit` transaction dated today; unknown batch → 422). Route handler extraction kept `route()` under the clippy line limit. 1 new bridge test (batches list, variance posting, unknown medicine/batch, empty audit).
- Android audit: new **Stock audit** home flow — scan (stock mode) → batches with system quantities → counted units per batch into a basket (replace per medicine+batch+expiry) → one submission with variance confirmation. Unknown barcodes register through the existing P0-1 flow.
- Android printing: pure-Kotlin `EscPos` encoder mirroring the desktop byte layout (init/PC437, bold TOTAL, feed+cut, `₹`→`Rs.`, unsupported glyphs→`?`) with byte-exact JVM tests; bonded-printer picker on the posted-sale screen (remembered last printer, single-printer auto-print), `BLUETOOTH_CONNECT` runtime permission, SPP/RFCOMM write. Printers must be bonded in Android Settings first; desktop Bluetooth deferred; no physical printer validation (no hardware here).
- Gates: fmt clean; **495 workspace tests passed** (domain 169, storage 191+5, desktop 65, bridge 9+36, cloud 20), 0 failed; clippy core `-D warnings` clean; Android **59 unit tests passed**, lint clean, debug APK assembled.

## 2026-12-13 (P1-4 promise orders + substitutes)
- Domain: `PromiseOrderDraft` validation (name required, quantity 1..=9999, shared phone/text validators). 2 new tests.
- Storage: migration `0046_promise_orders.sql`; Bill-gated create (resolves medicine/customer links, auto-stores the best substitute), list (open first, newest within), fulfil (optional invoice number, transitions once), cancel; `find_substitutes` matches normalised generic name with strength/dosage equality when both sides carry them, in-stock unexpired only, best-stocked first. 3 new tests (matching fixture excludes wrong-strength, wrong-form and empty candidates).
- Desktop: Promise panel on Billing below Held bills — record form (medicine name doubles as barcode lookup, qty, customer name/phone with bill-field fallback), substitute hint in the report, Fulfil/Cancel per open promise; loads on entering Billing.
- Deferred: auto-matching promises on purchase receipt, phone promise UI, substitute auto-suggest inside the billing error path.
- Gates: fmt clean; workspace check clean; **494 workspace tests passed** (domain 169, storage 191+5, desktop 65, bridge 9+35, cloud 20), 0 failed; clippy domain/storage/cloud/bridge `-D warnings` clean.

## 2026-12-12 (P1-3 shortbook → purchase orders)
- Storage: new `shortbook` module — `shortbook()` lists active medicines with unexpired stock below a configured reorder level (level > 0), 30-day paid sales, last supplier + unit cost from the newest purchase bill (window-function query), nearest expiry, and suggested units = `max(level − on_hand, sold_30d)` (quantity rule A, approved by user). `create_shortbook_orders()` groups by last supplier and reuses `create_purchase_order` (notes “Auto-created from shortbook”); supplier-less items are reported skipped, per-supplier failures collected. Both require Purchase. 3 new tests.
- Desktop: Shortbook section on the Purchase orders tab (loads on entering the tab, Refresh + Create purchase orders buttons, grouped creation report, orders list refresh). Nothing is sent to suppliers automatically.
- Environment note: D: filled during the test gate (rustc `no space on device`); freed `target/debug/incremental` (10.6 GB, rebuildable) — gate target cache kept. Watch disk headroom on this machine.
- Gates: fmt clean; workspace check clean; **489 workspace tests passed** (domain 167, storage 188+5, desktop 65, bridge 9+35, cloud 20), 0 failed; clippy domain/storage/cloud/bridge `-D warnings` clean.

## 2026-12-12 (P1-2 split tenders)
- Domain: `TenderDraft` + `InvoiceDraft.tenders` (empty = legacy single mode; amounts > 0, unique modes, first tender = payment mode); `Receipt.tenders` printed per-tender when split (text + HTML). 3 new domain tests.
- Storage: migration `0045_invoice_tenders.sql` (backfills one tender per existing invoice); checkout resolves tenders, hard-validates the exact sum (`TenderMismatch` rolls back), stores rows atomically, posts only the credit portion to udhaar and checks wholesale credit limits against it; `InvoiceRecord.tenders` loaded on read paths. Returns allocate refunds across tenders proportionally with cumulative rounding (credit-ledger reversal follows the credit share); daybook cash sales/refunds and the payment-split report now total tenders.
- Cloud: payload carries `tenders`; validation enforces the sum/mode rules (legacy payloads still replay), materialization writes `cloud_invoice_tenders` (migration 0004) and skips the legacy single payment row for split payloads.
- Desktop: payment card gains a Split tender section (four amount fields + remaining indicator); credit tender requires a customer; held bills and Repeat last bill preserve/restore the split. Bridge accepts optional `tenders[]` on phone sales (Android UI still single-mode). New tests: storage split/mismatch/zero-payable, split return credit share, split daybook cash, bridge split sale, cloud split materialization.
- Gates: fmt clean; workspace check clean; **486 workspace tests passed** (domain 167, storage 185+5, desktop 65, bridge 9+35, cloud 20), 0 failed; clippy domain/storage/cloud/bridge `-D warnings` clean.

## 2026-12-12 (P1-1 persistent held bills + repeat last bill)
- Domain: `HeldBillDraft`/`HeldBillLineDraft` mirroring `InvoiceDraft` validation (delegates to it), 1–1000 lines, loyalty ≥ 0, payment-code check. 3 new tests.
- Storage: migration `0044_held_bills.sql`; `save_held_bill` (Bill permission, label trim/cap/default "Held bill", JSON payload ≤64KiB), `held_bills` (newest-first, ≤100, undecodable payload errors), `delete_held_bill` (branch-scoped bool). 3 new tests incl. auditor-forbidden on all three.
- Desktop: Hold now persists the cart snapshot (lines/discounts, customer/doctor by id, payment mode, place of supply, loyalty entry) and clears the counter; Held bills panel on Billing (loaded on entering Billing) with Resume — re-quotes FEFO at current stock/prices, restores fields, keeps the draft on any failure, consumes it on success — and Delete. **Repeat last bill** rebuilds paid units per medicine from the last invoice (free units excluded, discounts preserved) and re-quotes. Desktop paths are compile-verified; snapshot/resume logic lives in callbacks (no new desktop unit tests).
- Gates: fmt clean; workspace check clean; **476 workspace tests passed** (domain 164, storage 180+5, desktop 65, bridge 9+34, cloud 19), 0 failed; clippy domain/storage/cloud/bridge `-D warnings` clean.

## 2026-12-12 (P0-3 WhatsApp/SMS bill sharing + payment reminders)
- Domain: new `share` module — `whatsapp_share_url` (Indian mobile normalisation to `91…`, generic picker fallback, UTF-8 percent-encoding) and `payment_reminder_text`. 4 new tests (clippy doc/backtick + closure fixes applied).
- Desktop: Billing gains **WhatsApp bill** beside Print last bill and Customers gains **Remind on WhatsApp** in the Record-payment card. Receipt construction extracted from `print_receipt` into `completed_receipt` shared by print and share; links open via `cmd /C start`. Bill sharing uses the generic picker link (the invoice record carries no phone); reminders address the selected customer's recorded mobile and refuse zero balances.
- Android: pure-Kotlin `ShareLinks` mirror (normalisation, encoding, `smsto:` URIs, reminder wording identical to desktop) + 4 JVM tests; posted-sale screen gains WhatsApp/SMS/chooser share of the desktop receipt text; selected-customer section gains WhatsApp/SMS remind buttons when outstanding > 0.
- Boundary: no hosted WhatsApp Business API/SMS gateway, no bulk/scheduled reminders, no attachments — the operator reviews and sends from their own app.
- Gates: fmt clean; **470 workspace tests passed** (domain 161, storage 177+5, desktop 65, bridge 9+34, cloud 19), 0 failed; clippy domain/storage/cloud/bridge `-D warnings` clean; Android 53 unit tests passed, lint clean, debug APK assembled.

## 2026-12-12 (P0-2 purchase-bill file import: CSV/TSV/XLSX)
- Domain: new `purchase_import` module — synonym header mapping (name/qty/rate/mrp/batch/expiry required; manufacturer/barcode/free/gst/qty_basis/tax_type optional), ₹/Rs./comma-tolerant money via `Money::parse_rupees`, expiry ISO + DD/MM/YYYY + month forms, per-row errors collected while valid rows import, `QtyBasis` conversion with overflow checks. CSV record parser gained a delimiter parameter (medicine CSV unchanged). 5 new domain tests.
- Desktop: `load_purchase_import_file` (CSV/TSV text; XLSX/XLS/ODS via calamine `open_workbook_auto`, first sheet, date cells as ISO), exact-barcode/unique name+manufacturer matching, strips/boxes conversion via the master pack, and a purchasing-worker **Import bill file** action on the Purchase bill tab that adds matched lines to the existing draft (nothing posts at import) and reports unmatched names + row errors. Blank path creates/loads `%LOCALAPPDATA%\DzyBills\import\purchase-bill.csv` template. XLSX test fixture generated with openpyxl (`apps/desktop/tests/fixtures/purchase-bill.xlsx`).
- Boundary: PDF distributor bills are not imported (use the phone photo/OCR flow); ambiguous lines are listed for manual entry, never guessed.
- Gates (single-job gate environment, `CARGO_INCREMENTAL=0`, debug=0): fmt clean; workspace check clean; **466 workspace tests passed** (domain 157, storage 177+5, desktop 65, bridge 9+34, cloud 19), 0 failed; clippy domain/storage/cloud/bridge `-D warnings` clean. New dependency: calamine 0.40 (chrono feature) for XLSX/ODS reading. Desktop rustc OOMs under parallel debug builds on this machine — use `-j1` with debug=0 as in `docs/ui/verify-billing-pos.ps1`.

## 2026-12-12 (P0-1 scan parity: batch-number scan + unknown-barcode registration)
- Storage: `register_barcode` (ManageInventory, 6–20 alphanumerics, leading zeros kept, idempotent same-pair, `DuplicateBarcode` for another owner, audit `BARCODE_REGISTERED`) and `medicines_by_batch_number` (branch-scoped, exact batch, unexpired + on-hand only, expiry-ordered candidates with barcodes/pack). 3 new storage tests.
- Bridge: `POST /v1/barcodes/register`, `GET /v1/medicines/branch-search`, `POST /v1/scan/batch`; `DuplicateBarcode` maps to 409. 2 new bridge tests covering register→scan-found, idempotent repeat, conflict, 422, 401, branch search, and batch candidates.
- Android: `BatchScan` pure-Kotlin parser (labelled `Batch`/`B.No` + `EXP`/`Expiry` only; month-only expiry → month-end; unlabelled numbers never guessed), ApiClient/Requests/Models for the three endpoints, unknown-barcode registration UI on Sale+Stock, pack-photo batch read prefilling Stock batch/expiry, Sale batch-identify with candidate choice when a batch repeats across medicines. 6 new BatchScan tests + 1 ApiClient test. Scan-to-create a new medicine remains desktop-only.
- Gates: storage 3/3 new, bridge new test pass, Android unit tests + lint + debug APK pass. Physical-device camera/OCR runtime still unvalidated (no device attached).

## 2026-12-11 (Billing/desktop gate recovery)
- Fixed the remaining stale desktop initializers after the later schema/API
  additions: `PurchaseBillLineDraft.free_units`, `MobileBillDraftLine`
  free/discount/pack/GST fields, and `PurchaseBillLineRecord.free_units`.
- Applied workspace formatting, including the desktop timer call.
- Full seven-gate run against the current source: fmt clean; workspace check
  clean; **451 workspace tests passed** (0 failed); domain/storage clippy,
  cloud clippy, bridge clippy all clean; desktop build exit 0.
- Evidence: `.planning/billing-core-completion/verification-clean/` and
  `docs/ui/pos-runtime-build.stdout.txt`.
- Cloud invoice replay now groups a medicine's FEFO batch lines and uses the
  same cumulative discount rounding as local checkout; the 11/10-paise split
  regression passes. Cloud suite: 19 tests (3 auth, 5 HTTP, 11 store).
- Final native Billing capture is blocked: Windows refuses foreground activation
  for the background UI-automation process after 12 attempts. No screenshot was
  faked.
- Android offline sales/returns now use a WorkManager periodic worker (connected
  constraint, 15-minute minimum) plus a one-time request after queueing, pairing
  and app start. It reuses the same `client_sale_id`/`client_return_id` queue and
  keeps permanent rejections for manual review. Android unit tests **42 passed**;
  debug APK assembled. No physical Android device runtime check was possible.
- Accessibility pass: desktop grid rows expose a list-item role, selected
  buttons/nav announce their state, and table/billing selection retains keyboard
  activation. Android screen and section titles expose heading semantics.
  Added `docs/accessibility.md` with keyboard, screen-reader, contrast and
  verification boundaries. Desktop check and Android build/tests pass; no
  NVDA/TalkBack manual audit or WCAG claim is made.
- Font diagnosis: Windows is at 96 DPI, so this was not bitmap scaling. Slint's
  grayscale rasterizer made the UI's 11-13 px text visibly jagged. Raised the
  shared type scale to caption 13 / body 14 / strong 15 / heading 20 / total 30;
  removed every explicit 11 px label and kept dense numeric cells at 12 px.
  Fresh 1280x900 and 1180x820 Home captures are crisp; the window still fits
  both targets. Widened the account-name header allowance so the full signed-in
  identity is visible. The capture script later stops at the newer Billing
  grid's `S.No` label, which is unrelated to the font fix.
- Scaling check: with `SLINT_SCALE_FACTOR=1.25` at a 1600x1125 physical client,
  the same Home screen renders clear, larger text (`docs/ui/pos-home-125.png`).
  Type is in logical pixels, so 125/150/175% Windows scaling increases physical
  glyph size. The app still requires a 1180x820 logical client; a 1366x768 screen
  needs a separate responsive-layout pass. Custom scaling below 100% can still
  shrink glyphs below the safe physical size.

## 2026-12-11 (Purchase automation and back-office gaps)
- Mobile purchase review now captures the printed GST slab and intra/inter state,
  scheme free units, supplier discount, and strip/box pack basis. Dispensing units
  are converted from the mapped master or the printed pack; nothing is guessed.
  The old review path that silently posted 0% GST is removed.
- The OCR parser maps supplier tables by column header with a conservative
  right-to-left or aligned pass, and declines shifted rows. Evidence is persisted
  for free units, discount, pack size, quantity basis, GST and tax notation.
- Purchase lines store `free_units`: stock is received for all units while only
  paid units are payable and taxed. Cloud replay verifies the line total, GST
  split, tax and grand total.
- Upload retries are idempotent via a phone-persisted `client_upload_id`; a
  repeated request returns the original evidence. The confirmed purchase identity
  is stored with `posted`, so a restarted desktop can retry only the phone status
  acknowledgement and never post twice.
- Review corrections autosave per upload and are restored when the bill is
  reopened; posting, discarding or failure clears them.
- Customers add a one-time migrated opening balance and 0–30/31–60/61+ ageing,
  with payments settling oldest debts first.
- Gates: workspace **438 passed**; fmt clean; domain/storage/cloud/bridge clippy
  `-D warnings` clean. Physical scan/printer, GSTN and IRP acceptance remain
  external.

## 2026-12-11 (Screen force-close fixes)
- Moved invoice/IRP/e-way panels off the tall GST screen into a separate
  Invoice portals screen, removing Slint layout stack overflow.
- Removed `vertical-stretch` from Reports tab cards to stop the same layout
  recursion. All top-level screens and Masters sub-screens were click-tested
  without process exit.

## 2026-12-10 (General backlog, bootstrap mirror)
- Added a fail-safe, read-only bootstrap invoice mirror keyed by cloud event ID.
  It records accepted invoice headers and lines without touching live invoices,
  stock, customers or ledgers; re-pulls are idempotent.
- Boundary: master-data bootstrap, returns/purchases/stock-audit mirrors and
  merge policies remain unimplemented.

## 2026-12-10 (Backlog #9/#10 remaining slices)
- Added a tenant-wide in-transit stock valuation report with remaining units,
  cost, GST and MRP, plus CSV export from Transfers.
- Captured the Customers screen and documented it; selected-customer loyalty
  panel and offer/loyalty policy rules remain.
- Gates: storage valuation test pass; workspace count updated after full run.

## 2026-12-10 (Post-parity backlog #7, automatic queue sync)
- The Android queue now retries on app start when the desktop is reachable and
  when Android reports a newly available network, in addition to the manual
  sync button. Automatic failures stay silent and keep pending writes.
- Boundary: no OS background worker when the app is closed, no Bluetooth
  printing and no TLS terminator.
- Gates: Android tests pass; debug APK assembled.

## 2026-12-10 (Post-parity backlog #10, credit and statements)
- Credit-invoice returns now post a distinct `credit_return` customer-ledger
  entry for the credit-note total, reducing udhaar without appearing as cash or
  an account payment.
- Customer statements page in 100-entry blocks with `page`, `page_size` and
  `has_more`; the Customers screen shows the ledger with Previous/Next.
- Boundaries: no ageing report or opening-balance import; offers/loyalty retain
  their documented fixed-rate/scope limits.
- Native captures for Billing credit, Offers and Ledger landed under
  `docs/ui/phase10-*.png`. Customers (screen 17) and the selected-customer
  loyalty panel captures are still pending.
- Remaining #10 scope: offer thresholds/coupons/categories and loyalty
  expiry/tiering need explicit product rules; they were not invented.
- All customer returns with a customer now restore redeemed points and reverse
  earned points proportionally, not only credit returns. Credit returns allocate
  the invoice's loyalty discount proportionally; selection is re-found after
  payment refresh.
- Added regression coverage for a credit invoice, partial payment and later
  return producing a customer advance.
- Gates: workspace **422 passed** (storage 159, desktop 60); fmt/clippy clean.

## 2026-12-10 (Print media and UI cleanup)
- Removed the live native-RAM badge and its background working-set sampler.
- Print settings now choose Thermal, Dot matrix, A4 or A3. Thermal uses
  32/42/58 columns; dot matrix uses 80/132 fixed columns; A4/A3 generate an HTML
  invoice with optional shop logo and open it for the browser print dialog.
- Added shop logo path to print customization; A4/A3 test print opens a sample
  document. Inventory's Import medicines button now sits in a padded row.
- Gates: workspace **416 passed**; domain printing tests 16; debug EXE rebuilt
  and login smoke-tested against the isolated test profile.

## 2026-12-10 (Post-parity backlog #9, transfer completion)
- Transfers support per-line partial receipt with received/remaining progress;
  omitted lines receive zero and the header remains in transit until complete.
  Cancellation restores only unreceived units, so a short remainder cannot
  strand source stock. Migration 0039 backfills completed history.
- Destination masters copy source barcodes when absent. Transfer records now
  expose cost/MRP/GST valuation and an e-way threshold, and export a working
  stock-transfer/e-way Part-A JSON document.
- Boundary: no NIC e-way portal submission and no cross-branch in-transit
  valuation report.
- Gates: workspace **413 passed** (storage 153, desktop 60); transfer tests 5;
  fmt/core-clippy clean.

## 2026-12-10 (Post-parity backlog #8, encrypted scheduled backups)
- Backups optionally use chunked AES-256-GCM with no plaintext snapshot left
  behind. The key is DPAPI-protected locally and can be exported/imported as a
  portable recovery file; enabling encryption requires an export first.
- Daily/weekly startup scheduling, retention pruning and off-site folder copy
  landed. Restore accepts encrypted folders after decrypting with the local or
  recovered key.
- Boundary: PostgreSQL runtime/materialization remains unimplemented; off-site
  is a filesystem copy, not a network protocol.
- Gates: desktop backup tests pass (4).

## 2026-12-10 (Post-parity backlog #7, offline queue)
- Android persists unreachable/server-failed sales and returns in a private
  AtomicFile queue, capped at 50. Payloads retain `client_sale_id` /
  `client_return_id`; replay uses the desktop idempotency records. Home shows the
  pending count, **Sync pending sales/returns**, and a Discard action per write.
  The queue is cleared on unpair or tenant/branch re-pair; sync continues past
  rejected items instead of letting one block the rest.
- Boundary: manual sync only; no automatic background worker. Bluetooth printing
  and the TLS terminator remain.
- Gates: Android **42 tests passed**; debug APK assembled.

## 2026-12-10 (Post-parity backlog #6, print diagnostics)
- Print settings replaces the single test action with **Test receipt** and
  **Test label**. The label test renders the selected TSPL or ZPL language at
  the configured size and sends it through the current Windows/network raw path.
- Boundary: no physical thermal or label printer is attached, so alignment,
  cutter, drawer pulse, code page, gap/media calibration and ZPL/TSPL firmware
  behaviour remain unvalidated on hardware.
- Gates: desktop compiles; no hardware output claimed.

## 2026-12-10 (Post-parity backlog #5, e-invoice cancel)
- IRP cancel now posts a GSP CANCEL action for an already submitted IRN with
  reason code 1-4 and optional remark; attempts are stored in `irp_actions`.
  GST screen adds reason/remark and **Cancel e-invoice**.
- Direct NIC IRP authentication/encryption/CMS signing is deliberately not
  faked; it still requires NIC credentials and the certified crypto contract.
- Gates: targeted storage test passed; core fmt/clippy clean; desktop compiles.

## 2026-12-10 (Post-parity backlog #4, GSTR-9C)
- GSTR-9C working reconciliation compares audited turnover/CGST/SGST/IGST/ITC
  saved per financial year with local GSTR-9 net totals and exposes per-line
  differences in JSON/CSV. GST screen adds audited-value fields, save and export.
- Boundaries: not a portal-schema GSTR-9C; no audited P&L expense/income
  reconciliation and no GSTN acceptance.
- Gates: workspace **409 passed** (domain 144, storage 151, desktop 58,
  bridge 29); fmt clean. Slint screen not visually smoke-tested.

## 2026-12-10 (Post-parity backlog #4, e-way actions)
- E-way cancel and Part B update now post GSP actions for an already submitted
  bill. Cancel validates reason code 1-4 and a printable remark; update reuses
  saved transport values. Attempts and raw responses land in `eway_actions`.
- GST screen adds reason/remark fields plus **Cancel e-way** and **Update Part B**
  beside portal submission.
- Boundary: direct NIC encryption/certification and GSTN/offline-utility
  acceptance remain; GSTR-9C is still pending.
- Gates: workspace **409 passed** (domain 144, storage 151, desktop 58,
  bridge 29); fmt and core-crate clippy clean; desktop compiles. Slint screen not visually smoke-tested.

## 2026-12-10 (Post-parity backlog #7, part 1)
- Phone returns/cancel landed: bridge `GET /v1/sales/lookup` and idempotent
  `POST /v1/returns` restore stock and issue the desktop credit note once;
  `client_return_id` replays the original response. Android adds invoice lookup,
  returnable-line selection, units/reason, and credit-note confirmation.
- Boundaries: no offline sale/return queue, Bluetooth printing or TLS terminator;
  phone cancel is represented as a full/partial customer return, not invoice
  cancellation. Gates: workspace **409 passed** (domain 144, storage 151,
  bridge 29); Android **42 passed**; debug APK assembled; fmt/clippy clean.

## 2026-12-09 (Post-parity backlog #6)
- TSPL2 and ZPL II label renderers landed with validated 20-120 mm label
  sizes. Print settings choose SVG/TSPL/ZPL; text-file delivery writes
  .tspl/.zpl, Windows/network delivery sends raw bytes with configured copies.
  Code 39 and human-readable fields are included.
- Boundary: no physical label/thermal printer validation; SVG remains the
  OS-dialog path. Gates: workspace **408 passed** (domain 144, storage 151);
  fmt/clippy clean; desktop build; Print settings screen smoke-tested.

## 2026-12-08 (Post-parity backlog #5)
- E-invoice IRP/GSP submission landed: per-branch endpoint + bearer token,
  INV-01 submission, stored IRN/acknowledgement/validity/signed QR, and signed
  QR SVG export. UI adds IRP config, submit and QR-save actions in top-level
  components. Direct IRP RSA/AES encryption and signing remain delegated to the
  GSP.
- Boundaries: no direct IRP certification, retry/cancel or signed-QR validation.
  Gates: workspace **407 passed** (domain 143, storage 151); fmt/clippy clean;
  desktop build; GST and Ledger screens smoke-tested.

## 2026-12-08 (Post-parity backlog #4, part 7)
- E-way portal adapter landed: per-branch HTTPS GSP/middleware endpoint + bearer
  token, NIC-style payload submission with Part B, response parsing for e-way
  number/date/validity, and persisted attempts in `eway_submissions`. UI adds
  save-config and submit actions. Direct NIC RSA/AES auth remains delegated to
  the GSP; token is local SQLite data.
- Boundaries: no direct NIC certification/encryption, cancel/update or validity
  retry. Gates: workspace **407 passed** (domain 143, storage 151); fmt/clippy
  clean; desktop build; GST and Ledger screens smoke-tested after the UI split.

## 2026-12-08 (Post-parity backlog #4, part 6)
- E-way Part B capture landed: GST screen accepts transporter ID, vehicle number,
  distance and an optional transport document number/date pair, normalizes and
  validates them, persists per branch/invoice in `eway_transports`, reloads
  saved values, and emits NIC-style `draft:false` JSON. Empty transport still
  emits a marked Part A draft. B2C URP uses the invoice place-of-supply state,
  not the seller state.
- Boundaries: no e-way portal submission.
  Gates: workspace **407 passed** (domain 143, storage 151); fmt/clippy clean;
  desktop build; GST and Billing screens smoke-tested.

## 2026-12-08 (Post-parity backlog #4, part 5)
- IGST/B2CL sales landed: billing accepts a place-of-supply state code (or the
  B2B customer GSTIN state), splits inter-state tax as IGST, stores IGST on
  invoices/lines/returns, and shows it on receipts and the GST screen. GSTR-1
  emits B2B IGST, INTER B2CS and B2CL above ₹2.5 lakh; GSTR-3B/9, the GST screen and cross-branch
  GST report include IGST. E-way bill NIC-style part-A drafts are generated for
  ₹50,000+ invoices. Cloud/materialized invoices carry IGST.
- Boundaries: no e-way Part B transport capture or portal submission; no
  export/SEZ or bill-to/ship-to. Gates: workspace **407 passed** (domain 143,
  storage 151); Android 41; fmt/clippy clean; desktop build and billing screen
  exercised. Capture: `docs/ui/set11-igst-billing.png`.

## 2026-12-08 (Post-parity backlog #4, part 4)
- GSTR-9 working annual summary landed: any date inside a FY selects the full
  1 April–31 March period; exports JSON/CSV with gross outward, customer credit
  notes, net outward, purchase ITC, rate-wise and month-wise rows. GST screen
  has a GSTR-9 button; mixed-FY ranges are rejected.
- Boundaries: no GSTN schema validation, GSTR-9C, tax-paid ledger, prior-year
  carry-forward or portal acceptance. Gates: workspace **406 passed** (domain
  143, storage 150); Android 41; fmt/clippy clean; desktop build exit 0.

## 2026-12-07 (Post-parity backlog #4, part 3)
- GSTR-2B/2A purchase reconciliation landed: portal JSON parser accepts 2B and 2A
  shapes, `data` wrappers, item-level or document-level tax, amendments and
  supplier credit/debit notes (credit notes net out portal ITC). Reconciliation
  matches supplier GSTIN+invoice across all branch bills, labels cross-period
  matches, limits missing-in-portal rows to the selected month, reports
  mismatches/missing GSTIN/notes/ITC review, and exports CSV. UI: GST screen path
  import, summary and reconciliation table.
- Boundaries: no GSTN statement download or archive; GSTR-9, IGST/B2CL and
  e-way bill remain. Gates: workspace **404 passed** (domain 142, storage 149);
  Android 41; fmt/clippy clean. Capture: `docs/ui/set10-gstr2b-reconciliation.png`.

## 2026-12-07 (Post-parity backlog #4, part 2)
- Purchase GST/ITC capture landed: each purchase line records a pre-GST taxable
  cost plus GST rate and intra/inter state; tax is computed on top for input
  CGST/SGST/IGST while stock/COGS keeps the pre-GST cost. Bills store taxable,
  tax and grand totals and snapshot supplier GSTIN. GSTR-3B exports 4A ITC;
  the day book and dashboard use the grand total for purchases. Desktop
  Purchasing has GST rate and tax-type controls above Add.
  Gates: fmt/clippy clean; workspace **396 passed** (domain 135, storage 148);
  Android 41.
- Still pending: GSTR-2B/2A reconciliation, GSTR-9, IGST/B2CL sales, portal
  acceptance and e-way bill. Mobile purchase review currently records zero
  purchase GST.

## 2026-12-07 (Post-parity backlog #4, part 1)
- GSTR-1 portal shape landed: `version`, `gstin`, `fp`, `gt`/`cur_gt`, B2B,
  `b2cs` with `sply_ty`, credit-note sections, and split `hsn_b2b`/`hsn_b2c`
  rows. Added a pinned third-party GSTR-1 draft-07 schema mirror and tests for
  B2B, B2C and HSN shapes. This is not proof of GSTN acceptance; ITC/2B/9,
  IGST/B2CL and e-way bill are still pending.
  Gates: fmt/clippy clean; workspace **393 passed** (domain 134); Android 41.

## 2026-12-06 (Post-parity backlog #3)
- Wholesale pricing landed: per-medicine pre-GST PTR grossed up by the product
  GST slab, actual batch MRP preserved for display, account trade discount and
  offers still compound, units/strips/boxes quantity conversion, wholesale
  minimum-order enforcement, invoice `price_source` snapshots, and a GST
  wholesale revenue/cost/margin card.
  Gates: fmt clean; clippy domain/storage exit 0; workspace **392 passed**
  (domain 133, storage 146); Android 41.

## 2026-12-06 (Post-parity backlog #2)
- Phone doctor attribution landed: bridge `GET /v1/doctors/search`, optional
  `doctor_id` on sales, Android doctor search/selection, and invoice posting
  through `create_invoice_with_doctor` so master name/registration and referral
  commission apply; invalid/inactive doctor IDs map to HTTP 422. Android unit
  tests **41 passed**; debug APK built.
  Gates: fmt clean; clippy bridge/domain/storage exit 0; workspace **389 passed**
  (bridge 4, domain 133, storage 143, desktop 58).

## 2026-12-06 (Post-parity backlog #1)
- Added doctor-wise sales/GST to the GST report and CSV: doctor, registration,
  bill count, taxable, CGST, SGST and total; unattributed bills group as the
  walk-in row. GST totals/rates/HSN/doctor sections now all filter by the
  snapshotted `invoice_date`.
  Native capture: `docs/ui/set10-doctor-gst.png`.
  Gates: fmt clean; clippy domain/storage exit 0; workspace **388 passed**,
  domain **133**, storage **143**, desktop **58**.

## 2026-12-06 (Set 10)
- Set 10 landed: retail/wholesale customer accounts, account-wide trade discount
  in quote/checkout (combined with line/offer discounts), optional credit limits
  enforced on Credit bills, invoice channel/trade snapshots, customer master
  fields/table, billing wholesale badge and automatic requote. Native capture:
  `docs/ui/set10-wholesale.png`.
  Gates: fmt clean; clippy domain/storage `-D warnings` exit 0; workspace **387
  passed**, domain **133**, storage **142**, desktop **58**.
- Trade discount compounds after the selected percent/buy-get offer (5% trade +
  10% offer = 14.5%); verifies quote and invoice agree.
- Boundary: no per-product PTR/wholesale price list, strip/box or carton billing,
  minimum-order rules, separate wholesale invoice series, margin report, or
  e-way bill. Credit limits apply only to Credit bills.

## 2026-12-06 (Set 9)
- Set 9 landed: invoice recipient-GSTIN/place-of-supply snapshots, one-month
  GSTR-1 working JSON+CSV with B2B, intra-state B2CS, CDNR/CDNUR credit notes and
  HSN; GSTR-3B outward summary net of credit notes; offline INV-01 e-invoice JSON
  and deterministic IRN hash. Native capture: `docs/ui/set9-einvoice.png`.
  Gates: fmt clean; clippy domain/storage `-D warnings` exit 0; workspace **385
  passed**, domain **133**, storage **140**, desktop **58**.
- Invoice date is snapshotted from the local business date; statutory reports use
  it instead of UTC `created_at`. Out-of-state B2B invoices are blocked from
  GSTR/e-invoice export rather than emitting invalid intra-state POS.
- Boundary: intra-state only (B2CL empty, no IGST/SEZ), no purchase ITC, no
  portal schema validation, no IRP submission/acknowledgement or signed QR.

## 2026-12-06 (Set 8)
- Set 8 landed: rack/bin medicine locations with location editing, immutable MRP
  history on receipt/purchase/transfer-in, and inter-branch transfers that deduct
  FEFO lots at send, receive into a destination master/batches, cancel/restore,
  and list incoming/outgoing with batch detail. Native captures at 1280×900 are
  in `docs/ui/set8-*.png`.
  Gates: fmt clean; clippy domain/storage `-D warnings` exit 0; workspace **379
  passed**, domain **130**, storage **137**, desktop **58**.
- Initial Inventory now loads the selected medicine's location/MRP detail, so
  Save location cannot overwrite a stored rack/bin with blank inputs; the
  selection resets after transfer reloads, destination matching includes
  manufacturer, and duplicate medicine choice labels are disambiguated by
  manufacturer/occurrence so selection cannot load the wrong master.
- Boundary: no partial receive, barcode copy, transfer GST/e-way document, or
  cross-branch in-transit valuation report. Send/receive/cancel are covered by
  storage tests; the UI capture shows list/detail and the seeded MRP panel.

## 2026-12-05 (Set 7)
- Set 7 landed: branch doctor master with council registration and 0–50%
  referral rate, Billing Referral picker that snapshots the master name/
  registration, taxable-value commission posted inside the invoice transaction,
  proportional commission reversal on customer returns, all-time earned/paid/
  outstanding summaries, and cash/bank/UPI payouts with audits.
  Gates: fmt clean; clippy domain/storage `-D warnings` exit 0; workspace **372
  passed**, storage **134**, desktop **57**.
- Native captures: `docs/ui/set7-doctors.png` (master, commission summary) and
  `docs/ui/set7-billing-referral.png` at 1280×900 from an isolated fixture.
- Boundary: no doctor-wise GST/sales report, no phone-sale doctor attribution,
  no back-dated payouts; the form-save/payout UI path is covered by Rust tests,
  not a scripted click-through. The Home "Start/Resume bill" route now calls
  `load-doctors()` before Billing and is statically verified by the desktop
  build; the captured screenshot proves the route, while UI Automation cannot
  list a collapsed Slint `Choice`'s model items.

## 2026-12-05 (Set 6)
- Set 6 landed: signed day book, cash/bank/UPI expenses, cash
  reconciliation with opening/counted/variance and a frozen saved snapshot, plus
  post-sign-off locking.
  Gates: workspace **366 passed**, desktop **57 passed**, storage **132 + 5
  integration**.
- Boundary: account receipts and non-cash returns are not treated as drawer cash;
  no native Ledger screenshot.

## 2026-12-05 (Set 5)
- Set 5 landed: `VACUUM INTO` snapshots with manifests, read-only validation,
  staged restore, restart application with pre-restore retention and WAL/SHM
  rollback, and the admin Backup screen. Gates: workspace **360 passed**,
  desktop **57 passed**, storage **129 + 5 integration**.
- Boundary: database-only backup; no phone evidence/images or generated files,
  no schedule/encryption/off-site copy, no native file picker.

## 2026-12-05 (Set 4)
- Set 4 landed: idempotent phone sale posting (`POST /v1/sales`) and quote,
  customer search with points, cashier-capable bridge permissions, and an Android
  cart/quote/payment/receipt screen.
- Gates: bridge **28 passed**, Android **40 passed**, Android lint **0 errors /
  11 warnings**, debug APK built; workspace Rust suite **356 passed**.
- Boundary: no phone/emulator attached; real LAN sale and new checkout layout not
  runtime-tested.

## 2026-12-05 (Set 3)
- Set 3 landed: percent and buy-get offers in Masters → Offers, automatic
  best-offer application in quote/checkout, FEFO free units excluded from
  totals/GST and returns, loyalty earn/redeem with signed ledger, receipt and
  cloud fields, a cloud free-only batch regression test, and a storage test that
  free scheme units are not refundable. Gates: fmt clean,
  workspace **353 passed**, clippy domain/storage/cloud/bridge exit 0.
- Verification boundary: native screen 18/loyalty screenshots not captured.
- Next: Set 4 phone sales terminal.

## 2026-12-05
- Set 2 landed: direct ESC/POS receipts over the Windows spooler or TCP 9100,
  with destination settings, cut/cash-drawer controls, test print, and
  auto-print integration. Text-file mode remains the default and keeps Notepad.
  Labels remain Code 39 SVG. Gates: fmt clean, workspace **338 passed**, clippy
  domain+storage exit 0. Verification boundary: no physical printer attached;
  Windows spooler is compile-only and network raw printing was tested against a
  loopback TCP listener only.
- Set 1c landed in `2039a67`, completing Set 1: Billing's **Credit** mode shows a
  customer search (`Name · mobile · owes ₹X`, at most eight), refuses to save
  without a selection, posts invoice + ledger atomically, then clears the picker
  and refreshes the Masters list.
- Added `credit_invoice_without_a_customer_posts_no_ledger_entry` to pin the
  storage-layer permissive behavior that keeps older callers working.
- Gates: fmt clean, workspace **329 passed**, clippy (domain+storage, cloud,
  bridge) exit 0, graph 5,9xx nodes refreshed.
- Still outstanding for Set 1: native capture of screen 17 and the Billing credit
  block — no visual proof yet.
- Set 1b landed in `b0ab72d`: screen 17 **Masters → Customers**, gated by the
  `Bill` permission. Customer table (name, phone, outstanding, status), edit card
  (name/phone/address/GSTIN), payment card disabled until a row is selected, list
  refreshed at startup and after each save or payment.
  Desktop builds clean; 51 desktop tests and 328 workspace tests pass; fmt and
  all three clippy gates exit 0.
- Fixed a line-ending inconsistency: `apps/desktop/ui/main.slint` was CRLF in the
  working copy while the index stored LF, so it was rewritten from the index to
  keep the tree uniform.
- Not yet done: native capture of screen 17.

## 2026-12-04
- Established a Git baseline (`9e4c805`) after finding the project had no
  repository at all; added `.gitattributes` (`* text=auto eol=lf`) because
  `core.autocrlf=true` would have rewritten every LF source on checkout.
- Verified the billing-core plan end to end: fmt clean, 328 workspace tests
  pass, clippy `-D warnings` clean for domain+storage/cloud/bridge,
  `build-desktop` exit 0.
- Set 1 (customers + udhaar ledger) backend landed in `bf6c67f`:
  migration 0016, domain customers module, storage CRUD/search/payment/statement,
  credit-invoice ledger posting inside the invoice transaction, docs.
  Tests: domain 96 → 106, storage 113 → 121.
- Self-inflicted incident: a PowerShell bulk edit read `main.rs` as ANSI and
  re-encoded its `₹`, `—`, `…`, `·` characters, breaking two desktop tests.
  Restored the file from the baseline commit and re-applied the two intended
  lines with the edit tool. Nothing else was affected.

## 2026-11-30
- Loaded Rust coding, TDD, planning, brainstorming, and graphify guidance.
- Read domain/storage billing, inventory, printing, returns, access, migrations, cloud materialization, and call-site references.
- Created the persistent implementation plan and findings.
- Next: add red tests before production changes.
