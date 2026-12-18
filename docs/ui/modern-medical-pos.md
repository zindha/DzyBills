# Modern medical POS · M1

The M1 shared theme and shell replaced the earlier deep blue / square POS styling
with the requested light medical palette. The implementation uses a `#F6F8FB`
canvas, white cards, `#E6EAF0` borders, `#0F766E` primary actions and `#CCFBF1`
selected navigation. Card corners are 12px, controls 8px and badges pill shaped.
Cards use borders only. System Segoe UI remains the UI face; money uses Consolas.

The 208px sidebar groups Counter, Records and Admin links under the existing
permission checks. The 56px white top bar carries the current screen, branch and
terminal, business date, English/Tamil controls and the authenticated display
name. The canvas has 20px gutters. Hover/press feedback is 140ms and does not move
control bounds. The keyboard focus border stays immediate.

Lucide SVG files remain local and small. Slint 1.9.2 supports their runtime
`Image.colorize` treatment, as demonstrated by the native Home capture already
recorded with this pass. No icon font or downloaded font is needed. Tinting uses
Slint's actual `colorize` property; `Image.color` is not the tint property.

## Original M1 boundaries and restored checkout

The initial M1 work changed `theme.slint`, the shell/Home/Billing in `main.slint`,
small `main.rs` presentation glue, and native capture/gate scripts. It retained
the barcode/quantity callbacks, prescription requirements, payment and printing,
session Hold, Clear, permissions and F2/F3/F4/F8. It did not modify storage,
bridge or cloud code and did not wire medicine search or discount APIs.

After the server restarted, the shared checkout had advanced to commit
`567705d`, with additional ongoing work in the workspace. The modern shell was
already committed. Later work had replaced the initial four metric cards with a
ledger-style metric strip and expanded dashboard details; Billing already had
real name search, discounts, batch details, loyalty and customer selection.
Those later changes are retained. Current screenshots and fresh gates therefore
verify the current checkout, rather than claiming to represent the original
seven-column, barcode-only M1 version.

The original single Home refresh used existing daily ledger / GST report data
for sales, count, dispensing units and an integer-paise average. The current
dashboard uses its later actor-aware summary. Existing records remain the only
source of displayed figures; no trend or delta is invented. TN compliance is an
operational checklist, not a legal certification.

Other modules continue inside the shared shell. The current shell owns content
scrolling; legacy forms can extend vertically. Their detailed layouts and later
functional changes are described by their own verification records.

## Reproduce the native evidence

From the project root, run `docs/ui/verify-modern.ps1`, followed by
`docs/ui/capture-modern.ps1` after building the existing `ui_smoke_seed` example.
`verify-modern.ps1 -Resume` preserves successful gate records if a harness
restart interrupts the sequence. Only use Resume when the source is unchanged.

All Cargo commands use `D:\DzyBills-catalog-target`, incremental compilation and
dev/test debug data disabled, `TMP=TEMP=D:\DzyBills-temp`, and `-j1` where the
command supports jobs. The seven commands are fmt, workspace check/test,
domain+storage Clippy, cloud Clippy, bridge Clippy and desktop build.

The capture creates a fresh isolated SQLite fixture under D:, authenticates its
synthetic verification account and checks the DzyBills process, window title,
HWND ownership and exact client dimensions before client-only `PrintWindow`.
It never captures OpenChamber. It does not start a bridge or modify networking
or firewall settings. It closes its own desktop in a `finally` block.

Required outputs are `modern-home-1280x900.png`, `modern-home-1180x820.png`,
`modern-billing-1280x900.png` and `modern-billing-1180x820.png`. Proof, bounds,
native stderr and actual gate exits/counts sit beside them. Tamil Home is an
additional capture. The script records overflow and below-viewport content
explicitly; a screenshot is not evidence of physical printer output.

Taste's HTML/Chrome gate does not execute against Slint. Its one-system,
equal-edge, plain-copy and real-data checks are reviewed in native captures.
No web `GATE: PASS` is claimed.

## Recovery verification · 2026-12-11

The restored checkout changed during verification. Another active presentation
pass rewrote the shared theme back to blue/gray, with 1px control / 3px panel
corners and 28px controls. `main.slint` was also being changed from sidebar to
module-header components. This conflicts with the original M1 direction.
The recovery did not overwrite or revert that work.

All seven requested commands were run with the specified environment:

| Gate | Exit | Seconds |
|---|---:|---:|
| fmt | 0 | 2.05 |
| workspace check | 101 | 163.46 |
| workspace test | 101 | 29.29 |
| domain + storage Clippy | 0 | 17.14 |
| cloud Clippy | 0 | 4.04 |
| bridge Clippy | 0 | 10.10 |
| desktop build | 101 | 53.45 |

**Tests executed: 0.** Workspace test failed during Slint compilation, before
libtest started. Check/test reported `Unknown element 'NavButton'` after the
import list changed while sidebar references remained. The build then reported
a top-level parse error at `main.slint:5774`. These logs describe different
moments in a changing checkout; the source hashes must not be presented as a
single successful verification snapshot.

Actual command records are in [results.json](modern-gates/results.json), with
stdout/stderr per gate and initial source hashes in [run.json](modern-gates/run.json).
The previous 1280×900 and 1180×820 Home PNGs and their original proof remain
historical evidence. Fresh Billing PNGs are still missing. No new capture run
was started against the obsolete binary after the build failed. The updated
capture script passes PowerShell syntax checks, but its revised field lookup
and current UI interactions remain unverified.

`graphify update .` exited 0 and produced **3,320 nodes / 8,603 edges / 164
communities**. It warned about **39 zero-node metadata files** and **48 SQL
files without tree_sitter_sql**, and used hub labels for changed communities.
The raw record is [modern-graphify.txt](modern-graphify.txt).

No desktop or other background process launched by this recovery remains
running. Resume requires coordinating ownership of `theme.slint` / `main.slint`,
then compiling a stable source state and producing the four required native
captures. This recovery does not claim completion of the original visual brief.
