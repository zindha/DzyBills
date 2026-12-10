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

`POST /v1/sync/push` accepts the existing serialized `SyncEvent` envelope as one object, an array, or `{ "events": [ … ] }`. A batch has 1–100 events. Push requires exact tenant/branch/terminal scope, including a non-null terminal. Supported finalized events are `invoice/create`, `customer_return/create`, `supplier_return/update`, and `stock_audit/create`. Payload timestamps must match their envelopes. Invoice and customer-return GST values and rounding are checked against domain arithmetic; stock-audit variances are checked against counted/system units. Unsupported or invalid business data returns HTTP 422.

Events and their materialized business rows commit in one SQLite transaction. A retry of an accepted event returns `already_applied`; transport status, attempts, and send/apply timestamps do not affect business equality. JSON object ordering/whitespace do not create conflicts. Another event ID for an identical entity adds an accepted event to the stream without duplicate business rows. Reusing an event ID or finalized entity with divergent business data returns HTTP 409. Once the envelope is syntactically valid and authorized, this conflict check precedes revalidation of its financial totals. The whole submitted batch rolls back and the conflicting envelopes are retained in `cloud_conflicts`. Repeat attempts of the same conflicting event do not create duplicate conflict rows. There is no automatic financial overwrite or cloud conflict-resolution endpoint yet.

`GET /v1/sync/pull?after=0&limit=100` returns `{ "events": [{ "cursor": 1, "event": { … } }], "next_cursor": 1 }`. Defaults are `after=0`, `limit=100`; valid limits are 1–1000. Accepted events from all branches/terminals of the token's tenant are included, ordered by a monotonically increasing server cursor. Cursors may have gaps for other tenants. Empty pages preserve the requested cursor. Unknown/duplicate query fields and negative cursors are rejected.

The server uses `Connection: close`, JSON responses, `Content-Length`, and `Cache-Control: no-store`. It bounds headers to 16 KiB, request bodies to 1 MiB, active connections to 64, and header/body reads to 10 seconds. It rejects duplicate headers, chunked transfer, `Expect`, missing/truncated bodies, and malformed HTTP/JSON with HTTP 400. Invalid/missing auth returns 401, scope mismatches 403, unknown routes 404, conflicts 409, and invalid contracts 422. Database/internal errors return a generic 500 without secrets or SQL details. The desktop uses connection/request deadlines and caps response bodies at 16 MiB.

## Materialized data and local progress

The cloud stores invoice headers in `cloud_invoices`, batch lines in `cloud_invoice_items`, and the envelope's payment mode/total in `cloud_payments`. Payment rows are a projection of the current single-mode bill payload, including credit mode; there is no independent settlement/payment replication yet. Customer returns, supplier returns, stock audits, and counted variances are projected into their corresponding cloud tables. These are immutable event projections, not a reconstructed inventory master or a cloud stock balance. The original accepted envelope remains available for replay/inspection. Returns do not require their invoice/master data to have arrived first. Existing invoice envelopes omit customer/prescription details, so this slice cannot reconstruct those absent fields.

New supplier returns get a unique entity ID per finalized return. Their payload continues to carry the batch ID. Legacy unsent events that used a batch ID remain readable; divergent older returns sharing that ID require explicit operational review.

Local migration `0011_remote_sync.sql` adds per-tenant/branch/terminal settings. **The reference desktop stores device secrets in plaintext in its SQLite file.** The UI masks input and never reloads the secret into a text field. File/account access therefore controls secret-at-rest security; an OS credential vault is required before production. The cloud database stores only secret/token hashes. Do not copy local settings databases into logs or support bundles.

Endpoint/device changes reset the endpoint-specific cursor; changing only the secret preserves it. Worker results are rejected if credentials/settings changed while work ran. Push marks only acknowledged events sent and retains failed attempts/errors for retry. Pull validates tenant and cursor order, writes to the existing idempotent local applied-event/conflict ledger, then advances the cursor. Unknown local branches or terminals stop pull without skipping the failing event. Already durable earlier events retain their progress.

Incoming events are **not materialized into live business tables**. A bounded,
read-only bootstrap mirror now stores accepted `invoice/create` events in
`bootstrap_invoices` / `bootstrap_invoice_lines`, keyed by cloud `event_id`;
re-pulling the same event does not duplicate rows. This mirror never writes
invoices, stock, batches, customers or ledgers, so it cannot corrupt the live
branch. Master-data replication, complete entity coverage (returns, purchases,
stock audits), local financial reconstruction and merge policies remain
roadmap work.

## SQLite and PostgreSQL verification boundary

`crates/cloud/migrations/0001_cloud.sql` is the exercised SQLite schema. `crates/cloud/migrations_postgres/0001_cloud.sql` is a PostgreSQL DDL mirror using `BIGINT`, identity cursors, `BYTEA`, and `JSONB`. **PostgreSQL runtime and this DDL have not been tested against a PostgreSQL server here.** No PostgreSQL backend is implemented by the reference runtime. PostgreSQL deployment needs backend queries/transactions, migrations, isolation/concurrency tests, and an actual server validation pass.

Offline tests run real listeners on `127.0.0.1:0`, isolated SQLite stores, deterministic expiry boundaries, and two authenticated clients. They cover auth/scope/expiry/revocation, HTTP framing/statuses, idempotency, transactional rollback, exact materialized amounts, tenant-isolated cursors, conflicts, settings permissions/persistence, worker failures, and desktop push/pull with token refresh.
