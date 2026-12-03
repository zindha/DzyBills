# Expiry entry and counter keyboard verification

The implementation is confined to `BusinessDate` and desktop input/presentation.
`BusinessDate::parse`, ISO storage and invoice/report structures keep their
existing behavior. The shared storage billing/returns files and bridge/cloud
semantics are outside this change.

The domain cases cover MM/YY, MM/YYYY, ISO month and exact-day dates,
two-digit-year mapping, 1900–2999 boundaries, 28/29/30/31-day month endings,
century leap-year rules, impossible inputs, zero-padded display and receipt
validation through the final day of an expiry month. Desktop pure tests cover
purchase/mobile conversion, contextual errors, preview/history presentation,
unchanged original evidence and preservation of an existing exact expiry day
when an unrelated field changes.

`verify-expiry-entry.ps1` runs the seven requested Cargo gates sequentially,
offline with `-j1` where supported. It sets:

```text
CARGO_TARGET_DIR=D:\DzyBills-catalog-target
CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0
CARGO_PROFILE_TEST_DEBUG=0
TMP=D:\DzyBills-temp
TEMP=D:\DzyBills-temp
```

Each executed command, exit status and duration is recorded in
`expiry-entry-gates/results.json`, with stdout/stderr per gate and the actual
test-suite summaries in `test-counts.txt`.

`verify-purchasing-scroll.ps1` starts from a fresh synthetic fixture whose
reference catalogue is empty. It switches Purchasing modes during the initial
catalogue load and while a search is focused, waits for the ready state, and
checks the app at 1180×820 and 1280×900. The shell `content-scroll` is the sole
scroll owner for screen 6: catalogue results, bill history, PO lines and order
rows keep natural height and remain reachable by scrolling the page. The script
asserts that Purchasing UIA bounds fit within the client with a 16 px right
inset and that supplier, PO and payment actions remain present. Screen 6 uses
the shell's visible width instead of its legacy 1100 px minimum, and derives the
shell viewport height from the content stack's preferred height. Slint 1.9.2's
automatic viewport sizing otherwise sees only the stack's explicit
`min-height: visible-height`, producing no vertical range even when children
extend below the viewport. Other screens retain their existing minimum-height
calculation. The PO/supplier
panels share the available width; expected date/notes and order/payment actions
use separate rows. Purchase bill history follows the full-width invoice form.
Catalogue search results and bill lines retain their dense grid presentation.
The script also captures the Purchase bill mode at both target sizes. It
records the binary hash, UIA evidence, errors and HWND-verified screenshots in
`expiry-purchasing-scroll-proof.json` and `expiry-purchasing-*.png`.

`verify-expiry-focus.ps1` creates a separate fresh isolated fixture and uses
Windows UI Automation and actual Enter key presses. It checks receipt, medicine
creation, PO and purchase-line focus chains, search restoration and billing
barcode behavior. It reads the isolated SQLite fixture to verify month-end ISO
storage, exactly one new medicine master, the posted bill/line join and that
advancing to an action button does not post stock. It scrolls the shell to reach
the medicine conversion fields and bill history; Enter advances the text fields
and Space explicitly confirms the native classification checkbox. It records
the binary hash, focus assertions, errors and HWND-verified 1280×900 screenshots
in `expiry-focus-proof.json` and `expiry-*.png`. Both scripts close their own
desktop process and never start the LAN bridge or change firewall settings.

Slint 1.9.2 focus restoration uses a 50 ms timer with `focus()` only. A minimal
compiler probe showed that calling the `PurchaseEntry.select-all()` wrapper
from that timer panics in this compiler version; clearing search after a valid
Add line provides a fresh input without that wrapper call. Native dropdowns
and classification confirmation retain their standard keyboard behavior.
Purchasing deliberately has no nested `ScrollView` and no separately bounded
workspace height. This avoids recursive nested-scroll geometry in Slint 1.9.2
during catalogue loading and mode changes; the shell scroller handles long line
lists and history while leaving the full form reachable.

The dedicated `rust_diagnostics` tool and standalone Slint viewer are not
installed. The requested Cargo gates and native desktop verification provide
the recorded checks. The AST-only `graphify update .` refreshes the code graph;
its SQL coverage remains limited by the missing `tree_sitter_sql` dependency.

## Purchasing scroll verification

The native scroll run on 2026-12-01 used fixture
`D:\DzyBills-temp\purchasing-scroll-fixture-13`;
read-only SQLite checks confirmed zero reference-catalogue rows before launch.
The binary SHA-256, loading/ready transitions and no-crash assertions are in
`expiry-purchasing-scroll-proof.json`. Captures cover loading and ready states at
both 1180×820 and 1280×900 (`expiry-purchasing-loading-*.png`,
`expiry-purchasing-ready-*.png` and `expiry-purchasing-bill-*.png`). Six UIA
horizontal-fit checks passed: loading, ready and Purchase bill at each size.
The rightmost exposed control was at client x=1160/1260, leaving 20 px inside
the respective 1180/1280 client width. All six supplier/PO/payment actions were
present in the two-column mode, including Record payment, Mark received and
Cancel order. Visual inspection confirmed no horizontal scrollbar or clipped
right column at either size. UI Automation observed the search-loading
state during the focused mode switch, and the status, PO Add line and Create
order controls remained at or below 72 px high. Desktop stderr was empty.

## Seven-gate snapshot — 2026-12-01

All seven gates were rerun after the Purchasing layout patch with the environment
above. Each exited 0: fmt, workspace check, workspace test, domain/storage
Clippy, cloud Clippy, bridge Clippy and desktop build. Cargo commands accepting
job counts used `-j1`. Exact commands and durations are in
`expiry-entry-gates/results.json`.

Workspace tests passed **282 tests**, with zero failed or ignored across 11 test
binaries; four documentation-test suites each ran zero tests. Suite counts:

| Suite | Passed |
| --- | ---: |
| Bridge unit | 3 |
| Bridge integration | 25 |
| Cloud library unit | 0 |
| Cloud binary unit | 0 |
| Cloud auth | 3 |
| Cloud HTTP | 5 |
| Cloud store | 9 |
| Desktop unit | 33 |
| Domain unit | 92 |
| Storage unit | 107 |
| Storage remote integration | 5 |

The source check also confirms no nested Purchasing `ScrollView`, no fixed
460 px supplier panel, and the screen-6 visible-width exception in the shell.
