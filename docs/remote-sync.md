# Authenticated reference cloud sync

`dzybills-cloud` is a testable SQLite reference service. It runs a minimal HTTP/1.1 server directly on Tokio TCP, without a hyper server dependency. The desktop uses reqwest's blocking client on a dedicated thread. The existing `SyncTransport` seam and loopback transport remain available.

## Running locally

Open the desktop Sync screen as an Owner or Manager and copy its tenant, branch, and terminal identities. Provision each device using those exact identities. Set these environment variables before running `cargo run -p dzybills-cloud --offline -- provision`:

- `DZY_CLOUD_DB`: SQLite database path (default `dzybills-cloud.sqlite`). Use the same path for provisioning and serving.
- `DZY_CLOUD_DEVICE_ID`: unique operator-selected device ID.
- `DZY_CLOUD_DEVICE_SECRET`: independently generated random secret, 32–256 bytes. Use at least 32 random bytes encoded as base64/hex, rather than a human password.
- `DZY_CLOUD_TENANT_ID`, `DZY_CLOUD_BRANCH_ID`, `DZY_CLOUD_TERMINAL_ID`: identities displayed by the desktop.

Provisioning is an in-process operator command; there is no unauthenticated registration endpoint. The command inserts a new device and does not silently replace an existing registration. The provisioning variables containing credentials can be removed from the shell environment after registration.

Run `cargo run -p dzybills-cloud --offline -- serve`. `DZY_CLOUD_BIND` defaults to `127.0.0.1:8787`; Ctrl+C stops the listener and joins connection tasks. In the desktop, save `http://127.0.0.1:8787`, device ID, and secret, then use **Test connection**, **Push pending**, and **Pull remote**. Each action handles at most 100 events; repeat while more pages/pending events remain. A blank secret on a subsequent save keeps the saved secret. The screen shows the active scope, cursor, pending count, and last remote error. Branch switching is blocked while a remote action runs.

The server speaks plain HTTP. Remote deployments require an HTTPS reverse proxy; the desktop permits plain HTTP only for loopback origins. It rejects origins with URL credentials, paths, queries, or fragments and refuses HTTP redirects. TLS termination, internet deployment, rate limiting, and production operations are outside this reference slice.

## Authentication and protocol

`POST /v1/auth/token` accepts `{ "device_id": "…", "secret": "…", "scope": { "tenant_id": "…", "branch_id": "…", "terminal_id": "…" } }`. All scope fields must match the active device registration. Success returns `{ "access_token": "…", "expires_in": 3600 }`.

Device secrets are stored as salted HMAC-SHA256 digests, with constant-time verification. This fast hash requires random high-entropy device secrets; it is not a password hashing scheme. Tokens contain 244 random bits and only their SHA-256 hashes are stored in `cloud_sessions`. Expired tokens and sessions belonging to inactive or re-scoped devices are rejected. The desktop keeps tokens only in memory and renews once on HTTP 401. Deactivating a `cloud_devices` row revokes its sessions immediately.

All routes except token issuance require `Authorization: Bearer <token>`, including `GET /health`. Health returns `{ "status": "ok", "scope": { … } }` after checking the database. The desktop checks that scope against its local configuration.

`POST /v1/sync/push` accepts the existing serialized `SyncEvent` envelope as one object, an array, or `{ "events": [ … ] }`. A batch has 1–100 events. Push requires exact tenant/branch/terminal scope, including a non-null terminal. Supported finalized events are `invoice/create`, `customer_return/create`, `supplier_return/update`, `stock_audit/create`, and `purchase_bill/create`. Payload timestamps must match their envelopes. Invoice and customer-return GST values and rounding are checked against domain arithmetic; stock-audit variances are checked against counted/system units. Unsupported or invalid business data returns HTTP 422.

Events and their materialized business rows commit in one SQLite transaction. A retry of an accepted event returns `already_applied`; transport status, attempts, and send/apply timestamps do not affect business equality. JSON object ordering/whitespace do not create conflicts. Another event ID for an identical entity adds an accepted event to the stream without duplicate business rows. Reusing an event ID or finalized entity with divergent business data returns HTTP 409. Once the envelope is syntactically valid and authorized, this conflict check precedes revalidation of its financial totals. The whole submitted batch rolls back and the conflicting envelopes are retained in `cloud_conflicts`. Repeat attempts of the same conflicting event do not create duplicate conflict rows. There is no automatic financial overwrite; conflicts are resolved by a person from the desktop Sync screen (keep local, accept remote, or record a merged payload), which persists the decision and applies the remote (or merged) event locally.

`GET /v1/sync/pull?after=0&limit=100` returns `{ "events": [{ "cursor": 1, "event": { … } }], "next_cursor": 1 }`. Defaults are `after=0`, `limit=100`; valid limits are 1–1000. Accepted events from all branches/terminals of the token's tenant are included, ordered by a monotonically increasing server cursor. Cursors may have gaps for other tenants. Empty pages preserve the requested cursor. Unknown/duplicate query fields and negative cursors are rejected.

The server uses `Connection: close`, JSON responses, `Content-Length`, and `Cache-Control: no-store`. It bounds headers to 16 KiB, request bodies to 1 MiB, active connections to 64, and header/body reads to 10 seconds. It rejects duplicate headers, chunked transfer, `Expect`, missing/truncated bodies, and malformed HTTP/JSON with HTTP 400. Invalid/missing auth returns 401, scope mismatches 403, unknown routes 404, conflicts 409, and invalid contracts 422. Database/internal errors return a generic 500 without secrets or SQL details. The desktop uses connection/request deadlines and caps response bodies at 16 MiB.

## Materialized data and local progress

The cloud stores invoice headers in `cloud_invoices`, batch lines in `cloud_invoice_items`, and split tenders in `cloud_invoice_tenders` (legacy single-mode payloads without a `tenders` list still write the single `cloud_payments` row). Purchase bills are projected into `cloud_purchase_bills` / `cloud_purchase_bill_lines` with the same domain validation as push. Customer returns, supplier returns, stock audits, and counted variances are projected into their corresponding cloud tables. These are immutable event projections, not a reconstructed inventory master or a cloud stock balance. The original accepted envelope remains available for replay/inspection. Returns do not require their invoice/master data to have arrived first. Existing invoice envelopes omit customer/prescription details, so this slice cannot reconstruct those absent fields.

New supplier returns get a unique entity ID per finalized return. Their payload continues to carry the batch ID. Legacy unsent events that used a batch ID remain readable; divergent older returns sharing that ID require explicit operational review.

Local migration `0011_remote_sync.sql` adds per-tenant/branch/terminal settings. **Device secrets are protected at rest**: on Windows the stored value is DPAPI-protected (`dpapi:v1:…`, per-user) and the UI masks input and never reloads the secret into a text field. Values written by older builds (plaintext) still load and are re-protected on the next save; non-Windows builds keep a `plain:v1:` prefixed form (the desktop app targets Windows). The cloud database stores only secret/token hashes. Do not copy local settings databases into logs or support bundles.

Endpoint/device changes reset the endpoint-specific cursor; changing only the secret preserves it. Worker results are rejected if credentials/settings changed while work ran. Push marks only acknowledged events sent and retains failed attempts/errors for retry. Pull validates tenant and cursor order, writes to the existing idempotent local applied-event/conflict ledger, then advances the cursor. Unknown local branches or terminals stop pull without skipping the failing event. Already durable earlier events retain their progress. When a terminal is configured, the desktop also auto-syncs (push then pull) at sign-in and every 15 minutes while signed in; manual actions remain available and share the same busy guard.

Accepted events are **also** recorded in read-only bootstrap mirrors keyed
by cloud `event_id` (re-pulls
never duplicate rows): invoices in `bootstrap_invoices` /
`bootstrap_invoice_lines`, customer returns in `bootstrap_customer_returns`,
purchase bills in `bootstrap_purchase_bills` / `bootstrap_purchase_bill_lines`,
and stock audits in `bootstrap_stock_audits` / `bootstrap_stock_audit_lines`.
The mirrors never write live tables; they remain the fallback record for
event types (and prerequisite-missing cases) not yet applied live. Live
master, stock-in, billing and ledger-payment application is described
below; merge policies remain roadmap work.

## Master-data replication

Medicine, customer, supplier and doctor masters replicate with their
original IDs: creates (and customer/doctor updates, plus medicine
rack/bin/PTR changes) enqueue full-snapshot sync events in the same
transaction as the local write. The cloud validates snapshots with the
domain draft rules and stores them in `cloud_medicines` (with
`cloud_medicine_barcodes`), `cloud_customers`, `cloud_suppliers` and
`cloud_doctors`. On pull, masters are applied into the **live** tables by
original ID (descriptive fields only — never stock, batches or ledgers);
the existing pull gate already requires the origin branch to exist
locally. A customer whose phone, or a doctor whose registration number,
already belongs to a different local record is skipped rather than
overwriting the local master.

## Live stock-in replication (Phase B1)

Batches replicate as masters (`batch/create|update` emitted by every stock
receipt, including purchase-bill lines): the cloud stores `cloud_batches`
(migration 0007), and on pull the batch row is applied by original ID —
descriptive fields and the cumulative `units_received` (never regressing),
but **never `units_on_hand`**. Stock effects travel with the financial
events:

- **Purchase bills** apply live: the bill and its lines are inserted, each
  missing batch is created from line data, and on-hand increases with a
  purchase movement. Effects apply exactly once (guarded by inserting the
  bill row inside the applied-ledger transaction).
- **Standalone stock receipts** (`stock_receipt/create`, emitted by
  `receive_stock`) increment on-hand the same way.
- **Supplier returns** set the batch's absolute `units_on_hand` from the
  payload snapshot with a purchase-return movement.

If the supplier or a line medicine has not replicated locally yet, live
apply is skipped and the bootstrap mirror remains the record. Cross-terminal
stock is last-applier-wins in cloud cursor order.

## Live billing replication (Phase B2)

**Numbering.** When the branch has more than one terminal, or remote sync
is configured for this terminal, invoice numbers carry a terminal code:
`{prefix}-{CODE}/{FY}/{seq:04}` (for example `B1P1-POS-01/26-27/0007`).
Single-terminal offline installs keep the plain `{prefix}/{FY}/{seq:04}`
series, so existing licensing and print output are unchanged. The invoice
payload now carries `customer_id`, patient address, prescriber name and
registration, prescription number, fiscal year, invoice date, customer
GSTIN, place of supply, channel, trade discount, commission and loyalty
fields, plus a stable `id` and `schedule_code` on every line.

**Invoices apply live.** A pulled invoice inserts the invoice row, its
lines (by payload line id), its tender rows (or one synthesized tender for
legacy payloads), decrements batch on-hand with `sale` stock movements
(clamped at zero by the CHECK constraint), rebuilds the prescription,
and writes commission, loyalty and customer-credit entries when the
doctor and customer have replicated locally. Number collisions still
disambiguate by appending the origin terminal code. Re-apply is
idempotent: the invoice row is inserted inside the applied-ledger
transaction, so a second delivery reports `AlreadyApplied` and changes
nothing.

**Customer returns and stock audits apply live.** A pulled return
restocks the batch, writes the return and its lines, and recomputes the
customer ledger credit, loyalty reversal and doctor commission reversal
cumulatively from local state (so repeated partial returns stay exact). A
pulled stock audit sets the batch's absolute counted on-hand and writes
local variance movements.

**Fallbacks.** Payloads missing a prerequisite (unknown medicine, batch or
invoice, or structurally incomplete legacy payloads) keep the bootstrap
mirror and leave live tables untouched; pull never stalls on divergence.

## Live ledger payments (Phase C)

Customer payments, customer opening balances, supplier payments and
doctor payouts now emit events in the same transaction as the local write
(`customer_payment`, `customer_opening_balance`, `supplier_payment`,
`doctor_payout`, all `create` with the original row id as `entity_id`).
The cloud validates them (positive amount; cash/bank/upi mode for
supplier/doctor payouts; valid `paid_on`) and materializes
`cloud_customer_payments` (with a `kind` of `payment` or `opening`),
`cloud_supplier_payments` and `cloud_doctor_payouts` (migration 0008; the
PostgreSQL DDL mirror still lags behind, as it does for batches).

On pull they apply live as id-guarded inserts by original ID with
`created_by_user_id` null (the origin user may not exist locally):
a ledger entry for customer payments/openings, a payment row for
suppliers, a payout row for doctors. No balance is recomputed — customer
outstanding/ageing and doctor payout totals are derived from those rows
at read time, so the insert is the whole effect and balances converge
across terminals. If the customer/supplier/doctor master has not
replicated locally yet, the event is recorded without a live row (the
same tolerance as Phase B2). Opening balances are once per customer:
the first to land wins and later ones insert nothing. Supplier payments
keep their `purchase_order_id` only when that order exists locally
(orders do not replicate yet); the payload also carries `po_number` for
reference. Daybook expenses and promise orders follow in Phase C2 below;
stock transfers do not emit events yet.

Version skew: deploy cloud migration 0008 before terminals that emit
these types, and an older terminal receiving a payment event records it
without applying it (the same record-and-skip behaviour as earlier
phases).

## Daybook and promise orders (Phase C2)

Expenses, daily cash reconciliations and promise orders also emit events
now. Expenses enqueue `expense/create` and `expense/delete` with the
write; cloud migration 0009 materializes `cloud_expenses` and a delete
removes the row. Cash reconciliations enqueue
`cash_reconciliation/create` on the first save of a day and
`cash_reconciliation/update` on re-saves, with the full component
snapshot; both cloud (`cloud_cash_reconciliations`, unique per
tenant/branch/date) and local apply upsert by `(branch_id, ledger_date)`
keeping the first row id, so two counters counting the same drawer
converge on the later snapshot rather than duplicating. Promise orders
enqueue `promise_order/create` and, when a fulfil/cancel actually
changes a row, `promise_order/update` with the full snapshot
(`cloud_promise_orders` upserts by id).

On pull, expenses insert/delete by original id; reconciliations upsert
by (branch, date); promise orders upsert by id keeping
medicine/customer links only when those masters exist locally (the
snapshot names and phone still land). Day-open/sign-off is not
rechecked on apply — the origin already enforced it, and pull must not
fail on timing skew. In the cloud store these lifecycle follow-ups
(pairing a delete with its create, promise transitions, reconciliation
re-saves) upsert instead of conflicting, like master updates; other
financial entities remain finalized-immutable.

## Stock transfers (Phase C3)

Transfers are the first cross-branch entity. Sends enqueue
`stock_transfer/create` with full line snapshots; each receive call
enqueues `stock_transfer/update` carrying the receiver-chosen
destination medicine/batch ids (so other destination terminals replay
the stock-in deterministically) and cumulative-safe deltas; cancels
enqueue an update with per-line restore units. Cloud migration 0010
materializes `cloud_stock_transfers` and `cloud_stock_transfer_lines`.

Apply is role-based on the payload's from/to branches versus the
terminal's active branch: origin terminals replay the FEFO stock-out
(clamped, `transfer_out`) and cancel restores (`transfer_cancel`);
destination terminals create/ensure the destination medicine and lot
and replay the stock-in (`transfer_in`, including barcode copying from
the source row); both sides converge header status and received units;
third branches skip. Missing source lots at the destination leave the
event recorded-only. Transfer numbers still come from per-terminal
counters, so two terminals in one branch can mint the same number for
different transfers — apply then keeps the first header and records
the second without stock effects (numbering itself is unchanged).

One repair landed with this phase: the pull conflict gate compared
incoming payloads with the terminal's own still-unapplied create event,
so legitimate lifecycle follow-ups (transfer receive/cancel, and
previously promise updates and expense deletes) false-conflicted at
the origin terminal. Update/delete follow-ups for evolving entity
types now apply in cursor order instead; create-versus-create
conflicts are unchanged.




## SQLite and PostgreSQL verification boundary

`crates/cloud/migrations/0001_cloud.sql` is the exercised SQLite schema. `crates/cloud/migrations_postgres/0001_cloud.sql` is a PostgreSQL DDL mirror using `BIGINT`, identity cursors, `BYTEA`, and `JSONB`. **PostgreSQL runtime and this DDL have not been tested against a PostgreSQL server here.** No PostgreSQL backend is implemented by the reference runtime. PostgreSQL deployment needs backend queries/transactions, migrations, isolation/concurrency tests, and an actual server validation pass.

Offline tests run real listeners on `127.0.0.1:0`, isolated SQLite stores, deterministic expiry boundaries, and two authenticated clients. They cover auth/scope/expiry/revocation, HTTP framing/statuses, idempotency, transactional rollback, exact materialized amounts, tenant-isolated cursors, conflicts, settings permissions/persistence, worker failures, and desktop push/pull with token refresh.
