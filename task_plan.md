# Billing core implementation plan

## Goal
Implement branch-scoped POS medicine search, FEFO-backed quote details, real line discounts, persistence, and net-aware returns without editing `apps/desktop`, `crates/bridge`, or changing cloud behavior.

## Phases
- [done] 1. Add red domain/storage tests and record current API constraints.
- [done] 2. Implement domain discount validation and discounted tax arithmetic.
- [done] 3. Implement medicine search, FEFO quote details, invoice persistence, and returns.
- [done] 4. Add migration and POS billing documentation; update permitted call sites.
- [done] 5. Format, update graph, and run requested verification with isolated Cargo target.
  - `cargo fmt --all -- --check`: clean.
  - `cargo test --workspace --offline` (`CARGO_TARGET_DIR=F:\dzybills-verify-target`):
    310 passed, 0 failed, exit 0.
  - clippy `-D warnings`: domain+storage 0, cloud 0, bridge 0.
  - `cargo build -p dzybills-desktop --offline`: exit 0 (8m52s).
  - `graphify update .`: exit 0, 5,687 nodes / 9,913 edges / 493 communities.

## Decisions
- Keep `tax_inclusive_line(units, price, gst)` unchanged for existing cloud/legacy semantics; add a separate discount-aware helper.
- Calculate discounts independently for each FEFO allocation, then aggregate quote/invoice totals; never invent one batch detail for mixed allocations.
- Search accepts an optional actor ID and permits `Bill` or `ManageInventory`; `None` remains trusted internal context.

## Errors Encountered
| Error | Attempt | Resolution |
|---|---:|---|
| None yet | 0 | — |

## Next Step
None outstanding for the billing-core scope. Re-run the seven gates with
`docs\ui\verify-billing-pos.ps1` only if `apps\desktop` or the Slint UI changes again.
