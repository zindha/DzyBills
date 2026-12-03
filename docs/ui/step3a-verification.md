# STEP 3a · Modern Inventory, Purchasing and Reports

Date: 2026-12-01
Scope: `apps/desktop/ui/main.slint`, presentation fields and error/loading flags in
`apps/desktop/src/main.rs`, docs and native screenshots. No storage, bridge or
cloud behaviour, callback signature or permission was changed.

## What changed

- **Reports** — page heading, fixed 96px filter card (from/to, branch, Load,
  Export CSV), segmented Sales & payments / GST slab & HSN / Stock & expiry,
  white table cards with 50px headers, right-aligned Consolas money, centred
  empty state, page loading card and error banner. Inner `ScrollView`s removed.
- **Inventory** — page heading, two-row toolbar (search, scan, Find, Refresh;
  New medicine / Receive stock toggle, Import CSV, MM/YY guidance), medicine
  card with Name, Schedule, GST · HSN, Stock, Expiry and Status columns, and a
  320px side card for receive/new medicine. Stock chips (`Out`, `Low`) come from
  stored units vs the medicine reorder level; expiry chips (`Expired`, `Near`)
  use the same 90-day window as reports and the branch business date. Inner
  `ScrollView`s removed.
- **Purchasing** — heading and segmented tab card, catalogue status card moved
  below the tabs, card-header purchase bill, labelled form rows, bordered
  `PurchaseEntry`/`PurchaseChoice`, landed-cost line grid, 16px totals footer,
  equal 49% supplier/payment cards and a purchase-bill history card. The
  single-scroll workspace that fixed the Windows stack crash is unchanged.
- Fluid viewport now includes screens 1/6/10; the forced 1100px inner width no
  longer applies to these pages. The shell `content-scroll` is the only
  vertical scroll owner.

Presentation-only Rust additions: `report-loaded`, `report-busy`,
`report-error`; `MedicineView.stock-state` / `expiry-state`, derived in
`medicine_view` and applied on the normal inventory refresh. The 3-argument
`apply_inventory_records` wrapper is kept so `ui_support.rs` and the mobile
inventory update path are untouched.

## Verification

Environment: `CARGO_TARGET_DIR=D:\DzyBills-catalog-target`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `TMP/TEMP=D:\DzyBills-temp`, all Cargo commands
`-j1`.

`docs/ui/verify-step3a.ps1` runs the seven gates and writes
`docs/ui/step3a-gates/`:

| Gate | Exit |
|---|---|
| fmt | 0 |
| check --workspace | 0 |
| test --workspace | 0 |
| clippy domain+storage | 0 |
| clippy cloud | 0 |
| clippy bridge | 0 |
| build desktop | 0 |

Test result: **307 passed, 0 failed, 0 ignored** (3 + 25 + 3 + 5 + 9 + 48 + 96 +
113 + 5), matching the pre-change suite.

## Native captures

`docs/ui/capture-step3a.ps1` starts the built `dzybills-desktop.exe` against the
isolated fixture `D:\DzyBills-temp\step3a-fixture`, signs in, and captures the
verified DzyBills HWND with `PrintWindow` (process name, title and PID checked).
The proof is `docs/ui/step3a-capture-proof.json`; stderr is empty. Thirteen
screenshots:

- `step3a-reports-sales-1280x900.png`, `step3a-reports-gst-1280x900.png`,
  `step3a-reports-stock-1280x900.png`, `step3a-reports-sales-1180x820.png`
- `step3a-inventory-receive-1280x900.png`,
  `step3a-inventory-new-1280x900.png`,
  `step3a-inventory-receive-1180x820.png`,
  `step3a-inventory-new-1180x820.png`
- `step3a-purchasing-bill-1280x900.png`,
  `step3a-purchasing-history-1280x900.png`,
  `step3a-purchasing-orders-1280x900.png`,
  `step3a-purchasing-bill-1180x820.png`,
  `step3a-purchasing-orders-1180x820.png`

The fixture was seeded with `ui_smoke_seed`, then two near-expiry/low-stock
batches and two posted purchase bills plus one open purchase order were added
for visual proof. It contains no production pharmacy data; no bridge, LAN or
firewall operation was performed.

## Alignment audit

- Text labels and headers are left-aligned; all money/quantity cells are
  right-aligned and monospaced. Header and cell share the same `GridCell` width
  per column on Reports, Inventory and Purchasing.
- Single-line labels, inputs and values are vertically centred in their rows;
  card header titles sit left with the caption/action on the same baseline.
- Card padding is 16px and page/card gaps are 12px; form label-to-input gap is
  4px. Two-column form rows share one width (preferred-width 0 or percentage)
  and top/bottom align; three-column payment layout was reduced to two equal
  columns plus one full-width amount row to remove uneven widths.
- Empty states (medicine master, report tables, bill lines, PO lines, purchase
  orders) are centred inside their card. Report loading is a centred card and
  report errors a centred banner.
- At 1180×820 all headers fit: Reports keeps Branch + six money/quantity
  columns; Inventory uses a 72px Schedule header and short H/H1/X/Gen chips;
  Purchasing keeps the two equal 49% cards. No horizontal scrollbar or clipping
  was observed in the captures.

## Limitations

- The shell `content-scroll` deliberately owns all three pages, so the medicine
  and report tables grow with their page instead of having an inner viewport.
  Very large medicine masters therefore produce a long page rather than an
  independently scrolling table. This is required by the Slint 1.9.2
  no-nested-ScrollView rule that fixed the Purchasing crash.
- Report cards keep their natural height; a short report leaves visible canvas
  below the card rather than stretching an empty card body.
- Expiry chips are computed on the normal Inventory refresh (branch business
  date). A mobile-triggered inventory model update repaints rows without expiry
  tones until the next refresh; stock chips remain available.
- The isolated fixture has one branch; the two-card Purchasing row and Reports
  branch selector were checked at both supported sizes with that branch only.
- Clipping of long *data* (HSN string, PO due date, supplier name at 1180) is
  elided inside its cell; headers themselves fit.
