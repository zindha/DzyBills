# Parity plan: DzyBills vs Localwell / ShopAid / Marg

## Goal
Reach feature parity with TN pharmacy POS incumbents in ten sequential sets while
preserving the low-memory native architecture (single Rust process, Slint UI,
embedded SQLite, no browser engine). Each set lands green gates plus docs before
the next starts.

## Sets

| # | Set | Status |
|---|-----|--------|
| 1 | Customers master + credit (udhaar) ledger + outstanding/statements | **Functional** — backend/UI landed; native capture of screen 17 and the Billing credit block still pending. |
| 2 | Thermal receipt printing (ESC/POS) + label printing | **Functional** — ESC/POS and TSPL2/ZPL label commands over Windows spooler/network 9100; physical hardware verification pending. |
| 3 | Offers / schemes / free quantity / loyalty | **Functional** — percent/buy-get offers, free stock units, loyalty earn/redeem, receipt/cloud fields; native visual capture pending. |
| 4 | Phone as sales terminal (LAN bridge `POST /v1/sales`) | **Functional** — Android cart/quote/payment/receipt, idempotent sale and return posting; device runtime validation pending. |
| 5 | Backup / restore | **Functional** — consistent snapshot, validated staging, restart apply, rollback, and admin screen; manual paths only. |
| 6 | Day book, expenses, cash reconciliation | **Functional** — signed day book, expenses, expected/counted drawer and variance; native capture pending. |
| 7 | Doctor master + referral commission | **Functional** — master screen, desktop and phone attribution, taxable-value commission, return reversal and payouts; native captures landed. |
| 8 | Inter-branch stock transfer, rack/bin, MRP history | **Functional** — FEFO send, in-transit receive/cancel, destination master creation, rack/bin, immutable MRP history; native capture landed. |
| 9 | GSTR-1/3B exports, e-invoice/IRN | **Functional** — GSTR-1 with B2B/B2C/B2CL/IGST, GSTR-3B CGST/SGST/IGST, credit notes, snapshot GST identity, offline INV-01/IRN, GSTR-2B/2A reconciliation, full-FY GSTR-9, e-way Part B/document capture and GSP portal submission; GSP e-way/IRP submission; direct NIC/IRP encryption/certification pending; working GSTR-9C reconciliation landed. |
| 10 | Wholesale / distributor mode | **Functional** — wholesale accounts, pre-GST PTR, trade discount, credit limits, minimum order, pack/carton quantities, channel snapshots and margin report. |

## Post-parity backlog (10)

| # | Initiative | Status |
|---|------------|--------|
| 1 | Doctor-wise sales/GST report | **Done** — GST screen and CSV; native capture landed. |
| 2 | Phone/tablet doctor attribution and referral commission | **Done** — doctor search endpoint, Android selection, invoice-with-doctor posting. |
| 3 | Wholesale PTR, pack/carton, minimum order, margin report | **Done** — pre-GST PTR gross-up, units/strips/boxes, minimum order, wholesale margin card. |
| 4 | Portal-valid GSTR-1, ITC/2B/9, IGST/B2CL, e-way bill | **In progress** — GSTR-1 schema-shaped; pre-GST purchase ITC, GSTR-3B 4A, GSTR-2B/2A reconciliation, GSTR-9, IGST/B2CL, local e-way Part B/document capture, GSP e-way submission and e-way cancel/Part B update landed. Direct NIC encryption/certification and GSTN/offline-utility acceptance remain; working GSTR-9C reconciliation landed. |
| 5 | E-invoice IRP submission, acknowledgement and signed QR | **Functional** — GSP/middleware submission stores IRN/ack/signed QR, saves QR SVG and cancels via GSP; direct IRP encryption/signing remains a boundary. |
| 6 | Physical ESC/POS validation and TSPL/ZPL label languages | **Partial** — TSPL2/ZPL renderers, raw delivery and receipt/label test actions landed; physical printer validation still requires hardware. |
| 7 | Phone terminal hardening: device validation, returns/cancel, offline queue, Bluetooth, TLS terminator | **Partial** — idempotent returns/cancel and an offline queue with manual plus connectivity-triggered sync landed; OS background retry, Bluetooth printing and TLS terminator remain. |
| 8 | Backup schedule/encryption/off-site and cloud/PostgreSQL materialization | **Partial** — encrypted snapshots, DPAPI key with portable recovery export/import, daily/weekly startup schedule, retention and off-site folder copy landed; PostgreSQL runtime/materialization remains pending. |
| 9 | Transfer partial receive, barcode copy, valuation/GST/e-way | **Functional** — per-line partial receipt with received/remaining tracking, remainder-only cancellation, barcode copy, cost/MRP/GST valuation, e-way threshold and working Part-A document export landed; portal e-way submission and cross-branch in-transit valuation report remain. |
| 10 | Day book/offers/loyalty residual rules, customer statement paging, remaining native captures | **Partial** — credit-return ledger reversal, loyalty-preserving returns, 100-entry statement paging with a Customers ledger view, and native Billing-credit/Offers/Ledger captures landed; Customers (screen 17) and the selected-customer loyalty panel captures remain. Offer thresholds/coupons/categories and loyalty expiry/tiering still require product rules. |

## Set 10 detail

Landed from the Set 10 implementation:
- `0025_wholesale.sql` — customer account type, trade discount and credit limit;
  invoice channel and trade-discount snapshots.
- Domain — wholesale customer kind and discount/limit validation.
- Storage — wholesale trade discount combined with line/offer discounts in quote
  and checkout; credit-limit enforcement on Credit bills.
- UI — customer account type/trade/limit fields and table columns; billing
  wholesale badge and automatic requote after customer selection.

Boundaries: no per-product PTR list, box/carton billing, minimum-order rules,
separate wholesale series, margin report, or e-way bill. See `docs/wholesale.md`.

## Set 9 detail

Landed from the Set 9 implementation:
- `0023_gst_identity.sql` — invoice customer-GSTIN and place-of-supply snapshots,
  backfilled from customer/branch masters.
- Domain — GSTR-1/3B reports, JSON/CSV rendering, credit-note sections, IRN hash
  and INV-01 JSON.
- Storage — month-scoped GSTR-1/3B data net of credit notes, and e-invoice inputs.
- UI — GST screen GSTR-1/GSTR-3B exports and invoice-number e-invoice/IRN
  generation with saved local JSON.

Boundaries: inter-state IGST and B2CL are supported; purchase ITC is captured for
GSTR-3B 4A and GSTR-2B/2A reconciliation is file-import only, with no GSTN download
or statement archive. GSTR-9 is a working annual summary, not a schema-validated
filing; no GSTR-9C, portal schema acceptance, IRP
submission/acknowledgement, signed QR, or direct NIC portal certification.

## Set 8 detail

Landed from the Set 8 implementation:
- `crates/storage/migrations/0022_transfers_locations_mrp.sql` — medicine
  rack/bin, `mrp_history`, transfer counters/headers/lines, and transfer
  movement kinds.
- `crates/domain/src/transfers.rs` — transfer draft validation and statuses.
- Storage — FEFO send, receive with destination master creation, cancel/restore,
  branch-scoped listing/detail, MRP observations on receipt/purchase/transfer-in,
  and location updates.
- UI — Inventory location column/location save/MRP history; Transfers screen with
  destination/medicine cart, batch detail, receive and cancel actions.

Boundaries: no partial receive, barcode copy, transfer GST/e-way document, or
cross-branch in-transit valuation report. See `docs/stock-transfers.md`.

## Set 7 detail

Landed from the Set 7 implementation:
- `crates/storage/migrations/0021_doctors_commission.sql` — `doctors`,
  `invoices.doctor_id`, signed `doctor_commission_entries`, and `doctor_payouts`.
- `crates/domain/src/doctors.rs` — draft validation, 0–50% rate limit,
  integer commission rounding, payout modes and summaries.
- Storage — doctor CRUD with branch-scoped unique registration, all-time
  earned/paid/outstanding summaries, payouts and audits.
- Billing — `create_invoice_with_doctor` snapshots master name/registration and
  writes commission inside the invoice transaction; returns post the negative
  commission row.
- UI — Masters → Doctors table, edit form, commission summary and payout card;
  Billing Referral picker over active doctors.

Boundaries: no back-dated payouts.
Doctor-wise sales/GST is available on the GST screen. Native Doctors and
Billing-referral captures are in `docs/ui/set7-*.png`.

## Set 1 detail

Landed in `bf6c67f`:
- `crates/storage/migrations/0016_customers.sql` — `customers`,
  `customer_ledger_entries`, `invoices.customer_id`.
- `crates/domain/src/customers.rs` — `CustomerDraft`, `CustomerLedgerKind`,
  `CustomerRecord`, `CustomerStatement`, `CustomerError`.
- `crates/storage/src/customers.rs` — CRUD, search, payment, statement,
  outstanding list, plus the shared credit-purchase ledger writer.
- `InvoiceDraft::customer_id` + `for_customer()`; credit invoices post to the
  ledger inside the invoice transaction.
- `docs/customers.md`; README bullet.
- Tests: domain 96 → 106, storage 113 → 121.

Remaining for Set 1:
1. Native capture of screens 17 and the Billing credit block + doc refresh.

Set 1c: Billing's **Credit** payment mode now shows a customer search
(`Name · mobile · owes ₹X`, up to eight), refuses to save without a selection,
posts the invoice and ledger entry together, then clears the picker and refreshes
the Masters list. Verified by the new
`credit_invoice_without_a_customer_posts_no_ledger_entry` storage test and the
full suite.

## Set 2 detail

Landed:
- `PrintOutput` (`text_file`, `windows_printer`, `network_printer`) plus
  `printer_name`, `network_host`, `network_port`, `cut_paper` and
  `open_cash_drawer` in `PrintSettings`; missing fields keep old defaults.
- `render_receipt_escpos` and `encode_receipt_escpos_text` in
  `crates/domain/src/printing.rs`: init, PC437, wrapped text, bold `TOTAL`,
  feed, optional drawer pulse and partial cut. `₹` becomes `Rs.`; unsupported
  glyphs become `?`.
- Windows raw spooler transport (`winspool` via `windows-sys`) and TCP 9100
  network transport; copies share one job/connection.
- Print settings **Delivery** card, printer/host/port fields, cut/drawer
  switches and a sample **Test print**.
- Billing print and auto-print follow the selected destination; text-file mode
  keeps the prior Notepad flow.

Label printing supports Code 39 SVG through the OS print dialog and direct
TSPL2/ZPL commands through the selected printer. Print settings add a **Test
label** action for the selected direct label language.

Verification boundary: no physical thermal printer was attached. The Windows
spooler path compiles and uses `winspool` raw jobs but has not printed on
hardware. The network path was exercised only against a loopback TCP listener
(two copies on one connection), not a real printer. Network connect and write
timeouts are 2 seconds so a dead printer does not hold the billing counter for
the OS default. `paper_width_chars` is a text wrap width, not millimetres: use
32 on 58 mm paper and 42 on 80 mm paper.


## Set 3 detail

Landed:
- Migration `0017_offers_loyalty.sql`: `offers`, `loyalty_entries`,
  `invoice_lines.free_units`/`offer_name`, and invoice loyalty columns.
- Domain `offers.rs` (percent and buy-get kinds, validation, free-unit math)
  and `loyalty.rs` (1 point per ₹100, ₹1 per point, redemption validation).
- Storage offer CRUD and the same active-offer selection in quote and checkout.
  The best estimated offer wins; percent never lowers a manual discount.
- Free units are allocated FEFO with paid units but excluded from line totals,
  GST, and returnable paid quantity; a return-after-scheme test pins that.
- `create_invoice_with_loyalty` stores earned/redeemed points, writes signed
  loyalty entries, posts the post-redemption payable to a credit account, and
  skips the credit ledger row when the payable is zero.
- Masters → Offers (screen 18), Billing free-unit display/offer label, customer
  points balance and redemption, loyalty payment row, receipt loyalty lines.
- Cloud payload/schema/validation: free units, discounts, loyalty totals, and a
  free-only batch test.
- Docs: `docs/offers-loyalty.md`.

Known limits: offers have no bill-threshold/coupon/category scope; loyalty has a
fixed earn/redeem rate and no tiering or expiry; free units are not refundable;
native screenshots of screen 18 and the loyalty panel were not captured.


## Set 4 detail

Landed:
- Migration `0018_mobile_sales.sql`: device/client-sale idempotency row with
  request hash, pending/posted state, invoice identity and stored response.
- Bridge `POST /v1/sales/quote`, `POST /v1/sales`, and
  `GET /v1/customers/search?q=`. Sale creation uses the existing
  `create_invoice_with_loyalty` checkout, so offers, free units, loyalty, GST,
  stock and prescription rules match the desktop.
- Replaying an identical `client_sale_id` returns the stored invoice response;
  a changed payload or still-pending reservation is 409. Invoice failures release
  the pending row; a crash after invoice commit leaves it pending rather than
  double-posting.
- Pairing/device management now requires Bill, and the bridge accepts an actor
  with Bill, Purchase or ManageInventory. Stock and purchase endpoints keep
  their stronger permissions.
- Android sale screen builds a local cart, requests a quote, searches customers
  with points/outstanding, selects cash/UPI/card/credit, redeems points, captures
  patient/prescriber details, posts the sale and renders the receipt text.
- Docs: `docs/mobile-companion.md`, `docs/mobile-bridge.md`, and Android
  verification.

Known limits: no phone-side returns/cancellation, no Bluetooth/thermal printer
integration, no offline queue, and no physical device/emulator validation of the
new checkout layout or real LAN sale. Purchase uploads still lack idempotency.


## Set 5 detail

Landed:
- Storage `backup_to` (`VACUUM INTO`) and read-only `inspect_backup` with
  integrity check, core-table check, schema version and row counts.
- Desktop timestamped backup folders with `backup.json`; latest-backup discovery.
- Restore validation rejects the live database path and sources with WAL/SHM sidecars, then stages under the app data root. Restart applies the
  staged database before opening it; the live database and WAL/SHM sidecars are
  renamed to a retained pre-restore copy, with rollback on rename failure.
- Admin **Backup** screen (19) with backup-now, path entry, staged summary,
  cancel and restart actions.
- Docs: `docs/backup-restore.md`.

Known limits: no schedule/retention/encryption/off-site copy, no phone evidence or
generated-output files in the snapshot, no native file picker, and no native
screenshot of screen 19.


## Set 6 detail

Landed:
- Migration `0019_day_book.sql`: `expenses` and one
  `daily_cash_reconciliations` row per branch/day.
- Domain `daybook.rs`: categories/modes, expense validation, signed day-book
  entries and a derived cash-reconciliation aggregate.
- Storage day book merges sales, customer returns, expenses, supplier payments,
  purchase bills and customer account receipts. Cash reconciliation counts cash
  sales, cash-invoice refunds, cash expenses and cash supplier payments only; a
  saved count freezes its components and variance so later events do not rewrite
  the audited comparison.
- Expenses and drawer counts are locked after pharmacist sign-off; both write
  audit events.
- Ledger screen: day-book table with expense delete, expense entry, opening and
  counted cash, expected/variance, note and save.
- Docs: `docs/day-book.md`.

Known limits: customer-payment tenders are not captured, so account receipts are
excluded from drawer cash; returns inherit the original invoice tender; no native
screenshot of the expanded Ledger screen.

## Decisions
- Outstanding is derived by summing signed ledger entries, never stored, so
  partial statements stay consistent and no reconciliation job is needed.
- `customer_id` is optional on `InvoiceDraft`; the Billing UI requires it for
  Credit, while storage keeps the older permissive call path so existing
  integrations are not broken.
- Credit ledger writes share the invoice transaction; a failed write rolls back
  the bill. A fully loyalty-redeemed credit bill skips the ledger row because
  the schema requires a positive amount.
- Free units are part of the dispensed batch line and its `units`, but not of
  paid totals, GST, or returnable quantity.
- Loyalty redemption is post-tax and reduces the payable only; GST stays on the
  pre-redemption tax invoice.

## Errors Encountered
| Error | Attempt | Resolution |
|---|---:|---|
| Double-`WHERE` in the customer list query | 1 | Moved the active filter to `AND is_active = 1`. |
| `StorageError` lacks `PartialEq` for test assertions | 1 | Used `matches!` / `is_ok()` instead. |
| `PaymentMode` unused in `customers.rs`, missing in `billing.rs` | 1 | Removed from one, imported in the other. |
| Bulk-edit script re-encoded `₹`, `—`, `…`, `·` in `main.rs` (CP1252 round-trip) | 1 | Restored `main.rs` from the baseline commit with `git checkout --` and re-applied the two `customer_id` lines with the edit tool. Lesson: never bulk-rewrite non-ASCII files through shell string APIs. |
| `OpenPrinterW` unresolved under `Win32_Graphics_Printing` | 1 | `windows-sys` gates it behind `Win32_Graphics_Gdi`; enabled that feature. |
| Network test refused the second copy | 1 | The test accepted one connection; the transport now writes all copies on one connection. |
| Drawer-pulse assertion failed through `from_utf8_lossy` | 1 | `0xFA` is not UTF-8; assert on the raw byte window instead. |

## Next Step
Set 7: doctor master and referral commission. Set 1 still needs native capture of
screen 17 and the Billing credit block; Set 3 needs native screen 18 captures;
Set 4 needs a real device/emulator pass for the Android checkout; Set 6 needs a
Ledger-screen capture.
