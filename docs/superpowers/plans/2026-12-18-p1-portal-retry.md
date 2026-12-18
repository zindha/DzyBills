# P1-16 Portal Submission Retry Queue Implementation Plan

**Spec:** `docs/gst-returns.md` § E-way/IRP boundaries. Design approved by user 2026-12-18. Goal: durable retry queue with backoff for failed e-way/IRP portal operations, manual retry area, background timer, and shared transport refactor. Out of scope: direct NIC encryption/certification, PostgreSQL backend.

## Stage 1 — queue storage

- [x] Migration 0049 `portal_retry_queue` (kind enum, exact `request_json`, attempts, next_attempt_at, status pending/submitted/abandoned, last_error, unique per branch+invoice+kind).
- [x] `portal_retry.rs`: `PortalRetryKind`/`PortalRetryRecord`/`PortalRetryReport`; enqueue on failure with backoff 1m/5m/15m/1h/6h and abandon at 8 attempts; mark submitted on success; `portal_retry_queue`, `retry_due_portal_operations`, `retry_portal_operations_now` (resets pending + abandoned to due now).

## Stage 2 — adapters share transport and record outcomes

- [x] e-way adapter: shared `post_eway_request` helper used by submit and actions; immediate failures enqueue, successes clear; `retry_eway_queued` replays stored payloads, upserts `eway_submissions` or inserts `eway_actions`.
- [x] IRP adapter: shared `post_irp_request` helper; failures enqueue, successes clear; `retry_irp_queued` replays payloads, upserts `irp_submissions` or inserts `irp_actions`.

## Stage 3 — desktop UI and timer

- [x] Slint `PortalRetryPanel` on the e-way screen (operation, invoice, attempts, next attempt, status, last error) with Refresh queue / Retry all now and callback wiring.
- [x] Rust handlers `on_load_portal_retries`, `on_retry_portal_now`, row/time formatting; 5-minute `slint::Timer` (only while signed in) calls the due-retry pass.

## Tests & gates

- [x] Storage: failed e-way submit queues + skips not-yet-due + failing manual retry + success retry clears queue and updates `eway_submissions`; IRP cancel failure queues + retry inserts submitted `irp_actions`; eight failures abandon then manual retry recovers.
- [x] Core/desktop test suites, clippy core, fmt, docs, `progress.md`, `graphify update`.
