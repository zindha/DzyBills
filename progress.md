# Progress log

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
