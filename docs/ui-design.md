# DzyBills native pharmacy UI

Current styling is defined by `apps/desktop/ui/theme.slint`: bright medical teal
(`#0f766e`), a cool `#f6f8fb` canvas, white cards, 12px card corners and 8px
controls. The modern shell has a 208px sidebar, 56px top bar and 20px content
gutters. Home, Billing, Inventory, Purchasing and Reports use the modern card
layout; the original audit, token table and Pass A/B1 notes below describe
earlier stages.

## Home point-outs and print settings · STEP 2b

Home now has one actor-aware refresh path. Its four existing headline cards use
the dashboard API's net sales, bill count, dispensing-unit count and average;
compact facts and payment rows show real discounts, GST, returns/purchases with
counts and all four tender modes. The medicine ranking is capped at five rows.
Recent bills, stock valuation/expiry alerts and the TN record checklist remain
visible sections. “Out of stock” means zero aggregate units; it is never labelled
as low stock. Sales and current inventory semantics are described in
[dashboard point-outs](dashboard.md).

The Admin group includes **Print settings** for Reports readers. Administrators
can edit and save; other Reports readers have a read-only form. The two-column
form/preview layout uses the existing canvas, cards, system fonts and native
controls. A marked sample receipt is rendered with the same options as the actual
text receipt, so widths and visibility changes are real. Multiline edits use
native `TextInput` with edit/value accessibility roles and grow for longer text,
without adding another `ScrollView`. The text-file client
states its automatic-opening and manually selected printer-copy behavior; see
[print customization](print-customization.md).

Home and Print settings use the shell's **single `content-scroll`** and fluid
viewport at both target sizes. All new cards have small conditional construction
boundaries to avoid the Slint 1.9.2 Windows stack limit. Long lists and terms
scroll vertically; no inner table or preview owns scrolling.

The preview reserves 396px so even the actual 58-column receipt fits in 12px
Consolas at the minimum window width. Home's lower row stretches the medicine
and recent-bill tables beside a fixed 276px stock/compliance column. Layout
`alignment: start` is confined to vertical stacks: applying it to the horizontal
row keeps children at preferred width and can collapse the customer column.

The [STEP 2b verification record](ui/dashboard-print-verification.md) contains
all seven exit-0 gates (**307 passed, 0 failed/ignored**) and final native evidence
(**5 screenshots / 12 successful checks**, empty stderr). Home and Print settings
were captured at **1280×900** and **1180×820**, with an extra 58-column preview
at the minimum size. Native checks include real fixture totals, width/visibility,
validation/save/reload, actual receipt-file behavior, Cashier read-only settings
and Auditor Reports restrictions. At 1180×820 the lower compliance rows remain
below the first viewport and use the shell's vertical scroll. No printer-job or
physical-copy result is claimed.

## Modern Billing · real POS grid

Billing uses the shell's single `content-scroll`. Never place another
`ScrollView` inside this conditional page: nested scroll geometry recurses in
Slint 1.9.2. The 234px Payment card stays beside the grid at the minimum
1180×820 client size. Local `PosCell` text is 12px with 34px rows and aligned,
fixed numeric column widths; medicine name takes the remaining space.
The percentage column is 56px in both header and rows to keep **Disc %** visible.
The Payment card uses local 6px vertical gaps so its lower edge fits at 1180×820.

The customer card also has its own conditional construction boundary. Native
debugging found that the expanded Slint 1.9.2 workspace generated an unoptimized
850,800-byte constructor frame, exhausting the Windows main-thread stack during
rendering. Splitting construction preserves the same bindings and save data
while keeping the individual workspace initializer smaller. Do not merge this
boundary casually when reorganizing the page.

One debounced name/barcode box replaces the barcode-only flow. Suggestions show
actual branch-master pack, schedule, GST and stock data; Up/Down selects, Enter
adds, Esc closes, and F2/F3 retain search/quantity focus. Enter re-queries and
resolves the selected stable medicine ID, including medicines without barcodes.
Exact barcode and single-name results add directly on Enter; no-result feedback
is explicit. The suggestion hint uses the words **Up/Down** to avoid ambiguous
arrow glyphs at the local 12px caption size.

The twelve grid columns are #, Medicine, Sch, Batch, Exp (MM/YY), Qty, Pur ₹,
Sale ₹, MRP ₹, Disc %, Disc ₹ and Amount ₹. All use `QuoteLine` values. Missing
common FEFO values (`None`) show **Mixed**, never literal `None`, blank or a
fabricated representative lot/rate. Present empty batch labels and invalid
expiry dates show **-**; actual zero money remains **0.00**. Schedule
abbreviations preserve Gen, Sch H, Sch H1 and Sch X.

A selected row exposes an exact 0–100% discount editor and quoted discount/net
amounts. It updates the cart's existing `SaleLineDraft.discount_bp` and re-quotes
before committing the cart change. Payment shows actual gross and discount,
then the existing GST, rounding and total. Invalid input keeps the last valid
quote. Save, session Hold, Clear and payment shortcuts use the existing flows.

See [counter workflow](pos-billing.md) and the native renders:
[1280×900](ui/billing-pos-1280x900.png),
[1180×820](ui/billing-pos-1180x820.png),
[suggestions](ui/billing-pos-search-1280x900.png).
The isolated-fixture capture script records process/HWND identity, control and
column bounds, keyboard checks, and the stored discount/payment in
`ui/billing-pos-capture-proof.json`. It uses filtered UI Automation queries and
client-only `PrintWindow` without whole-tree capture dumps or `Bitmap.Clone`.
Per-size bounds are saved in `ui/billing-pos-1280x900-bounds.json` and
`ui/billing-pos-1180x820-bounds.json`.

Final native verification exits **0** with empty desktop stderr. The three-line
render shows the quoted **10.5% / ₹3.15 discount / ₹26.85 line net**, and both
sizes retain all twelve column headings and the complete Payment card. Native
checks also cover row reselection, invalid-discount retention, Hold/resume,
Clear, and an F4/F8 UPI save with the exact stored discount. At 1180×820 the
shortcut legend remains below the initial viewport; the working grid, discount
editor and payment card fit without clipping.
The final native, Cargo and graph evidence is collected in
[the STEP 1 verification record](ui/billing-pos-verification.md).
All seven gates exit **0** on the final source: **289 tests passed / 0 failed /
0 ignored**, with source and captured-binary SHA-256 identities checked after
the run. `graphify update .` exits **0** with **5,490 nodes / 9,553 edges /
484 communities**, using AST extraction with zero input/output tokens.

## Modern Inventory, Purchasing and Reports · STEP 3a

These three screens now use the same modern shell tokens and card surfaces as
Home and Billing. The shell's `content-scroll` remains the only vertical scroll
owner on each page; the old table/viewport `ScrollView`s in Inventory and Reports
were removed. Screen 1, 6 and 10 join the fluid viewport list, so the client no
longer forces a 1100px inner width and nothing needs horizontal scrolling at
1180×820.

**Reports** starts with the page heading and a fixed 96px filter card holding the
from/to dates, branch choice, Load report and Export CSV. A segmented control
switches Sales & payments, GST slab & HSN and Stock & expiry; each is a white
card with a 50px header (title left, caption right), a 28px grid header and quiet
28px rows. Every money/quantity column is right-aligned with Consolas tabular
figures and the header cell matches its row width exactly. Empty cards centre
their message; the page shows a centred loading card and a centred error banner.
The loaded state is explicit, and exports keep using the same filter values.
CSV export callbacks are unchanged; the page adds `report-loaded`,
`report-busy` and `report-error` presentation state only.

**Inventory** has a two-row toolbar card: search plus scan/Find/Refresh, then a
New medicine / Receive stock segmented toggle, Import CSV and the MM/YY guidance.
The medicine table is a card with Name, Schedule, GST · HSN, Stock, Expiry and
Status columns; stock and expiry chips are derived from stored units, the
medicine's reorder level and the same 90-day near-expiry window the reports use
(`Out`/`Low`, `Expired`/`Near`). The 320px side panel is the receive form by
default (selected medicine, chips, batch, MM/YY expiry, cost/MRP, receive,
return and label actions) or the new-medicine form with labelled two/three
column rows. Add medicine, receive stock, barcode lookup, import, return and
label callbacks are unchanged; the expiry chip is available on the normal
refresh path (a mobile-triggered stock update repaints chips after the next
Inventory refresh).

**Purchasing** keeps the single-scroll workspace that fixed the Windows crash.
The header row and a 460px segmented tab card sit above the catalogue status
card. Purchase bill uses a card header and three labelled form rows, a
catalogue search with its own heading, the landed-cost line table and a
16px-padded totals footer with Clear form / Post purchase bill. Purchase orders
& suppliers uses two equal-width (49%) cards: supplier master and PO builder on
the left, supplier payment and the open-order grid on the right. `PurchaseEntry`
and `PurchaseChoice` now share the bordered 32px input treatment. Supplier,
invoice, payment, catalogue, PO and history fields keep every existing binding;
grid headers and cells share one width set and money is right-aligned.

Alignment rules applied across the three screens: single-line labels, inputs and
values are vertically centred in their row; form label-to-input gap is 4px;
card padding is 16px and page/card gaps are 12px; two-column form rows use the
same width (`preferred-width: 0` or percentage widths) and top-align; card
header titles sit left with their badge/action on the same baseline; table
header and cell x/width pairs are identical; empty states are centred inside
their card. At 1180×820 the Reports money columns, Inventory chips and the
Purchasing two-card row all fit without horizontal clipping.

Evidence: `docs/ui/capture-step3a.ps1` seeds/uses an isolated synthetic fixture
(`D:\DzyBills-temp\step3a-fixture`), signs in as `ui-check`, and captures
thirteen PrintWindow screenshots of the verified `dzybills-desktop` HWND at
1280×900 and 1180×820 (including the scrolled purchase-history view). The
visible-control bounds assertion runs at both sizes. `docs/ui/verify-step3a.ps1`
runs the seven workspace gates with the requested D: target/temp and `-j1`
configuration; all seven exited 0 and the workspace suite reports **307 passed,
0 failed/ignored**. The fixture contains synthetic near-expiry/low-stock batches
and two posted purchase bills so chips and history can be seen; this is test
data, not production data.

## Modern Masters, Audit, Sync and Mobile · STEP 3b

The remaining admin/side screens now follow the Step 3a system. Screens 7, 8, 9,
11, 12 and 15 join the fluid viewport list and the canvas page background, so
the shell `content-scroll` is their only page scroller. Their old inner
`ScrollView`s were removed.

**Masters family** — Stock audit (7) is a heading, a white audit-history table
(Audit date, batches/notes, right-aligned variance) and a 340px post-count form
(medicine, batch, counted units, notes, Post audit). Branches (8) is a selectable
white branch table (Branch, Code, State, Prefix, Terminal, Status) beside a
360px column: stored branch details with Set active, the new-branch form and the
register-terminal form. Users (9) is a white account table (Display name,
Username, Roles, Status) plus administrator-only create/activate/reset cards; a
non-admin sees a read-only explanation instead of hidden actions. Table cards
bind their height to the row count so a tall side column cannot stretch an empty
card. Every `post-audit`, `add-branch`, `switch-branch`, `add-terminal`,
`add-user`, `toggle-user` and `reset-password` binding and permission gate is
unchanged.

**Audit (11)** — the 112px filter card holds From/To, Actor, Action, Entity type,
Entity id, Search and Export CSV. The white log table right-aligns and
monospaces the full timestamp and the entity id, and elides only the payload
inside its cell. The first loaded event is selected and a detail card below shows
the stored timestamp, branch, actor, entity and full payload JSON. Export still
uses the same six filter strings.

**Sync (12)** — four 126px metric cards show real values: queued pending events,
last applied-event cursor, cloud endpoint configured/not, and LAN bridge
running/stopped. The settings card pairs labelled Cloud origin, Device ID and
Secret inputs with Save settings, then Test connection, Push pending, Pull
remote and Refresh. The conflicts table and the resolve card keep their existing
actions. Only presentation state was added; no transport or conflict rule moved.

**Mobile (15)** — the pending view is a dashboard of cards: the HTTP warning, the
administrator LAN bridge with pairing/QR, phone scans awaiting a bill and pending
phone bills on the left; bridge status, the Review phone bills action and paired
devices with revocation on the right. The review view is a 50/50 card pair:
original evidence pages and selectable OCR on the left, the complete
supplier/invoice/lines/approve/retry/discard form on the right. A parsed line is
a full-width title followed by a 32px badge/Edit/Remove row, so a long medicine
name no longer competes with its actions. No phone, bridge, LAN or posting
behaviour changed.

Alignment rules are identical to Step 3a: left labels/headers, right-aligned and
tabular money/quantity/id/timestamp values, one width set per column, 16px card
padding, 12px page/card gaps, 32px buttons sharing one baseline, a left card
title with right meta/status on the same 50px header, and centred empty/loading/
error states. At 1180×820 the audit table keeps all six columns with full
timestamps, the four sync cards fit one row, and the mobile review keeps its
540px form beside the evidence card. Long data elides inside its cell; headers
do not. The `GridRow` selection/focus accent also gained an explicit `x: 0` so
it renders at the row's left edge.

Evidence: `docs/ui/capture-step3b.ps1` uses the isolated
`D:\DzyBills-temp\step3b-fixture`, signs in as `ui-check`, and captures eighteen
PrintWindow screenshots of the verified `dzybills-desktop` HWND at 1280×900 and
1180×820, including the lower branch/user forms and the mobile pending/review
sections. `docs/ui/verify-step3b.ps1` runs the seven workspace gates with the D:
target/temp and `-j1` configuration; all seven exited 0 and the workspace suite
reports **310 passed, 0 failed/ignored** (three new pure-helper tests).
`graphify update .` reports 5,638 nodes, 9,860 edges and 499 communities.

## Unslop pass · Home and Billing (2026-12-02)

Home and Billing were reviewed with the `unslop-anything` skill (detector plus a
fresh-context reviewer). The four icon-tiled metric cards became one 106px ledger
strip of tabular figures; the average bill now shows `—` when the day has no
completed bill; Billing cart rows are keyboard focus stops with a visible 2px
ring and Enter selection; the line footer and the duplicated tendered label were
corrected; the line count is plain text; and pages 0/13/16 gained a 14px right
gutter so the shell scrollbar no longer crosses their cards. Scores went from
16/24 to 19/24 (Outpatient). Evidence: [the unslop record](ui/unslop-home-billing.md)
and the visit in `.unslop-anything/visits/2026-12-02-2340-home-billing.md`.
The detector reads no `.slint` file (0 scanned); performance and screen-reader
output remain unverified. The working-set badge, the primary-action order and
merging Add medicines into the bill workspace are recorded as Ask first, not
changed.

## Unslop pass · remaining screens (2026-12-03)

Every authenticated screen is now on the fluid viewport: `viewport-width` is the
visible width and `viewport-height` is `max(visible, content)`, so the forced
1100px page that pushed buttons outside the 1280 client is gone. Prescriptions,
Ledger, GST, Returns and About were rebuilt to the Step 3a/3b grammar (52px page
head, filter card, white table card, side form card, centred empty state); their
inner `ScrollView`s and 1px `border-strong` boxes are removed, so the shell
`content-scroll` is the only vertical scroller on every page. About's working-set
badge no longer stretches into a full-width band. Sign-in is a centred 380px card
with labels attached to their fields instead of a window-height form. Count
labels ("0 entries", "8 events", "0 lines") are plain muted text rather than
success pills, Sync's four icon-tile cards became one ledger strip, the unused
`MetricCard`/`PanelTitle` components were deleted, and Inventory's GST·HSN and
Status columns were rebalanced so the HSN code and both chips are readable at
1180×820. Navigation and search icons are now vertically centred with their
labels and placeholders; the 18px sidebar icon previously sat ~7px above its
label in the 36px row.

Evidence: 36 strict-bounds captures in `docs/ui/unslop-screens-*.png`
(`capture-unslop-screens.ps1`), the legacy set in `unslop-legacy-*.png`, and
[the all-screens record](ui/unslop-all-screens.md).

## Direction and scope

Windows desktop pharmacy ERP, with one medical green accent, warm off-white canvas, white working surfaces, readable dense rows, square table edges and restrained 4/6 px control/panel corners. System Segoe UI and Tamil fallback stay installed-system fonts; numeric amounts use system Consolas for stable tabular figures. No asset packs, web engine, custom font downloads, blur, gradients or ornamental motion.

This is a polish pass over the existing Slint screens and Rust callbacks. Sync transport, cloud materialization, financial rules and permission mapping are outside scope. English remains the default. Tamil covers shell/navigation, screen headings, primary actions and Home copy; regulatory identifiers, record data and validation messages remain English.

## Current-state audit (before this pass)

- `apps/desktop/ui/main.slint:413–516`: thirteen navigation buttons share one header row with two wordmarks; this cannot fit the original 1180 px window. Selection has no persistent visual marker.
- `main.slint:518–757`: billing has no table header, the amount due is only 20 px, barcode Enter does nothing, quantity has no constrained width, and patient fields use placeholder-only labels. Cash tender/change is absent.
- `main.slint:571,918,1152,1569,1701,2040,2160,2288,2402,2518,2548,2595,2645`: individual records are separate rounded cards with repeated raw colours, consuming scan space and weakening column continuity.
- `main.slint:258–407`: setup/sign-in expand to the whole window, with long inputs and no compact language identity. GSTIN has no TN prefix hint.
- `main.slint:1351–1405`: daily sign-off exists, but its status is hidden from the main workflow.
- `main.slint:2337–2474`: account creation/reset password inputs are visibly unmasked.
- `apps/desktop/src/main.rs:84–112,2306–2327,2395–2425`: active branch and role data already exist. Home and process memory measurement do not.
- `apps/desktop/src/remote_ui.rs:34–102`: sync already supplies real busy/error/completion state; preserve it.
- `crates/storage/migrations/0008_active_branch.sql`: `app_settings(setting_key,value)` already exists. Reuse it for local UI language; a new settings table/migration would duplicate native structure.

## Token layer

Source: `apps/desktop/ui/theme.slint`; all screens import the same globals.

| Token | Value | Purpose |
|---|---|---|
| canvas / surface / subtle | `#f6f6f1` / `#ffffff` / `#eef2ed` | Window / working surface / quiet grouping |
| ink / muted | `#20352c` / `#52645b` | Primary and secondary text |
| accent / hover / pressed | `#176448` / `#12543c` / `#0d432f` | Actions and keyboard focus |
| accent-soft | `#e2efe6` | Selected navigation and success |
| divider / control-border | `#d8dfd6` / `#829187` | Rows / operable boundaries |
| error / error-surface | `#a32424` / `#fff0ee` | Named error feedback |
| warning / warning-surface | `#825409` / `#fff4da` | Attention, missing details, unsigned day |
| control/panel corners | 4 / 6 px | Consistent restrained shape |
| type | 13 / 14 / 15 / 20 / 30 px | Caption / body / strong / heading / amount due |
| spacing | 4 / 8 / 12 / 16 / 24 px | Common rhythm |

Type sizes are **logical pixels**. Slint scales them with the monitor scale factor:
at 125% the 13/14/15 px text becomes roughly 16/18/19 physical pixels, and at
150% roughly 20/21/23. A 125% capture (`docs/ui/pos-home-125.png`) confirms the
text stays crisp as it grows. The remaining constraint is layout, not glyph
clarity: the supported minimum client is 1180×820, so a 1366×768 screen cannot
fit the current shell without a separate responsive-layout pass. Custom Windows
scaling below 100% would also shrink physical glyphs and can reintroduce
pixelation; standard 100/125/150/175% scaling is the supported range.

Action buttons share hover, press, focus, disabled and selected states with stable bounds. Focus uses a 2 px medical-green border without animation. Native LineEdit/ComboBox retain editing and keyboard behavior. Feedback explicitly says Error/Success/Working/Attention, so colour is not the only signal. No looping or entrance animation is added to this keyboard-heavy application.

## Screen changes and intent

Implementation and verification notes are completed at the end of the pass. Planned structure:

- Shell: compact identity header, two rows of permission-filtered navigation, selected state, English/தமிழ் toggle, active branch/role footer and measured native-memory status.
- Home: today’s date, bills/sales and stock counts from the local database. TN compliance area shows configured branch state/GSTIN/licence, active pharmacist count, today’s scheduled register count and actual ledger sign-off. This is an operational checklist, never a legal certification.
- Billing: labelled scan/quantity controls, Enter-to-add, F2 barcode/F3 quantity/F4 payment/F8 complete, table headings, visible Schedule H/H1/X badges, required-prescription cue, large total, cash tender/change calculator. Financial save still uses the existing complete-bill callback and validates existing prescription rules.
- Inventory: shared rows and tokens, actual schedule badges and GST/HSN information; preserve receive/return/import callbacks.
- Register: shared dense rows, English regulatory terms, range empty state and print action.
- Ledger: clear sign-off action and real sign-off state; no fabricated compliance claim.
- GST/reports: shared type and numeric alignment, existing slabs/HSN and exports.
- Purchasing/returns/stock audit: shared row rules, lower card density, meaningful empty/disabled actions.
- Users/branches: shared surface/type, password masking, preserve administrator gates and branch/terminal callbacks.
- Sync/audit log: shared tokens/rows, real busy/error state, preserve permissions and all backend behavior.
- About: small “Why it stays light” surface with measured RSS and factual implementation details.

## Tamil glossary

Conservative UI Tamil; GSTIN, GST, HSN, Schedule H/H1/X, UPI and record identifiers stay English. Language changes only presentation, never stored business records.

| English | Tamil |
|---|---|
| Home | முகப்பு |
| Billing / New bill | விற்பனை / புதிய ரசீது |
| Inventory | இருப்பு |
| Prescription register | மருந்துச் சீட்டுப் பதிவேடு |
| Daily ledger | தினசரிக் கணக்கு |
| Returns | திரும்பப் பெறுதல் |
| Purchasing | கொள்முதல் |
| Stock audit | இருப்புச் சரிபார்ப்பு |
| Branches | கிளைகள் |
| Users | பயனர்கள் |
| Reports | அறிக்கைகள் |
| Audit log | செயல்பாட்டுப் பதிவு |
| Data sync | தரவு ஒத்திசைவு |
| Add to bill | ரசீதில் சேர் |
| Complete bill | ரசீதை முடி |
| Save medicine | மருந்தைச் சேமி |
| Sign in | உள்நுழை |
| Today | இன்று |
| Refresh | புதுப்பி |
| About DzyBills | DzyBills பற்றி |

## RSS measurement

Windows `K32GetProcessMemoryInfo(GetCurrentProcess(), ...)` returns this process’s resident working-set bytes (RSS proxy, including shared resident pages). A desktop-only Slint timer samples every 3 seconds and caches the formatted label in a property. No database/network queries run on that timer. Domain formatting uses integer decimal MB (`1 MB = 1,000,000 bytes`), rounds to a whole MB and reports unavailability explicitly. This is not private committed bytes, a benchmark, or a promised ceiling. The desktop owns the OS call with a documented safety justification; tests cover formatting independently.

“Slint native UI”, “SQLite local DB”, “No browser engine”, and “No background services” describe this desktop architecture. The optional reference cloud server is a separately launched program; remote sync uses an in-process, explicitly invoked worker. Low-memory claims must cite an observed build/workload and not invented marketing numbers.

## Before/after and finish gate

Before: crowded single-line nav, diffuse rounded record cards, no shared state tokens, no measured footprint, no Home or language choice. After intent: scanable operational shell, flatter data rows, billing focus, visible TN workflow facts and a measured native footprint.

Taste’s HTML/Chrome gate does not run against Slint. Apply its one-system, plain-copy, equal-edge and visible-state checks manually to native screenshots. Do not report `GATE: PASS` for a web check that did not run. Minimum native test target is 1180×820, default 1280×900; mobile/dark web rules are not applicable to this explicitly light desktop brief.

## Engineering and verification notes

- Slint is pinned to **1.9.2**. The newly installed Slint skill targets 1.17+; only compatible layout, token, interaction and polish guidance is used. No viewer, language server, MCP server or newer Slint feature was installed or enabled.
- UI/UX Pro Max's pharmacy search returned **Flat Design + Accessible & Ethical / Inventory Dashboard**; the style search returned **Fluent 2**. Its glass/bento alternatives were rejected as incompatible with this brief.
- Rust guidance applied: owned `Arc` handles only for stored callbacks, `Option` for unavailable RSS, typed language/cash-balance enums, integer paise and checked parsing, fallible settings calls, documented public APIs, and a safety justification for the Windows call. The plain C counter contains only unsigned integer fields, so zero initialization is valid; no reference or enum validity invariant is assumed. No allocator/profile/dependency overhaul was introduced.
- Measured token contrast: ink/canvas **12.05:1**, muted/canvas **5.81:1**, white/accent **7.11:1**, error/error-surface **6.68:1**, warning/warning-surface **5.96:1**. Operable control border/white is **3.31:1**. See `ui/contrast.txt`.
- Baseline: **161 tests passed** (70 domain + 69 storage + 5 remote integration + 17 cloud). This pass adds 10 domain and 4 settings tests; their final run is recorded separately, never inferred from the baseline.
- Initial final-build attempts failed because D: ran out of disk space (`rustc-LLVM ERROR: IO failure on output stream: no space on device`; release SQLite C compilation reported the same cause). The optional release cache created during this pass and this pass's incremental sessions were removed; pre-existing caches and source/user data were preserved. The recovery run disables incremental compilation only through its process environment (`CARGO_INCREMENTAL=0`) and runs the requested Cargo gates sequentially. Release size and RSS must remain unreported until a binary actually builds and runs.
- `scripts/verify-ui.ps1` records each actual command and exit code. `scripts/ui-smoke.ps1` uses native Windows UI Automation and System.Drawing against an isolated fixture created by `cargo run -p dzybills-desktop --example ui_smoke_seed -- <new-db-path>`; it never overwrites an existing database and always closes its own desktop process. Screenshots are fixture data, not customer evidence.
- Graph update completed at this stage: **4,620 nodes / 7,414 edges / 415 communities**. Graphify warned that 13 SQL files lacked `tree_sitter_sql`, six metadata JSON files yielded no nodes, and community names need a later semantic relabel. No dependency or paid semantic extraction was added.

## Purchasing catalogue and direct bills

Purchasing now has **Purchase bill** and **Purchase orders & suppliers** modes.
The catalogue panel uses the existing warning/success surfaces, shows an explicit
load action before the seed completes, and reports real worker batch progress.
The bill form uses labelled native edits/choices, shared focus tokens, an inline
medicine confirmation panel, checked paise previews, and expandable ordered bill
history. Purchase permission gates the screen and callbacks. Busy/error/success
feedback sits above the scrollable form so validation stays visible.

The new form locally gives its native control children the full allocated width
and height. The existing shared wrappers center their children at intrinsic size;
changing those wrappers would affect other screens and is outside this slice.
This local sizing preserves the established palette, native editing, tab order,
and visible focus without changing another screen's controls. Slint remains
**1.9.2**; no new assets, dependencies, themes, or storage semantics were added.

The local reference catalogue now checks after an authenticated login or completed
onboarding and seeds once on its existing background worker when needed; screen
switches do not restart the worker. The Purchase orders & suppliers panel has a
single scroll owner for its bounded line list to avoid nested Slint 1.9.2 scroll
views. Runtime build/gate results and HWND-verified captures are recorded in
`ui/pos-pass-b1.md` after verification.

See [purchase flow](purchase-bills.md) and [catalogue confirmation](medicine-catalog.md)
for fields, default values that need confirmation, seed triggers, and retry rules.
Fresh Cargo verification is recorded in `ui/purchasing-verification.txt`; isolated
native interaction evidence and any limits are recorded in `ui/purchasing-smoke.txt`.

The final six Cargo gates pass with **221 tests**: 85 domain, 104 storage, 5 remote
integration, 17 cloud integration, and 10 desktop presentation tests. The new
tests cover whole quantities/calendar dates, required/zero cost, exact paise,
repeated-line/overflow previews, catalogue defaults without inferred conversion,
unique master resolution, duplicate feedback, and ordered history presentation.
Verification reused the requested C: target with incremental/debug data disabled;
a missing generated SQLite binding in that target was regenerated by explicitly
selecting its default bundled build (`LIBSQLITE3_SYS_USE_PKG_CONFIG=0`). No caches
or user data were deleted. Native fixture loading confirmed all 244,579 catalogue
rows and version 1 while retaining the fixture's original three tenant masters.
Native captures verify the empty/loading/ready panel, existing orders tab,
catalogue selection, inline-panel entry, and form bounds at 1180×820. The native
automation could not complete scrolling through the confirmation form and timed
out; posting/history expansion/duplicate retention and keyboard focus traversal
remain unverified in a running window. No capture of those states is claimed.

## Mobile companion · Phase 1

The Mobile screen follows the same two-row navigation, restrained panels,
`DataRow` lists and native editing/selection behavior. Administer gates the LAN
controls, QR/manual pairing and device administration; Bill gates pending scans;
Purchase gates pending purchase evidence and its explicit approval flow.
The content scrolls beneath a fixed heading, working state and error feedback.
Pairing uses native rectangles with an integer module scale and a four-module
quiet zone, using the existing ink/surface tokens without an image asset pack.
The HTTP/Private firewall/LocalSubnet warning stays explicit, as do unavailable
LAN detection, expired codes, revoked phones and failed acknowledgements.

All mobile database/network work runs on a dedicated worker with the existing
Tokio runtime. Slint only drains bounded results and formats the countdown.
Ordinary barcode entry and mobile scans share the same candidate/quote helper;
mobile acknowledgement follows actual insertion into the billing cart. No new
screen implicitly posts a sale or purchase. See [mobile bridge](mobile-bridge.md)
for lifecycle, permissions and manual recovery.

## Mobile purchase evidence · Phase 2

Pending rows show supplier/invoice hints, page count, UTC time, originating phone
and a textual `needs_review` badge. The detail view replaces the bridge overview
with two independently scrolling columns: original JPEG/page OCR on the left,
and supplier/invoice, draft-line corrections and approvals on the right. It uses
the same palette, native edits/choices and dense rows at 1180 × 820 and larger.
Missing or unsafe image paths have a named warning while OCR remains available.

Unknown fields stay blank. Each retained line shows raw evidence, heuristic
confidence and its source review flag; corrections require explicit reapproval.
Branch-master search maps stable medicine IDs. The inline catalogue panel reuses
Purchasing's existing callbacks and classification/conversion confirmation, then
requires explicit mapping of the created master. Supplier creation returns to the
existing Purchasing flow. Actual per-unit prices remain the operator's input.

The form distinguishes a rejected post from a successful post whose upload status
is stale. The latter identifies the persisted bill and offers acknowledgement-only
retry, with a process-lifetime guard against reposting that upload. Discard needs
a reason and is unavailable after confirmed posting. Purchase permission and
branch/terminal scope remain enforced by existing public storage APIs.

## Final verification (2026-11-30)

- All seven gates on the final source exited 0: `fmt`, workspace `check`,
  workspace `test`, domain+storage Clippy, cloud Clippy, bridge Clippy and the
  desktop build. The gate record is `docs/ui/mobile-phase2-verification.txt`;
  the desktop build was rerun against the final source and exited 0 in 2m35s.
- Tests: **269 passed**, 0 failed/ignored — bridge 28, cloud 17, desktop 30,
  domain 85, storage 109 (104 unit + 5 remote).
- Native RSS observed in the status pill: **158 MB** at the 1180x820 review and
  **174 MB** at the 1280x900 capture. This is a measured working-set snapshot
  for the synthetic fixture, not a promised ceiling or a comparison.
- Screenshots (synthetic fixture, never customer data):
  `docs/ui/mobile-review-1180.png`, `docs/ui/mobile-review-1280.png` and
  `docs/ui/mobile-posted-stale.png`.
- Native UI Automation covered pending evidence, mapping/corrections, approval,
  posted/stale-status retry, duplicate rejection, discard, incomplete evidence,
  the post-scroll clamp and the 1280x900 footer. Phone camera/ML Kit, physical
  LAN, full catalogue import, supplier/master creation, branch-switch restart
  and history/Inventory refresh remain unverified.
- Graph after `graphify update .`: 5,317 nodes / 9,253 edges / 458 communities,
  with the documented missing SQL grammar and empty metadata warnings.
- Limits: unencrypted LAN HTTP, memory-only unsaved corrections, a
  process-lifetime repost guard and no durable upload-to-bill link.
