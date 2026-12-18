# STEP 3b · Masters, Audit, Sync and Mobile

> **Visual supersession (2026-12-03):** the unslop pass changed `AdminPageHead`
> counts to plain text and replaced Sync's four metric cards with one ledger
> strip. Current appearance and evidence are in
> [the all-screens record](unslop-all-screens.md); the behavioural evidence,
> permissions and tests recorded below still stand.

Date: 2026-12-02
Scope: `apps/desktop/ui/main.slint`, `apps/desktop/ui/theme.slint`, the
presentation glue and pure helpers in `apps/desktop/src/main.rs` and
`apps/desktop/src/ui_support.rs`, docs and native screenshots. No storage,
bridge or cloud behaviour, callback signature or permission was changed.

## What changed

- **Masters family** — `Stock audit` (screen 7), `Branches` (8) and `Users` (9)
  now use the Step 3a page: 52px admin heading, a white table card and a 340/360px
  side form or view card. Stock audit keeps the medicine/batch/counted/notes
  fields and `post-audit`; its history is a white table with right-aligned
  variance. Branches is a selectable branch table plus a side view of the stored
  code/state/prefix/terminal with the existing `switch-branch`, then the new
  branch and register-terminal forms. Users is a white account table with the
  administrator-only create/activate/reset cards; non-admins get a read-only
  explanation instead of hidden actions. All three cards use explicit
  row-derived heights so a tall side column cannot stretch an empty table card.
- **Audit** — a 112px filter card (from/to, actor, action, entity type/id,
  Search, Export CSV), a white log table with the timestamp right-aligned and
  monospaced, right-aligned entity ids and an event-detail card below. The first
  loaded event is selected so its stored payload is visible. `load-audit` and
  `export-audit` keep their exact six arguments; export is unchanged.
- **Sync** — four status cards (pending events, last cursor, cloud endpoint, LAN
  bridge), one settings/action card, the conflicts table, and the resolve card.
  New values are read from the existing `refresh-sync` fields; no push/pull,
  endpoint or conflict rule changed.
- **Mobile** — the pending view is a two-column card dashboard (warning, LAN
  bridge, cart, pending phone bills on the left; bridge status, review action,
  paired devices on the right). The review view is a card pair: original
  evidence pages and OCR on the left, the supplier/lines/approve/retry/discard
  form on the right. Every callback and enabled condition is unchanged. The
  parsed line is now a full-width title with a separate 32px action row so the
  name, badge and buttons cannot overlap.
- The shell background is canvas for screens 7/8/9/11/12/15 and the fluid
  viewport excludes their forced 1100px minimum. The shell `content-scroll` is
  still the only vertical viewport: no target screen owns a `ScrollView`.
- The `GridRow` selected/focus accent now has an explicit `x: 0`, so the 3px bar
  sits at the left edge instead of mid-row.

Presentation-only Rust additions: `audit-busy`, `audit-loaded`, `audit-error`,
`audit-selection`, `branch-selection`; `load_audit_view` selects the first row
when records exist. Pure helpers `stock_audit_detail` and `audit_entity_label`
live in `ui_support.rs` and are used by the existing view builders. Three tests
were added for those helpers; the existing 307 tests were not modified.

## Verification

Environment for every Cargo command:
`CARGO_TARGET_DIR=D:\DzyBills-catalog-target`, `CARGO_INCREMENTAL=0`,
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`,
`TMP/TEMP=D:\DzyBills-temp`, all with `-j1`.

`docs/ui/verify-step3b.ps1` writes `docs/ui/step3b-gates/`:

| Gate | Command | Exit | Seconds |
|---|---|---|---|
| fmt | `cargo fmt --all -- --check` | 0 | 3.09 |
| check | `cargo check --workspace --offline -j1` | 0 | 134.01 |
| test | `cargo test --workspace --offline -j1` | 0 | 3914.17 |
| clippy domain+storage | `cargo clippy -p dzybills-domain -p dzybills-storage --all-targets --offline -j1 -- -D warnings` | 0 | 4.04 |
| clippy cloud | `cargo clippy -p dzybills-cloud --all-targets --offline -j1 -- -D warnings` | 0 | 1.03 |
| clippy bridge | `cargo clippy -p dzybills-bridge --all-targets --offline -j1 -- -D warnings` | 0 | 2.05 |
| build desktop | `cargo build -p dzybills-desktop --offline -j1` | 0 | 1709.65 |

The test and desktop-build durations include a host pause during that run; the
command exits and test counts below are the values in
`docs/ui/step3b-gates/results.json`.

Test result: **310 passed, 0 failed, 0 ignored**:
3 + 25 + 3 + 5 + 9 + 51 + 96 + 113 + 5. The desktop suite grew from 48 to 51
because of the three new pure-helper tests; all pre-existing tests still pass.

## Native captures

`docs/ui/capture-step3b.ps1` starts the built `dzybills-desktop.exe` against the
isolated fixture `D:\DzyBills-temp\step3b-fixture`, signs in as the synthetic
`ui-check` user, and captures the verified DzyBills client with `PrintWindow`
(process name, DzyBills window title and PID checked for every shot). The proof
is `docs/ui/step3b-capture-proof.json`; stderr is empty (CRLF only). Binary
SHA-256: `79E7E5F290D5BD8E22F5A867DAB0B7CA26EE0A80C2FA9B0572CE539CFCF22E47`.

Eighteen screenshots at the two supported client sizes:

- `docs/ui/step3b-stock-audit-1280x900.png`, `step3b-stock-audit-1180x820.png`
- `docs/ui/step3b-branches-1280x900.png`, `step3b-branches-1180x820.png`,
  `step3b-branches-form-1180x820.png`
- `docs/ui/step3b-users-1280x900.png`, `step3b-users-1180x820.png`,
  `step3b-users-actions-1180x820.png`
- `docs/ui/step3b-audit-1280x900.png`, `step3b-audit-1180x820.png`
- `docs/ui/step3b-sync-1280x900.png`, `step3b-sync-1180x820.png`
- `docs/ui/step3b-mobile-1280x900.png`, `step3b-mobile-1180x820.png`,
  `step3b-mobile-lower-1180x820.png`
- `docs/ui/step3b-mobile-review-1280x900.png`,
  `step3b-mobile-review-1180x820.png`,
  `step3b-mobile-review-lower-1180x820.png`

The fixture is a copy of the Step 3a fixture plus one stored stock audit and one
stored pending phone upload (`Sri Balaji Distributors`, two draft lines, one
JPEG evidence page) so the audit history and review panel show real stored
values. It contains no production pharmacy data. No bridge, LAN or firewall
operation was performed; the LAN bridge is stopped and cloud sync is not
configured in the captures.

Every capture runs a visible-control bounds assertion: visible buttons and
editors must stay inside the client width/height. On the longer pages a control
may straddle the fold; that is the shell `content-scroll`, never a nested
container, and the assertions still require it to remain inside the client
horizontally. Wheel scrolling is used to prove the lower forms and the lower
review actions are reachable.

## Alignment audit

- Labels and column headers are left-aligned; money, quantities, prefixes,
  timestamps, entity ids and variance are right-aligned and tabular. Audit
  header and row use the same `GridCell` width set (When 160, Branch 108,
  Actor 120, Action 150, Entity 176, Payload stretch).
- Card padding is 16px; page and card gaps are 12px. Single-line labels, inputs
  and table rows are vertically centred; buttons in one row share 32px height
  and baseline.
- Card titles are left with meta/status on the same 50px header baseline; the
  empty state is centred inside the card (`ReportEmpty`), the audit loading and
  error states are centred `InlineNotice` bands.
- At 1180×820 all headers fit: the branch table keeps Branch/Code/State/Prefix/
  Terminal/Status, the audit table keeps all six columns with full timestamps,
  the sync cards fit four across, and the mobile review keeps a 540px form beside
  a 348–400px evidence card. Data that is too long is elided inside its cell;
  headers are not elided.

## Graphify

`graphify update .` rebuilt `graphify-out`: **59/59** source files extracted,
**5638 nodes**, **9860 edges**, **499 communities** (aggregated view 499
community nodes, 655 cross-community edges). The run reported 37 non-code files
with zero nodes and 17 `.sql` files skipped because `tree_sitter_sql` is not
installed; those warnings are tooling-only and unchanged by this pass.

## Limitations

- The isolated fixture has one branch and one user, so multi-row branch/user
  tables were not visually exercised; the table components use the same width
  set and elide long data.
- The mobile review panel was captured from a seeded local upload (one page, two
  draft lines), not from a phone over the LAN. Approve/post/retry/discard paths
  compile and keep their guards, but this pass did not post an upload.
- Cloud sync is unconfigured in the fixture: the Sync screen shows pending 1,
  cursor 0, "Not set" and "Stopped" (real values). Push/pull/RPC behaviour was
  not exercised; only presentation changed.
- The bounds assertion is horizontal plus a page-scroll allowance: a control may
  straddle the fold on the long mobile and branch forms. No inner scroller
  exists, and the shell wheel scroll was used to capture the lower sections.
- `Stock audit` is reachable through the existing Masters popup and is a
  separate screen (7); it was not merged into Branches or Users.
