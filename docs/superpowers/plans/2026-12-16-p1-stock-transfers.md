# P1-13 Phase C3 Stock-Transfer Replication Implementation Plan

**Spec:** Continuation of P1-12 (daybook & promises). Design approved by user 2026-12-16 ("Approved" on the cross-branch transfer proposal). Goal: inter-branch stock transfers replicate with correct stock effects at origin and destination terminals.

## Stage 1 — emit + cloud

- [x] `send_stock_transfer` enqueues `stock_transfer/create` with full line snapshots in-transaction.
- [x] `receive_stock_transfer_quantities` enqueues `stock_transfer/update` per call (including partials) carrying receiver-chosen destination medicine/batch ids, descriptive snapshots and `received_on`.
- [x] `cancel_stock_transfer` enqueues `stock_transfer/update` with status `cancelled` and per-line restore units.
- [x] Cloud migration 0010 (`cloud_stock_transfers`, `cloud_stock_transfer_lines`), strict create/update validation, header upsert + per-line cloud side effects (create inserts lines, receive increments `received_units`, status follows payload). Store lifecycle exemption extended to `stock_transfer` updates.

## Stage 2 — live apply

- [x] Role-based apply by payload from/to vs active branch: origin replays clamped stock-out (`transfer_out`); destination ensures medicine/batch and replays stock-in (`transfer_in`) with barcode copying; cancel restores at origin (`transfer_cancel`); both sides converge status/received units; third branches skip.
- [x] Prerequisite guards: missing source medicine/batch skips the create/record-only; missing header skips updates.
- [x] Conflict-gate repair: lifecycle follow-ups (update/delete on evolving types) no longer false-conflict against the terminal's own `sent` create event.

## Tests & gates

- [x] Emit test on the two-branch fixture (send → partial receive → full receive; send → cancel; quantities converge 10 − 4 − 3 + 3 = 6 at origin, 4 at destination).
- [x] Apply tests: origin create+cancel replay with movements and re-apply no-op; destination descriptive create + stock-in replay; origin descriptive receive with a pending local create (no conflict, no stock-in).
- [x] Cloud materialization + rejection test (bad gst_rate, bad status, zero received_units).
- [x] Full workspace + desktop gates, clippy core, fmt, docs (`remote-sync.md` Phase C3), `graphify update`.
