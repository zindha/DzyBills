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
- [in_progress] Implement modern theme, sidebar, Home and Billing.
- [pending] Compile and inspect native windows at both supported client sizes.
- [pending] Run seven Cargo gates with requested D: target/temp configuration.
- [pending] Update docs, evidence and AST knowledge graph; close capture process.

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

## Next step

Implement and compile Slint 1.9.2-compatible reusable presentation components.
