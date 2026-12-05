# Progress log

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
