# Parity plan: DzyBills vs Localwell / ShopAid / Marg

## Goal
Reach feature parity with TN pharmacy POS incumbents in ten sequential sets while
preserving the low-memory native architecture (single Rust process, Slint UI,
embedded SQLite, no browser engine). Each set lands green gates plus docs before
the next starts.

## Sets

| # | Set | Status |
|---|-----|--------|
| 1 | Customers master + credit (udhaar) ledger + outstanding/statements | **Screen done** (`bf6c67f` backend, `b0ab72d` Masters page). Billing customer pick still pending. |
| 2 | Thermal receipt printing (ESC/POS) + label printing | Pending |
| 3 | Offers / schemes / free quantity / loyalty | Pending |
| 4 | Phone as sales terminal (LAN bridge `POST /v1/sales`) | Pending |
| 5 | Backup / restore | Pending |
| 6 | Day book, expenses, cash reconciliation | Pending |
| 7 | Doctor master + referral commission | Pending |
| 8 | Inter-branch stock transfer, rack/bin, MRP history | Pending |
| 9 | GSTR-1/3B exports, e-invoice/IRN | Pending |
| 10 | Wholesale / distributor mode | Pending |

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
1. Billing: pick a customer and choose the `credit` payment mode so the sale
   posts to their account.
2. Native capture of screen 17 + doc refresh.

Set 1b landed in `b0ab72d`: screen 17 (Masters → Customers) behind the `Bill`
permission, customer table with outstanding and status, edit card, payment card,
startup refresh, and per-action notices. Verified by a clean desktop build and
the 51-test desktop suite; it has not been captured natively yet.

## Decisions
- Outstanding is derived by summing signed ledger entries, never stored, so
  partial statements stay consistent and no reconciliation job is needed.
- `customer_id` is optional on `InvoiceDraft`; a credit bill without one keeps
  the legacy behavior instead of failing, which would have broken every existing
  caller at once.
- Credit ledger writes share the invoice transaction; a failed write rolls back
  the bill.

## Errors Encountered
| Error | Attempt | Resolution |
|---|---:|---|
| Double-`WHERE` in the customer list query | 1 | Moved the active filter to `AND is_active = 1`. |
| `StorageError` lacks `PartialEq` for test assertions | 1 | Used `matches!` / `is_ok()` instead. |
| `PaymentMode` unused in `customers.rs`, missing in `billing.rs` | 1 | Removed from one, imported in the other. |
| Bulk-edit script re-encoded `₹`, `—`, `…`, `·` in `main.rs` (CP1252 round-trip) | 1 | Restored `main.rs` from the baseline commit with `git checkout --` and re-applied the two `customer_id` lines with the edit tool. Lesson: never bulk-rewrite non-ASCII files through shell string APIs. |

## Next Step
Set 1c: add a customer picker to the Billing payment card so a `credit` sale
posts to the selected account, then capture screen 17 natively and start Set 2
(thermal ESC/POS printing).
