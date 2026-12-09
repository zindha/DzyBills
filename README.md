# DzyBills

Tamil Nadu-focused pharmacy POS and ERP foundation.

## Current slice

The current Step 3b slice provides:

- A Windows desktop shell built with Rust and Slint.
- A real-data Home dashboard with today's sales/bills/units/average, discounts/GST, payment split, returns and purchases, top five medicines, current stock valuation and separate expiry/out-of-stock counters. See [dashboard point-outs](docs/dashboard.md).
- Admin → Print settings with a permission-aware form, live sample receipt preview, 32/42/58-character wrapping, visibility/footer options, print copies and automatic printing. Delivery can stay a text file opened in Notepad, submit raw ESC/POS to a named Windows printer queue, or stream raw ESC/POS to a network printer on port 9100, with optional paper cut and cash-drawer pulse; a test print uses the sample. See [print customization](docs/print-customization.md).
- Desktop Mobile purchase review: inspect local page/OCR evidence, explicitly map and correct receipt lines, then approve a purchase post or discard with a reason, with duplicate and stale-status recovery. See [mobile review](docs/mobile-bridge.md#desktop-evidence-review-and-approved-posting-phase-2).
- First-run pharmacy onboarding and local sign-in.
- Tenant → branch → terminal identity creation.
- Local SQLite migrations through SQLx.
- Owner role assignment, audit logs, and pharmacist schema.
- Medicine master with GST/HSN classification, drug schedule, and strip/box pack conversion.
- Barcode registry and barcode lookup.
- Batch receipts that track expiry, landed cost, and MRP per dispensing unit.
- Printed-pack MM/YY expiry entry with calendar month-end conversion and Enter navigation for counter entry; see [expiry and keyboard entry](docs/pos-billing.md).
- FEFO stock allocation that skips expired batches.
- Stock movement ledger for purchases and sales.
- A modern inventory workspace with a search/scan toolbar, white medicine table with schedule, GST/HSN, stock, expiry and status columns, and a side receive-stock or new-medicine panel; add medicine, receive stock, barcode lookup and CSV import are preserved.
- A billing workspace with debounced name/barcode search, a real FEFO batch/expiry/rate POS grid, exact per-line percentage discounts, GST-inclusive pricing, CGST/SGST or IGST split by place of supply, whole-rupee rounding, and payment modes; see [Billing counter flow and screenshots](docs/pos-billing.md).
- Fiscal-year invoice numbering per branch and a stored invoice history.
- Optional customer, prescriber, and prescription details on each bill.
- Mandatory patient and prescriber details for Schedule H, H1, and X medicines.
- A prescription register with patient, prescriber, batch, and quantity history.
- Supplier returns that reduce stock and record `purchase_return` movements.
- Customer returns with credit notes, stock restoration, and `customer_return` movements.
- A branch-scoped customer master and a credit (**udhaar**) account ledger: credit-mode invoices post to the customer's balance in the same transaction, payments reduce it, and balances are derived by summing signed entries. Masters → Customers lists every account with its outstanding balance, edits master details, and records payments; Billing's Credit mode requires picking an account before the bill is saved. See [customers and credit](docs/customers.md).
- Time-bound offers and schemes: a Masters → Offers screen creates percent or buy-get offers per medicine or for all medicines, and Billing auto-applies the best active scheme. Buy-get free units are deducted from stock but never charged; totals and GST use paid units only. Loyalty adds 1 point per ₹100 paid, redeems at ₹1 per point after tax, prints the redemption and points on the receipt, and keeps a signed customer ledger. See [offers and loyalty](docs/offers-loyalty.md).
- A doctors master with council registration, specialty, commission and an active flag; Billing's Referral picker snapshots the selected doctor onto the bill, posts taxable-value commission, reverses it proportionally on returns, Masters → Doctors shows earned/paid/outstanding with cash/bank/UPI payouts, and GST shows doctor-wise sales/GST. See [doctors and referral commission](docs/doctors.md).
- A pharmacist daily ledger with payment split and fingerprinted sign-off.
- An expanded daily ledger with a signed day book, controlled cash/bank/UPI expenses, opening/counted cash, expected drawdown, variance and post-sign-off locking. Cash refunds only count when the original invoice was cash; account receipts and credit/UPI/card returns are shown separately. See [day book](docs/day-book.md).

- GSTR-1 and GSTR-3B working exports from invoice GST identity snapshots, including B2B/B2C/B2CL, IGST, HSN, customer credit notes, and net 3B outward liability; one-month ranges only. GSTR-9 exports a full-FY working summary with outward/credit-note/ITC, rate-wise and month-wise totals. GSTR-2B/2A purchase reconciliation imports the portal JSON, handles amendments and credit/debit notes, matches GSTIN+invoice across posted bills, flags mismatches/gaps and exports CSV. See [GST returns and e-invoice](docs/gst-returns.md).
- Offline e-invoice INV-01 JSON plus GSP/middleware IRP submission with stored IRN/acknowledgement/signed QR SVG, and ₹50,000+ e-way bills with saved Part B and GSP submission; no direct NIC/IRP encryption or certification.
- GST summary reports by slab and HSN for any date range; purchase bills capture supplier GSTIN/GST and feed GSTR-3B 4A input-tax credit, while GSTR-2B/2A reconciliation compares the portal statement against the purchase register.
- Printable customer receipts and prescription register sheets.
- A supplier master and purchase orders with fiscal-year numbering and open/received/cancelled states.
- GST report CSV exports and Code 39 barcode labels as SVG, TSPL2 or ZPL II, with raw Windows/network label delivery.
- Physical stock audits that post variance adjustments to the movement ledger.
- Supplier payments recorded against suppliers or purchase orders.
- Medicine master CSV import with a generated import template.
- A bundled 244,579-product medicine reference catalogue with explicit background loading/progress and debounced name/composition/manufacturer selection in Purchasing; see [catalogue flow](docs/medicine-catalog.md).
- A modern Purchasing workspace with a segmented Purchase bill / Purchase orders & suppliers switch, bordered inputs, one catalogue + landed-cost bill card, a sixteen-pixel totals footer and a bill-history card; the single shell scroll owner is unchanged. See [purchase bills](docs/purchase-bills.md) and [native UI design](docs/ui-design.md).
- A permission-aware native Mobile screen with background LAN bridge start/stop, pinned scope, editable private IPv4/port, native QR/manual pairing with expiry and confirmed device revocation. The Android app can build a phone cart, search and select an active referral doctor, request a desktop quote (offers, free units, loyalty, GST), post an idempotent sale with doctor attribution, display the receipt, and load/post idempotent customer returns with desktop-issued credit notes; scan-to-desktop-cart remains available for counter-assisted billing. Pending phone purchase bills open a desktop evidence/review panel with approve-and-post, status retry and reasoned discard; see [mobile bridge](docs/mobile-bridge.md) and [phone sales](docs/mobile-companion.md).

- Wholesale customer accounts with pre-GST PTR, compounded trade discount, optional credit limits and minimum bills, units/strips/boxes quantity entry, and a GST wholesale margin report. See [wholesale mode](docs/wholesale.md).
- Rack/bin locations on medicines, immutable MRP history for every receipt/purchase/transfer-in, and inter-branch stock transfers with FEFO deduction, in-transit receipt, cancellation, batch snapshots, and destination master creation. See [stock transfers](docs/stock-transfers.md).
- Multi-branch administration: create branches with terminals, register additional terminals, and switch the active branch.
- All billing, inventory, ledger, and purchasing operations follow the active branch.
- Role-based access with Owner, Pharmacist, Cashier, Manager, and read-only Auditor roles.
- Local user accounts with hashed passwords, role assignment, activation control, and password resets.
- Administrator-gated screens: branches, users, and branch switching require the administer permission; ledger sign-off requires the pharmacist duty.
- Tenant-scoped consolidated and per-branch sales, payment, GST/HSN, and stock/expiry reports with CSV export, in a modern filter/tabbed-card layout with right-aligned money and centred empty/loading/error states.
- Administrator **Backup** screen: consistent `VACUUM INTO` database snapshots with a manifest, latest-backup path, staged restore validation (integrity, core tables, schema version), restart-to-apply, sidecar-aware rollback and a retained pre-restore database. Database only; phone evidence and generated files are not included. See [backup and restore](docs/backup-restore.md).
- A local sync outbox for finalized invoices, customer and supplier returns, and stock audits; loopback and authenticated remote transports, event retries, cursors, idempotent receipt, local conflict review, and explicit local resolution.
- A SQLite reference cloud service with scoped opaque bearer authentication, transactional materialization of invoice headers/items/payments, returns and stock-audit adjustments, tenant-scoped pull, and durable cloud conflicts.
- A Sync-permission-gated desktop screen for endpoint/device settings, connection testing, background push/pull, last cursor, and remote errors. Device secrets are plaintext in the reference local settings database; see the documented limitation.
- Incoming remote events are recorded in the local idempotent applied-event ledger; they are not materialized into local business tables. A PostgreSQL DDL mirror is included, but PostgreSQL runtime is not implemented or tested here.
- An Auditor read-only role, permission-gated audit log search and CSV export, and audit records for user administration, branch creation, and ledger sign-off.
- A modern Masters workspace (Stock audit, Branches, Users): 52px page heading, white tables with fixed column widths, side view/create forms, centred empty states and permission-aware actions. Stock audit and user/branch administration callbacks are unchanged. See [native UI design](docs/ui-design.md).
- A modern Audit screen (date/actor/action/entity filter card, right-aligned timestamps and entity ids, selectable event-detail payload, preserved CSV export) and a modern Sync screen (pending/cursor/cloud/LAN status cards, settings and push/pull actions, conflicts table and resolver). See [native UI design](docs/ui-design.md).
- Step 3b verification: seven exit-0 gates with **310 passed, 0 failed/ignored** and eighteen native screenshots at 1280×900 and 1180×820; see [step 3b verification](docs/ui/step3b-verification.md).

The next slice is operational cloud conflict policies and broader multi-terminal replication, including master-data/bootstrap and local business materialization. See [authenticated reference cloud sync](docs/remote-sync.md) for setup, protocol, schema, and verification boundaries.

## Development

The workspace requires Rust 1.85 or newer.

```powershell
cargo run -p dzybills-desktop
```

The local database is created under `%LOCALAPPDATA%\DzyBills\dzybills.sqlite` on Windows. Text-file receipts, register sheets, GST exports, and barcode label SVGs are written under `%LOCALAPPDATA%\DzyBills\receipts`, `\registers`, `\exports`, and `\labels`, then opened for printing. Direct Windows/network printer modes send raw ESC/POS instead of writing a text file. Medicine imports read `%LOCALAPPDATA%\DzyBills\import\medicines.csv`; the app creates a template there when the file is missing.

## Verification

```powershell
cargo fmt --all -- --check
cargo check --workspace --offline
cargo test --workspace --offline
cargo clippy -p dzybills-domain -p dzybills-storage --all-targets --offline -- -D warnings
cargo clippy -p dzybills-cloud --all-targets --offline -- -D warnings
cargo clippy -p dzybills-bridge --all-targets --offline -- -D warnings
cargo build -p dzybills-desktop --offline
```

All seven commands exit 0 with `-j1`; the workspace suite reports **366 passed,
0 failed, 0 ignored**. STEP 3a gate logs are in `docs/ui/step3a-gates/`; see the
[STEP 3a verification record](docs/ui/step3a-verification.md).

## Native screenshots

Captured from the verified `dzybills-desktop` window with native window capture
against an isolated synthetic fixture; no production data, bridge, LAN or
firewall operation. STEP 3a: 13 screenshots at 1280×900 and 1180×820. Set 7
adds UI Automation captures at 1280×900.

- Reports: [sales 1280](docs/ui/step3a-reports-sales-1280x900.png) · [GST 1280](docs/ui/step3a-reports-gst-1280x900.png) · [stock 1280](docs/ui/step3a-reports-stock-1280x900.png) · [sales 1180](docs/ui/step3a-reports-sales-1180x820.png)
- Inventory: [receive 1280](docs/ui/step3a-inventory-receive-1280x900.png) · [new medicine 1280](docs/ui/step3a-inventory-new-1280x900.png) · [receive 1180](docs/ui/step3a-inventory-receive-1180x820.png) · [new medicine 1180](docs/ui/step3a-inventory-new-1180x820.png)
- Doctor-wise GST: [report 1280](docs/ui/set10-doctor-gst.png)
- Wholesale: [account 1280](docs/ui/set10-wholesale.png) · [PTR 1280](docs/ui/set10-ptr.png) · [pack quantity 1280](docs/ui/set10-pack-qty.png)
- GST returns: [GSTR-1/3B and e-invoice 1280](docs/ui/set9-einvoice.png) · [purchase GST/ITC 1280](docs/ui/set10-purchase-itc.png) · [GSTR-2B reconciliation 1280](docs/ui/set10-gstr2b-reconciliation.png)
- IGST billing: [place of supply and IGST 1280](docs/ui/set11-igst-billing.png)
- Transfers: [incoming/outgoing 1280](docs/ui/set8-transfers.png) · [batch detail 1280](docs/ui/set8-transfer-detail.png) · [rack/bin and MRP history 1280](docs/ui/set8-inventory-mrp-history.png) · [initial inventory detail 1280](docs/ui/set8-inventory-initial.png)
- Doctors: [master and commission 1280](docs/ui/set7-doctors.png) · [billing referral 1280](docs/ui/set7-billing-referral.png)
- Purchasing: [bill 1280](docs/ui/step3a-purchasing-bill-1280x900.png) · [history 1280](docs/ui/step3a-purchasing-history-1280x900.png) · [orders 1280](docs/ui/step3a-purchasing-orders-1280x900.png) · [bill 1180](docs/ui/step3a-purchasing-bill-1180x820.png) · [orders 1180](docs/ui/step3a-purchasing-orders-1180x820.png)
