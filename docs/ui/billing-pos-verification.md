# Billing POS STEP 1 verification · 2026-12-01

The final source changes are limited to a plain **Up/Down** suggestion hint,
the aligned **56px Disc %** header/value column, and **6px Payment gaps**.
The customer-card constructor boundary remains in place. Storage, bridge,
cloud, FEFO, tax, rounding, discount and payment semantics were not changed.

## Final native run

`capture-billing-pos.ps1` exited **0** with **3 screenshots / 7 successful
checks**, no recorded errors or forced cleanup, and empty desktop stderr.
The process used a fresh synthetic fixture and closed normally. No mobile
bridge/LAN listener was started and no firewall rule was changed.

Captured binary: `D:\DzyBills-catalog-target\debug\dzybills-desktop.exe`.
SHA-256: `57BAE72A8DC43720E2DB7DB9EDAFF8F004AB4141CF4D4E3DF7060B411B8D0A65`.

- [1280×900 Billing](billing-pos-1280x900.png)
- [1180×820 Billing](billing-pos-1180x820.png)
- [1280×900 suggestions](billing-pos-search-1280x900.png)
- [Capture proof](billing-pos-capture-proof.json), [native log](billing-pos-native-run.txt),
  [1280 bounds](billing-pos-1280x900-bounds.json), [1180 bounds](billing-pos-1180x820-bounds.json)

The run covers barcode/name entry, a medicine without a barcode, debounced
three-result suggestions, Up/Down/Enter/Esc, no-result feedback, F2/F3, mouse
row selection/reselection, invalid-discount retention, Hold/resume and Clear.
Disc % / Disc ₹ / Amount ₹ change from **0 / 0.00 / 30.00** to
**10.5 / 3.15 / 26.85** for the selected three-unit Paracetamol row.
F4/Right/F8 later saves UPI with **1050 bp / 105 paise discount / 895 paise
line net / 900 paise rounded invoice total**, checked in the fixture database.

All twelve column headings, the discount editor and the full Payment card fit
at both requested client sizes. At 1180×820 the bottom shortcut legend is below
the initial viewport; the shell remains the only Billing scroll owner.

The lean helper filters UI Automation queries, refreshes editor handles after
re-quoting, allows mouse press/release timing, and waits between payment/save
keys. Client-only `PrintWindow` avoids whole-tree capture dumps and `Bitmap.Clone`.

## Cargo evidence

The final run, **02:51:03–02:59:14 +05:30 on 2026-12-01**, passes all seven
gates: **fmt 0 / check 0 / test 0 / domain+storage Clippy 0 / cloud Clippy 0 /
bridge Clippy 0 / desktop build 0**. Tests total **289 passed / 0 failed /
0 ignored / 0 measured / 0 filtered out**: bridge **28**, cloud **17**,
desktop **40**, domain **92**, storage **112** (107 unit + 5 remote).

All Cargo operations with a jobs option use **-j1**. The recorded environment is
`CARGO_TARGET_DIR=D:\DzyBills-catalog-target`, `CARGO_INCREMENTAL=0`,
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, and
`TMP=TEMP=D:\DzyBills-temp`. Current source hashes match the final run, and the
desktop binary after all gates still matches the captured SHA-256 above.
The compiled binary is **82,861,568 bytes**, last written **02:54:12 +05:30**;
the final build gate reused it and exited 0. No capture process remains running.

The seven single-job gate commands, exits and durations are recorded in
[results.json](billing-pos-gates/results.json). Environment and source hashes
are in [run.json](billing-pos-gates/run.json); per-suite results are in
[test-counts.txt](billing-pos-gates/test-counts.txt).

## Knowledge graph

`graphify update .` exited **0**: **5,490 nodes / 9,553 edges / 484 communities**,
with **0 input / 0 output tokens**. See [graphify output](billing-pos-graphify.txt).
The graph exceeds 5,000 nodes, so its HTML uses the aggregated community view.
Warnings: **25 files produced zero nodes**, **17 SQL files lack `tree_sitter_sql`**,
and community labels use hub-name fallbacks until a semantic relabel. This was
the requested AST-only update; no paid semantic extraction or dependency install ran.
