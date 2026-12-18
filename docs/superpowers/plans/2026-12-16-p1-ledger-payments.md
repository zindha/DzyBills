# P1-11 Phase C Ledger Payments Replication Implementation Plan

**Spec:** Continuation of P1-8 (masters) / P1-9 (stock-in + financials). Design approved by user 2026-12-16 ("Approved" on the Phase C proposal). Goal: customer payments, opening balances, supplier payments and doctor payouts replicate and apply live, so ledger balances converge across terminals. Out of scope: daybook expenses, stock transfers, promise orders, purchase-order replication proper.

## Stage 1 — emit + cloud

- [x] `record_customer_payment` captures the ledger UUID and enqueues `customer_payment/create` in-transaction (payload: customer_id, amount_paise, note, created_at).
- [x] `record_customer_opening_balance` enqueues `customer_opening_balance/create` the same way.
- [x] `record_supplier_payment` enqueues `supplier_payment/create` (supplier, optional purchase_order_id + po_number, amount, mode, reference, paid_on, notes).
- [x] `record_doctor_payout` refactored to one transaction (payout + audit via generalized `audit_doctor` executor + event).
- [x] Cloud migration 0008 (`cloud_customer_payments` with kind, `cloud_supplier_payments`, `cloud_doctor_payouts`), strict validation (positive amount, cash/bank/upi mode, valid paid_on, envelope created_at), materialization + event_id receipts.

## Stage 2 — live apply

- [x] `apply_customer_payment_live`: prerequisite customer guard, opening first-wins, INSERT OR IGNORE ledger entry by original id, created_by NULL.
- [x] `apply_supplier_payment_live`: supplier guard, mode/date validation, purchase_order_id kept only when the PO exists locally.
- [x] `apply_doctor_payout_live`: doctor guard, INSERT OR IGNORE payout row.
- [x] Dispatch arms in `apply_remote_event`; re-apply reports `AlreadyApplied` via the event ledger.

## Tests & gates

- [x] Storage: `ledger_payment_writers_enqueue_sync_events`, `remote_ledger_payments_apply_live` (convergence, idempotency, opening first-wins, ghost-customer skip).
- [x] Cloud: `ledger_payments_materialize_and_bad_values_are_rejected`.
- [x] Full workspace + desktop gates, clippy core, fmt, docs (`remote-sync.md` Phase C), `graphify update`.
