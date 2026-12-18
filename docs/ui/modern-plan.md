# Modern medical POS · M1

Kind: native pharmacy counter software, Slint 1.9.2.
Design: user-specified bright medical teal, Segoe UI / Consolas, 208px sidebar,
56px white top bar, 20px content gutters, 12px cards, 8px controls, 36px bill rows.
Voice: direct operational labels; plain validation and permission explanations.

## Goal and boundaries

Modernize theme, shell, Home and Billing. Preserve callbacks, permissions,
barcode/quantity flow, session Hold, print/save, prescription validation and
F2/F3/F4/F8. No storage, bridge, cloud, medicine-search or discount API changes.
The supplied detailed design authorizes implementation of this bounded pass.

## Phases

- [complete] Inspect theme, UI, existing metrics and HWND fixture capture.
- [complete] Implement modern theme, sidebar, Home and Billing (now inherited in the restored checkout).
- [blocked] Compile and inspect native windows at both supported client sizes: concurrent design replacement / Slint compilation failures.
- [complete] Run seven Cargo gates with requested D: target/temp configuration; exact failures recorded.
- [complete] Update docs, evidence and AST knowledge graph; no process from this pass remains running.

## Findings

- Existing seven-gate and PrintWindow scripts are in docs/ui/*pos-pass-a.ps1.
- Existing Home refresh lives in ui_support.rs; leave that file untouched.
- A small presentation callback in main.rs can derive units sold and average
  bill from the existing branch-scoped gst_report(date,date), gated by Reports.
- Root planning files belong to the concurrent billing-core work; do not edit.
- UI/UX Pro Max pharmacy result: Flat Design + Accessible & Ethical, inventory
  dashboard, pharmacy green / trust blue / clean white. The broad dashboard
  design-system search returned unrelated marketing layout; do not apply it.
- Taste's web heroes, effects, font downloads, loops and Chrome checks do not
  apply to this explicit native POS brief. Apply one system, equal edges,
  factual data, plain labels and native screenshot review instead.
- rust_diagnostics is not installed (tool discovery returned no results).
  User-requested seven Cargo commands remain the verification authority.
- After server restarts the checkout advanced to 567705d with later dashboard,
  search/discount, loyalty and screen work already committed. Preserve all of it;
  do not restore the original seven-column billing UI over newer user work.
- Fresh evidence now describes the current checkout, not the historical M1-only
  source. Existing modern Home images are historical; Billing images are missing.
- First compile was cancelled by the server restart. Second seven-gate run was
  also cancelled; fmt completed with exit 0 (2.05s). Resume remaining gates.
- openchamber_report discovery returned no tool after the restart. Report status
  in the final response if it remains unavailable.
- The shared theme/main.slint were actively rewritten while verification ran:
  theme is now blue/gray, 1px control / 3px panel corners, 28px controls. New
  ModuleTab/HeaderLink/SectionBar imports replace NavButton in the import list,
  while in-flight sidebar references produced Unknown element NavButton errors.
- Final gate exits: fmt 0; check 101; test 101; domain+storage Clippy 0;
  cloud Clippy 0; bridge Clippy 0; desktop build 101. Test execution count is 0
  (compilation failed before libtest). Build later saw a top-level parse error at
  main.slint:5774. These are actual results against a changing shared checkout,
  not one stable source snapshot.
- No fresh screenshot run was started because the rebuilt binary failed.
  Existing modern Home PNGs/proof are historical. Modern Billing PNGs remain
  outstanding. Updated capture script passes PowerShell parser checks only.
- graphify update . exited 0: 3,320 nodes / 8,603 edges / 164 communities;
  39 zero-node metadata files and 48 SQL files without tree_sitter_sql warned.

## Next step

Parent decision: coordinate ownership of the actively changing theme/shell before
resuming modern presentation work. Then rebuild, rerun affected gates and execute
capture-modern.ps1 against the newly built binary. Do not use -Resume across
source changes; retain modern-gates/ as the failed evidence record.
