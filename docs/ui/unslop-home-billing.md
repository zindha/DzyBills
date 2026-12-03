# Home and Billing · unslop pass

Date: 2026-12-02
Scope: `apps/desktop/ui/main.slint`, `apps/desktop/src/main.rs` presentation, docs and
native captures. No storage, bridge, cloud, callback signature, permission or
business rule changed. Billing's twelve-column grid, F2/F3/F4/F8 path and Home's
dashboard queries are untouched.

## Direction

- **Product.** A counter till and stock workspace for one Tamil Nadu pharmacy;
  staff bill medicines all day against batch, expiry, GST and Schedule H/H1/X.
- **Use.** At a desk with a barcode scanner, keyboard-first, dense rows, 1180×820
  is the minimum honest size.
- **Character.** Exact, ledger-like, unhurried.
- **The bright spot.** The running bill's net payable and the batch/expiry line grid.
- **Signature.** One hairline ledger strip of monospaced figures per screen, no
  stat tiles and no decorative icons.

## What changed

- **Home** — the page heading is **Today at the counter**; the filler subtitle is
  gone. The four icon-tiled `MetricCard`s became one 106px ledger strip: a new
  local `HomeStat` component (`main.slint:118`) inside a single `Card`, with
  hairline dividers, label, 26px tabular figure and caption. No icon squares.
  `Refresh` stays in the page header, and the strip no longer touches the shell
  scrollbar.
- **Average bill** — `main.rs:4328` now reports `—` when the business date has no
  completed bill, instead of formatting 0 ÷ 0 as `₹0.00` beside "Bill count 0".
- **Billing rows** — each cart row is a keyboard focus stop
  (`main.slint:2184`): Tab reaches it, Space or Enter selects it for the discount
  editor, and a 2px accent ring shows focus. Pointer selection still works and
  moves focus with it.
- **Billing copy** — the line footer says "Apply or press Enter" instead of
  telling the user to select the row they already selected; the redundant
  "Tendered / cash received ₹" label is deleted (the field placeholder carries
  it); the line count is plain muted text with correct singular instead of a
  mint success pill.
- **Shell gutter** — pages 0, 13 and 16 have 14px right content padding
  (`main.slint:1536`) so the `ScrollView` scrollbar no longer crosses their cards.
  The Refresh button's last letter was clipped at 1280×900 before this.

## Scores

| Dimension | Before | After | Reason |
|---|---:|---:|---|
| Task path | 3 | 3 | Direct on Billing; the Home primary action still sits below two summary bands |
| Truth | 3 | 4 | 0 ÷ 0 no longer shown as a real average |
| Native fit | 3 | 3 | Custom Slint shell with proper roles and focus, light-only |
| States | 3 | 3 | Loading, empty, error, busy and disabled states unchanged |
| Access | 2 | 3 | Pointer-only cart rows fixed; fixed px type and screen-reader order still unverified |
| Specificity | 2 | 3 | Icon tiles and four card containers removed; the rest of the card grammar remains |
| **Total** | **16/24** | **19/24** | Outpatient |

Performance: not profiled. Static leads: Home refresh recomputes the dashboard,
Billing re-quotes on a 180ms debounce, cart rows are not virtualized (small cart).

## Evidence

- Before/after, same isolated fixture and same two quote lines:
  `docs/ui/unslop-before-home-1280x900.png`,
  `unslop-before-home-1180x820.png`, `unslop-before-billing-1280x900.png`,
  `unslop-before-billing-1180x820.png`, and the matching `unslop-after-*` files.
  `docs/ui/capture-unslop.ps1` runs the client-bounds assertion and writes
  `unslop-before-capture-proof.json` / `unslop-after-capture-proof.json`.
  Before binary SHA-256 `79E7E5F2…22E47`; after `BC69C453…8174FF`
  (the after set was recaptured on the final build of the all-screens pass).
- Keyboard proof: `docs/ui/verify-unslop-input.ps1` signs in, adds two lines,
  presses F2, Tabs three times to `Select Paracetamol 500 mg`, presses Enter and
  asserts the footer becomes `Line 1 · Paracetamol 500 mg`; it captures
  `unslop-keyboard-row-1280x900.png` and writes `unslop-keyboard-proof.json`.
- Fresh-context review: the after screens were reviewed without before images;
  it found the scrollbar overlap and the success-styled count pill (both fixed).
  Its row-number colour and `Sch` overlap claims were checked in zoomed crops and
  rejected.

## Verification

Environment: `CARGO_TARGET_DIR=D:\DzyBills-catalog-target`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `TMP/TEMP=D:\DzyBills-temp`, all `-j1`.

`docs/ui/verify-unslop.ps1` writes `docs/ui/unslop-gates/`:

| Gate | Command | Exit | Seconds |
|---|---|---|---|
| fmt | `cargo fmt --all -- --check` | 0 | 1.06 |
| check | `cargo check --workspace --offline -j1` | 0 | 100.75 |
| test | `cargo test --workspace --offline -j1` | 0 | 232.67 |
| clippy domain+storage | `cargo clippy -p dzybills-domain -p dzybills-storage --all-targets --offline -j1 -- -D warnings` | 0 | 2.04 |
| clippy cloud | `cargo clippy -p dzybills-cloud --all-targets --offline -j1 -- -D warnings` | 0 | 1.03 |
| clippy bridge | `cargo clippy -p dzybills-bridge --all-targets --offline -j1 -- -D warnings` | 0 | 1.03 |
| build desktop | `cargo build -p dzybills-desktop --offline -j1` | 0 | 2.05 |

Test result: **310 passed, 0 failed, 0 ignored** — 3 + 25 + 3 + 5 + 9 + 51 + 96 +
113 + 5, unchanged from the Step 3b suite.

`graphify update .` rebuilt the AST graph: **5,655 nodes / 9,878 edges / 497
communities** (66/66 files extracted). Its 41 zero-node JSON/doc files and 17
`.sql` files missing `tree_sitter_sql` are the same tooling warnings as before.

## Not checked

- Performance and typing latency were not profiled.
- Screen-reader output and Windows text-size scaling were not exercised; type
  tokens are fixed px, so large-text behaviour is unverified.
- Dark mode does not exist in this product.
- The other twelve screens were not reviewed or changed; they use the same card,
  heading and badge grammar, so the same pass should follow.
- No native capture of the Billing suggestion list or of a completed sale in this
  pass; the existing Billing evidence still covers those flows.

