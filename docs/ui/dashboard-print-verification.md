# Dashboard and print customization · STEP 2b · 2026-12-01

The desktop consumes the new dashboard/print-settings APIs without changing
storage, bridge or cloud behavior. Source changes are confined to
`apps/desktop/src/main.rs`, `apps/desktop/src/ui_support.rs` and
`apps/desktop/ui/main.slint`, plus documentation and native evidence.

## Cargo gates

All seven requested gates exited **0** on the final source at
**04:26:22–04:34:32 +05:30, 2026-12-01**:

| Gate | Exit | Seconds |
|---|---:|---:|
| `cargo fmt --all -- --check` | 0 | 0.75 |
| `cargo check --workspace --offline -j1` | 0 | 100.48 |
| `cargo test --workspace --offline -j1` | 0 | 200.47 |
| domain + storage Clippy, all targets, `-D warnings` | 0 | 1.20 |
| cloud Clippy, all targets, `-D warnings` | 0 | 0.69 |
| bridge Clippy, all targets, `-D warnings` | 0 | 0.69 |
| `cargo build -p dzybills-desktop --offline -j1` | 0 | 185.37 |

Tests: **307 passed / 0 failed / 0 ignored / 0 measured / 0 filtered out**.
Bridge **28** (3 unit + 25 integration), cloud **17**, desktop **48**, domain
**96**, storage **118** (113 unit + 5 remote). The previous 299 tests remain;
eight desktop presentation tests cover money/units/GST formatting, tender split,
top-five rendering, form normalization and width/copies/text validation, labelled
sample reflow/visibility and honest text-output messages.

Commands run from `D:\Projects\DzyBills`. Every Cargo gate supporting a jobs
option uses **-j1**, with `CARGO_TARGET_DIR=D:\DzyBills-catalog-target`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0` and `TMP=TEMP=D:\DzyBills-temp`.
No unrelated caches, projects or pharmacy data were removed.

Exact commands, exits, durations and initial/final source hashes are recorded in
[results.json](dashboard-print-gates/results.json),
[run.json](dashboard-print-gates/run.json) and
[suite totals](dashboard-print-gates/test-counts.txt).

The focused eight-test run exited **0**, and its initial desktop build exited
**0**. The first compile attempt intentionally exposed the absent helpers; a
subsequent two-minute shell budget stopped compilation (exit 143), then the
longer-budget rerun completed. These are not reported as final failures.

The specialized `rust_diagnostics` MCP was not exposed in this session's tool
catalog (discovery returned no tools). The requested local Cargo gates above
were run directly; no MCP diagnostic result is claimed.
The unavailable supplemental payloads were `rust_diagnostics[mode=full,
workingDirectory="D:\Projects\DzyBills\apps\desktop"]` and
`rust_diagnostics[mode=test, workingDirectory="D:\Projects\DzyBills\apps\desktop"]`.

## Native evidence

`capture-dashboard-print.ps1` creates a fresh isolated synthetic fixture with
the existing `ui_smoke_seed.exe`, verifies the DzyBills process/HWND and client
dimensions, and uses client-only `PrintWindow`. It does not open a LAN listener,
modify firewall rules, dump the whole UIA tree or use `Bitmap.Clone`.

The final native command, `powershell.exe -NoProfile -ExecutionPolicy Bypass
-File docs\ui\capture-dashboard-print.ps1 -ExerciseOutput`, exited **0** with
**5 screenshots / 12 successful checks / 0 errors / 0 forced desktop closures**.
Owner, Cashier and Auditor desktop stderr were all empty. Source hashes still
match the seven-gate run, and the captured binary SHA-256 is
`6D0BBAD5120280BDFD98FBB39DBCE783864E106F7F85E144170B024D46DB43F5`.

The native run verifies:

- Real Home fixture totals: 2 units / ₹20.00 sale, ₹2.14 GST, 298 stock units,
  ₹1490.00 landed-cost value and ₹2980.00 MRP value, with the actual top medicine.
- Horizontal text/button bounds at both requested sizes, including all 58 columns
  of the widest preview at 1180×820.
- Actual preview line wrapping at 32/42/58 characters, and all five section
  visibility switches removing and restoring the renderer output.
- Copies `4` rejected, `2` accepted, identity/footer save and Reload persistence;
  the persisted JSON is checked in the isolated fixture database.
- With auto-print off, saving a sale creates no receipt file. With it enabled,
  saving a second sale creates and opens one configured 32-character text file.
  Its identity, footer and all five hidden sections are checked; manual reprint
  reopens the same file. The status describes two **requested** copies and no
  submitted printer job. Only the editors opened by this run are closed.
- Cashier can read settings/preview with Save and all editors disabled. Auditor
  has no Print settings navigation and Home withholds the Reports point-outs.

See [capture proof](dashboard-print-capture-proof.json),
[native log](dashboard-print-native-run.txt),
[actual fixture receipt](dashboard-print-receipt-32.txt), and the per-size
`dashboard-home-*-bounds.json` / `print-settings-*-bounds.json` files.

Home's lower compliance entries require the page's vertical scroll at 1180×820;
all totals, payment rows, top medicine and stock/expiry counters fit in the first
viewport. Twelve-bill lists and five-medicine rankings naturally increase page
height. This is not a claim that every possible record fits without scrolling.
The longest 500-character footer and physical printer hardware are not covered by
the native run; text-length validation and renderer wrapping have automated tests.

Native screenshots:

- [Home 1280×900](dashboard-home-1280x900.png)
- [Home 1180×820](dashboard-home-1180x820.png)
- [Print settings 1280×900](print-settings-1280x900.png)
- [Print settings 1180×820](print-settings-1180x820.png)
- [58-column preview at 1180×820](print-settings-58-1180x820.png)

The fixture is not customer evidence. No physical printer job or actual copies
are claimed: one receipt text file opens in Notepad, and copy requests remain an
explicit operator action in its print dialog.

## Knowledge graph

`graphify update .` exited **0**, AST-only: **5,586 nodes / 9,779 edges /
482 communities**. No paid semantic extraction ran. The graph exceeds 5,000
nodes and its HTML uses the aggregated community view. Warnings: 30 zero-node
files, 17 SQL files lacking `tree_sitter_sql`, and hub-name fallback community
labels. See [graphify output](dashboard-print-graphify.txt).
