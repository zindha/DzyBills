# P1-12 Phase C2 Daybook & Promise Replication Implementation Plan

**Spec:** Continuation of P1-11 (ledger payments). Design approved by user 2026-12-16 ("Approved" on the Phase C2 proposal). Goal: daybook expenses, daily cash reconciliations and promise orders replicate and apply live across terminals of a branch. Out of scope: stock transfers (cross-branch; separate slice).

## Stage 1 — emit + cloud

- [x] `create_expense` / `delete_expense` enqueue `expense/create|delete` in-transaction.
- [x] `save_cash_reconciliation` enqueues `cash_reconciliation/create` (first save) or `update` (re-save) with the stable row id and full component snapshot.
- [x] `create_promise_order` transactional + `promise_order/create`; `fulfil_promise_order`/`cancel_promise_order` transactional, enqueue full-snapshot `promise_order/update` only when a row changed.
- [x] Cloud migration 0009 (`cloud_expenses`, `cloud_cash_reconciliations` unique per tenant/branch/date, `cloud_promise_orders`), strict validation, materialization (expense delete removes the row; reconciliation/promise upsert).
- [x] Cloud store: lifecycle follow-ups (expense delete, promise/reconciliation updates) upsert instead of conflicting, like master updates; other financials stay immutable.

## Stage 2 — live apply

- [x] Expense insert/delete by original id (no day-open recheck on pull).
- [x] Cash reconciliation upsert by `(branch_id, ledger_date)` keeping the first row id.
- [x] Promise order upsert by id; medicine/customer/substitute links kept only when the master exists locally, snapshot names always land.

## Tests & gates

- [x] Storage emit test (expense create+delete, reconciliation create+update sharing the row id, promise create+fulfil with no event for a no-op cancel).
- [x] Storage apply test (expense resurrect-proof delete, reconciliation cross-terminal upsert keeping first id, promise snapshot with unknown medicine then fulfil).
- [x] Cloud materialization + rejection test (bad category, negative opening, quantity 0, bad status).
- [x] Full workspace + desktop gates, clippy core, fmt, docs (`remote-sync.md` Phase C2), `graphify update`.
