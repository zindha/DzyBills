# DzyBills

**A native, low-memory pharmacy point-of-sale and ERP for Tamil Nadu pharmacies.**

DzyBills runs the counter without a browser engine or an internet dependency: billing, GST, inventory, purchasing, customer credit, referrals, statutory exports, phone-assisted selling and backup/recovery live in a Rust desktop application backed by an embedded SQLite database.

The design goal is practical feature parity with established Tamil Nadu pharmacy POS products while keeping installation and runtime memory small, the UI fast on counter hardware, and all operational data local-first.

---

## Why DzyBills

- **Counter-first:** keyboard/scan-driven billing, FEFO batch selection, exact discounts, GST-inclusive pricing and printable receipts.
- **Pharmacy-specific:** drug schedules, prescription capture, batch/expiry tracking, supplier and customer returns, offers and loyalty.
- **Compliance-aware:** GSTR-1, GSTR-3B, GSTR-9, GSTR-9C working reconciliation, GSTR-2B/2A matching, e-invoice and e-way bill support through a GSP adapter.
- **Complete back office:** purchasing, suppliers, purchase orders, stock audits, transfers, MRP history, doctors, commissions, day book and cash reconciliation.
- **Phone companion:** an Android app for phone sales, returns, barcode scanning and purchase-bill photo/OCR capture over the pharmacy LAN.
- **Local-first:** embedded SQLite, no browser runtime, no mandatory cloud account and no analytics service.

## Core capabilities

| Area | Included |
|---|---|
| Billing | Barcode/name search, FEFO batches, GST-inclusive pricing, CGST/SGST/IGST, line discounts, whole-rupee rounding, cash/UPI/card/credit, receipts, reprints, persistent held bills (resume after restart), repeat-last-bill and promise orders with in-stock substitutes |
| Inventory | Medicine master, barcode registry, batch/expiry/cost/MRP, stock movements, rack/bin locations, MRP history, stock audits |
| Purchasing | Suppliers, purchase orders, purchase bills, distributor bill-file import (CSV/TSV/XLSX into the review draft), GST/ITC capture, supplier payments, supplier returns, medicine CSV import and reference catalogue |
| Customers | Customer master, credit/udhaar ledger, outstanding statements, payments, credit limits |
| Clinical | Prescriber master, prescriptions, Schedule H/H1/X enforcement, doctor referral commission and payouts |
| Compliance | GSTR-1, GSTR-3B, GSTR-9, GSTR-9C working papers, GSTR-2B/2A reconciliation, e-invoice/IRN, e-way bills, HSN/slab reports |
| Operations | Day book, expenses, cash reconciliation, trading & profit summary (net sales, COGS, margin, expenses by category, net profit; CSV export), offers/schemes, free quantity, loyalty, stock transfers, multi-branch administration |
| Phone | Android sales, quotes, returns, barcode scan, unknown-barcode registration to a branch medicine, printed batch-number scan from pack photos, purchase-bill OCR, phone stock audit, Bluetooth thermal printing, WhatsApp/SMS bill sharing and payment reminders, offline write queue with automatic retry on connectivity, LAN pairing/revocation |
| Desktop UI | Native Slint shell with one page scroller: Home, Billing, Inventory, Purchasing, Reports, Masters (stock audit, branches, users), Audit log with stored-payload detail, Sync status/conflicts, and Mobile evidence review |
| Resilience | Encrypted scheduled backups, recovery key, retention, off-site folder copy, staged restore and rollback |
| Sync | Local outbox, authenticated LAN/remote sync, reference cloud service, conflict ledger, read-only bootstrap invoice mirror, audit log |

## Architecture

```text
apps/desktop        Rust + Slint desktop application
apps/mobile         Android Kotlin/Compose companion
crates/domain       Pure business rules, pricing, GST, printing, labels, sync types
crates/storage      SQLite schema, SQLx migrations, transactions and repositories
crates/bridge       Authenticated LAN HTTPS bridge for the phone companion
crates/cloud        Reference cloud sync service and materialization
```

- **Desktop:** one native Rust/Slint process. No Electron, Chromium or web view.
- **Database:** embedded SQLite with versioned migrations; all counter operations are branch-scoped and transactional.
- **Mobile bridge:** HTTPS on a trusted LAN, QR-pinned desktop public key, bearer device tokens, idempotent sale/return posting and explicit device revocation.
- **Cloud:** a testable SQLite reference service today; PostgreSQL DDL exists, but the PostgreSQL runtime is not implemented.

## Getting started

### Desktop

Prerequisites: Windows 10/11 x64, Rust 1.85+ and the Visual Studio C++ build tools.

```powershell
cargo run -p dzybills-desktop
```

On first run, complete pharmacy onboarding, create the tenant/branch/terminal identity, sign in and load the medicine catalogue.

The local database is created at:

```text
%LOCALAPPDATA%\DzyBills\dzybills.sqlite
```

Generated receipts, registers, exports, labels and backups stay under the same `%LOCALAPPDATA%\DzyBills` tree unless configured otherwise. See [backup and restore](docs/backup-restore.md) for encrypted/off-site behaviour.

### Android companion

Prerequisites: Android 8.0/API 26+, JDK 17, Android SDK 35 and Google Play services for the camera scanner. Latin OCR runs on-device.

```powershell
cd apps/mobile
.\gradlew.bat :app:testDebugUnitTest
.\gradlew.bat :app:assembleDebug
```

The debug APK is written to `apps/mobile/app/build/outputs/apk/debug/app-debug.apk`. Pair the phone from the desktop **Mobile** screen over a trusted LAN. See [phone sales](docs/mobile-companion.md) and [mobile bridge](docs/mobile-bridge.md).

The phone app never simulates a successful desktop write. Sales and returns can be queued when the desktop is unreachable, but sync is manual and server-authoritative pricing requires an earlier quote.

## Verification

Run these after the first build has fetched dependencies:

```powershell
cargo fmt --all -- --check
cargo check --workspace --offline
cargo test --workspace --offline
cargo clippy -p dzybills-domain -p dzybills-storage -p dzybills-cloud -p dzybills-bridge --all-targets --offline -- -D warnings
```

Current local result: **451 workspace tests passed**, 0 failed; Android **42 unit tests passed** and the debug APK assembles. Physical printer validation, real Android-device checkout and direct NIC/IRP certification still require hardware or external credentials.
The Step 3b native desktop pass — Masters, Audit, Sync and Mobile — has its own seven-gate record and 310-test baseline in [step3b-verification.md](docs/ui/step3b-verification.md).

## Documentation

| Topic | Document |
|---|---|
| Billing and counter flow | [pos-billing.md](docs/pos-billing.md) |
| Customers and credit | [customers.md](docs/customers.md) |
| Purchasing and purchase bills | [purchase-bills.md](docs/purchase-bills.md) |
| GST, e-invoice and e-way bills | [gst-returns.md](docs/gst-returns.md) |
| Doctors and referral commission | [doctors.md](docs/doctors.md) |
| Offers, free quantity and loyalty | [offers-loyalty.md](docs/offers-loyalty.md) |
| Day book and cash reconciliation | [day-book.md](docs/day-book.md) |
| Stock transfers, rack/bin and MRP history | [stock-transfers.md](docs/stock-transfers.md) |
| Wholesale mode | [wholesale.md](docs/wholesale.md) |
| Print, ESC/POS and labels | [print-customization.md](docs/print-customization.md) |
| Backup and restore | [backup-restore.md](docs/backup-restore.md) |
| Forgot password, authenticator setup and offline support | [offline-account-recovery.md](docs/offline-account-recovery.md) |
| Phone companion | [mobile-companion.md](docs/mobile-companion.md) |
| Mobile bridge | [mobile-bridge.md](docs/mobile-bridge.md) |
| Cloud sync reference | [remote-sync.md](docs/remote-sync.md) |
| Native UI design | [ui-design.md](docs/ui-design.md) |
| Accessibility | [accessibility.md](docs/accessibility.md) |

## Project layout

```text
apps/desktop/       Slint UI and desktop orchestration
apps/mobile/        Android companion (Kotlin, Compose, ML Kit)
crates/domain/      Framework-free rules and calculations
crates/storage/     SQLite repositories and migrations
crates/bridge/      Phone LAN API
crates/cloud/       Reference cloud sync service
docs/               Feature, contract and verification documents
scripts/            Development helpers
```

## Status and boundaries

The ten planned parity sets have working implementations, with the boundaries below. Remaining work is concentrated in external/hardware validation and production hardening:

- Physical ESC/POS, TSPL and ZPL printer validation.
- Direct NIC/IRP authentication, encryption, CMS signing and portal acceptance.
- Bluetooth printing.
- PostgreSQL runtime/materialization; the reference cloud remains SQLite-only.
- Broader multi-terminal bootstrap and conflict-resolution operations.

### Security notes

- The phone bridge requires **HTTPS**. Upgrade both apps and scan a fresh desktop QR to reconnect. Protect `%LOCALAPPDATA%\DzyBills\mobile\bridge-key.pk8` and keep the port on a trusted, isolated pharmacy LAN. See [bridge setup](docs/mobile-bridge.md).
- The local desktop SQLite database is not full-disk encrypted; use OS disk encryption and protect the Windows account.
- Encrypted backups use AES-256-GCM. The local key is DPAPI-protected, but disaster recovery requires exporting the recovery key and storing it separately from backups.
- Reference cloud device secrets are stored in plaintext in the local settings database; this is a documented reference-mode limitation, not a production credential vault.

## License

Proprietary. All rights reserved.
