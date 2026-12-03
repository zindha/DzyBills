# All screens · unslop pass

Date: 2026-12-03
Scope: the fourteen screens not covered by the Home/Billing pass — Inventory,
Purchasing, Reports, Prescriptions, Ledger, GST, Returns, stock audit, Branches,
Users, Audit, Sync, Mobile, Print settings — plus About, the sign-in screen, the
shell viewport and the shared admin heading. No storage, bridge, cloud, callback
signature, permission or business rule changed.

This pass supersedes the visual evidence of Steps 3a/3b for these screens (status
counts are plain text now, Sync uses one strip, the legacy five were rebuilt).
The behavioural evidence and tests of those records still stand.

## Direction

Unchanged from the Home/Billing pass: a counter till and stock workspace for one
Tamil Nadu pharmacy, used at a desk with a scanner and the keyboard; exact,
ledger-like, unhurried. One hairline ledger strip of monospaced figures per
screen, no stat tiles, no decorative icons, one primary action.

## What changed

- **Shell viewport** (`main.slint:1598`) — every authenticated screen is fluid:
  `viewport-width: self.visible-width` and
  `viewport-height: max(self.visible-height, content-stack.preferred-height)`.
  The 1100px forced page that hid controls on screens 2/3/4/5/14 is gone, and
  every authenticated page uses the canvas background.
- **Prescriptions** — page head with entry count, a 96px date/filter card, and a
  white register card (Date, Invoice, Patient, Prescriber, Medicine, Units) with
  a centred empty state. Inner `ScrollView` and 1px `border-strong` box removed.
- **Ledger** — page head, date/load card with the status line, totals card and a
  340px sign-off card whose action sits at the card bottom.
- **GST** — page head, two-row filter card (dates, Load, Export, slab filter),
  white slab card with a totals footer. Inner `ScrollView` removed.
- **Returns** — page head, load/filter card with the summary line, returnable
  lines card and a 64px record-return card. Inner `ScrollView` removed.
- **About** — page head plus "Why it stays light" and "Tamil Nadu pharmacy
  workflow" cards; the working-set badge is no longer a full-width band.
- **Sign-in** — centred 380px card: brand lockup, pharmacy name, one-line
  explanation, labelled username/password, error text, full-width primary
  button; language toggle in the window corner.
- **Admin heading** — `AdminPageHead` meta is plain muted text (warning-coloured
  where a warning is passed), so "0 entries", "0 bills", "0 lines", "8 events"
  and "1 account" are no longer success pills. Real states keep their badges.
- **Sync** — the four icon-tiled `MetricCard`s became one 106px ledger strip.
- **Inventory** — GST·HSN 96 → 112px so the HSN code is readable; Status
  104 → 120px with 6px side padding so `Low`/`Near`/`Expired` sit inside the
  card; Schedule back to 72px so its header is not elided.
- **Icon and label alignment** — `NavButton` put its 18px icon at the top of the
  36px row, about 7px above the label's ink; the Billing search magnifier was
  likewise top-aligned in its 32px field. Both icons now sit in a full-height
  transparent wrapper with the image centred (a 1px optical nudge in the nav), so
  icon ink and label ink share a centre (measured after the fix: nav 120.5 vs
  121, search icon 303.5 vs text 304.5).
- **Dead code removed** — `MetricCard` and `PanelTitle` are deleted from
  `theme.slint`; three inner `ScrollView`s and the legacy bordered table boxes
  are gone, so the shell `content-scroll` is the only vertical scroller.

## Scores

| Dimension | Before | After | Reason |
|---|---:|---:|---|
| Task path | 2 | 4 | Controls that finish a task were off-client on five screens; every primary control now fits |
| Truth | 3 | 4 | HSN no longer permanently elided; counts are text, not success pills |
| Native fit | 3 | 3 | Custom Slint shell with roles/focus; light theme only |
| States | 3 | 3 | Empty/loading/error/busy exist; no dark mode |
| Access | 2 | 3 | No off-screen controls; keyboard/focus kept; text scaling still unverified |
| Specificity | 2 | 3 | One system across sixteen screens; the grid and compliance content carry the product |
| **Total** | **15/24** | **20/24** | Outpatient |

Performance: not profiled. Static leads: Home refresh recomputes the dashboard;
Reports reloads on demand; Inventory/Purchasing tables are not virtualized.

## Evidence

- `docs/ui/capture-unslop-screens.ps1` signs in to the isolated
  `D:\DzyBills-temp\step3b-fixture` and captures **36 screenshots** (18 screens ×
  1280×900 and 1180×820) with a strict visible-control bounds assertion (no
  button or editor outside the client). Proof: `unslop-screens-capture-proof.json`,
  binary SHA-256 `BC69C453835A8EDFFBDD371409A619F2F61F6764C7100194D306CBE3688174FF`.
- `docs/ui/capture-unslop-legacy.ps1` holds the before/after of the five legacy
  screens and sign-in (`unslop-legacy-*.png`, `unslop-legacy-capture-proof.json`).
- The Home/Billing before/after set was recaptured on the same final binary:
  `unslop-before-*` / `unslop-after-*`, `unslop-after-capture-proof.json`.
  Final binary for both sets: SHA-256 `BC69C453835A8EDFFBDD371409A619F2F61F6764C7100194D306CBE3688174FF`.
- Keyboard proof from the first pass still applies: `verify-unslop-input.ps1`
  (F2 → Tab → select a cart row → Enter) writes `unslop-keyboard-proof.json`.
- Fresh-context review: the rewritten screens were reviewed without before
  images. It found the Inventory HSN elision and zero-padded chips (fixed) and
  the elided `Schedule` header (fixed before the final build). Its "clipped
  Receive stock" is the page fold, and its accent-bar overlap is not present in
  the capture.

## Verification

Environment: `CARGO_TARGET_DIR=D:\DzyBills-catalog-target`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `TMP/TEMP=D:\DzyBills-temp`, all `-j1`.

`docs/ui/verify-unslop.ps1` writes `docs/ui/unslop-gates/`:

| Gate | Command | Exit | Seconds |
|---|---|---|---|
| fmt | `cargo fmt --all -- --check` | 0 | 1.04 |
| check | `cargo check --workspace --offline -j1` | 0 | 95.65 |
| test | `cargo test --workspace --offline -j1` | 0 | 5218.55 |
| clippy domain+storage | `cargo clippy -p dzybills-domain -p dzybills-storage --all-targets --offline -j1 -- -D warnings` | 0 | 9.12 |
| clippy cloud | `cargo clippy -p dzybills-cloud --all-targets --offline -j1 -- -D warnings` | 0 | 1.03 |
| clippy bridge | `cargo clippy -p dzybills-bridge --all-targets --offline -j1 -- -D warnings` | 0 | 1.02 |
| build desktop | `cargo build -p dzybills-desktop --offline -j1` | 0 | 6.08 |

Test result: **310 passed, 0 failed, 0 ignored** — 3 + 25 + 3 + 5 + 9 + 51 + 96 +
113 + 5, unchanged. The long test/build wall-clock values include the workstation
sleeping during the run; the exit codes and counts are the evidence.

`graphify update .` rebuilt the AST graph: **5,678 nodes / 9,903 edges / 499
communities** (66/66 files extracted). The 41 zero-node JSON/doc files and 17
`.sql` files missing `tree_sitter_sql` are the same tooling warnings as before.

## Not checked

- Performance, screen-reader output and Windows text scaling were not exercised.
- The onboarding form (no installation in the fixture) was not captured or
  changed; it is still the pre-pass layout.
- Prescriptions, GST and Returns were captured in their empty states only; their
  populated tables use the same `GridHeader`/`GridRow` components as the verified
  Steps 3a/3b tables but were not re-loaded with data here.
- Tamil rendering of the rewritten screens was not captured; the existing Tamil
  strings are preserved.
- Dark mode does not exist.
- The working-set badge still sits in the top bar (Ask first), and Home's
  "Start a new bill" still follows the summary bands.

