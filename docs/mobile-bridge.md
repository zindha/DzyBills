# Desktop LAN mobile bridge

`dzybills-bridge` implements the [Android v1 contract](mobile-companion.md).
It opens a pool to the **existing desktop SQLite path**, applies storage migration
`0014_mobile_bridge.sql`, and refuses a missing database file. There is no second
business database, cloud upload, automatic catalogue seed, or phone purchase post.

## Embedding and lifecycle

Use the desktop's Tokio runtime on a worker, never block the Slint UI thread:

```rust,ignore
use dzybills_bridge::{BridgeConfig, start_bridge};

let mut config = BridgeConfig::new(existing_desktop_db_path, signed_in_user_id);
config.port = 7345; // 0 selects an ephemeral port for loopback tests
config.advertised_ip = "192.168.1.5".parse()?; // defaults to loopback
// Optional override of %LOCALAPPDATA%\DzyBills\mobile:
// config.data_root = Some(custom_mobile_data_root);
let bridge = start_bridge(config).await?;
let pairing = bridge.create_pairing_token().await?;
let payload = pairing.qr_payload("https://192.168.1.5:7345")?;
// Render payload as a QR; show the URL, pairing.pairing_code() and expiry locally.
let devices = bridge.devices().await?;
// bridge.revoke_device(&devices[0].id).await?;
bridge.shutdown().await?;
```

`BridgeConfig::new(path, actor_user_id)` returns a configuration with public
`database_path: PathBuf`, `actor_user_id: String`, `port: u16` and
`data_root: Option<PathBuf>`. Default port is `DEFAULT_PORT` (7345).
`start_bridge(config).await` returns `Result<BridgeHandle, BridgeError>`.

`BridgeHandle` provides:

- `local_addr() -> SocketAddr`: actual port; its IP is `0.0.0.0`, which must be
  replaced by the verified desktop LAN address when advertising to a phone.
- `scope() -> &BridgeScope`: `tenant_id`, `branch_id`, `terminal_id`.
- `create_pairing_token().await -> Result<PairingToken, BridgeError>`:
  `token: String`, `expires_at: i64` (Unix seconds); `qr_payload(base_url)` returns
  the exact lower-case `dzybills://pair?v=2&url=...&token=...` payload, including
  URL encoding. The Android contract uses this scheme spelling. Debug formatting
  redacts the secret. Use the HTTPS base URL matching `advertised_ip` and the
  listener port, without path, query, fragment, or credentials.
- `devices().await -> Result<Vec<MobileDevice>, BridgeError>`: at most 1000
  scoped device rows, with `id`, `name`, `tenant_id`, `branch_id`, `terminal_id`,
  `created_at`, nullable `last_seen_at`, nullable `revoked_at`, and `expires_at`.
  No bearer token/hash is returned.
- `revoke_device(id).await -> Result<bool, BridgeError>`: immediate revocation;
  false means no matching unrevoked scoped device.
- `shutdown(self).await -> Result<(), BridgeError>`: stop accepting, drain
  accepted requests, and join owned connection tasks. Dropping the handle signals
  shutdown, but explicit awaiting is necessary to observe completion/errors.

The scope is captured from the active branch and its first registered terminal.
Storage operations use a pinned context on the same pool, so a concurrent desktop
branch switch cannot redirect a stock receipt. Subsequent requests also reject a
changed active branch. **Stop and restart the bridge after changing the desktop
branch or actor.** A device token is valid only for its original tenant, branch and
terminal. A phone must pair again in a new scope; an existing device ID cannot be
moved to another scope by pairing. Use a new phone installation identity or an
explicit future local administration migration rather than transferring data.

The configured desktop actor must be active in that tenant and branch and have
Bill, Purchase or ManageInventory. Every operational request rechecks those
conditions. Stock intake also requires ManageInventory, sale quote/create and
sale enqueue require Bill, and bill upload/status requires Purchase. Local pairing
creation, device listing and revocation require Bill, so a cashier can pair and
manage the phone that bills for the counter. There is no anonymous/system actor
fallback. Actor/device scope or permission failures return 401.

## LAN and firewall

The listener binds `0.0.0.0:<port>` and rejects public peer addresses; loopback,
RFC1918 private and link-local IPv4 peers are accepted. Only trusted LAN clients
should be allowed through the host firewall. Choose a
port unused by another service, confirm the desktop IPv4 address, and allow that
port for the desktop executable on the **Private** firewall profile with remote
addresses restricted to **LocalSubnet**. Do not allow Public networks, port
forwarding, UPnP exposure, or a public reverse proxy. Revoke unknown phones and stop
the bridge when not needed. A normal Windows firewall allow rule is an operator
setup action; the crate never changes firewall configuration itself.

The bridge accepts HTTPS only. TLS handshakes share the eight connection slots
and have a five-second timeout. Update both apps and scan a fresh QR directly
from the trusted desktop. The v2 code combines the one-time token, a dot and the
unpadded base64url SHA-256 digest of the desktop public key (DER SPKI). Android
checks the key, certificate dates and advertised IP before sending the token.
API routes remain `/v1`. There is no plaintext fallback.

The desktop generates a self-signed certificate for the selected address on
startup. Its private key lives in `bridge-key.pk8` under the mobile data root,
outside the bills directory. The key relies on the Windows user profile's file
permissions; protect it from other users and never share it with a phone. A
damaged key stops startup. Restore it from a protected copy, or deliberately
replace the identity with the bridge stopped and re-pair every phone. If the
address changes, sync pending work first and re-pair at the new address.

## Pairing and credentials

The local pairing screen creates a cryptographically random 256-bit one-time
token, valid for five minutes. Only its SHA-256 hash is saved. Successful pairing
atomically consumes it and issues a separate random 256-bit device bearer token,
stored only as a hash, expiring after 30 days. The pairing response's `expires_at`
is decimal Unix seconds encoded as a string, compatible with Android's optional
opaque expiry label. Pairing never returns the one-time token itself.

Pairing again with the same device ID in the same scope rotates its credential and
clears revocation; the prior bearer immediately stops working. A conflicting scope
returns 409 and leaves the one-time token unused. Device revocation is desktop-only.
Phone unpairing deletes its local credential; it does not revoke the desktop row.

Pair attempts are limited to 10 per source IP and 60 globally per minute, including
successful attempts and malformed pair JSON. The in-memory window resets on service
restart. Throttled pairing returns 401 with `error: "pairing_rate_limited"` and a
one-minute wait message, preserving the v1 error status vocabulary. Peer IP comes
from the TCP connection, never a forwarded header. At most 1024 source-IP windows
are retained. Tokens and OCR contents are never logged; generic connection failure
messages contain no request/response payloads.

## Endpoints

All routes return JSON with `Cache-Control: no-store`. Except health and pairing,
send `Authorization: Bearer <device_token>`. No administrative endpoints exist on
the LAN API. Methods, paths and JSON fields follow the Android v1 contract exactly.
Errors always have two string fields: `{ "error": "code", "message": "explanation" }`.
Codes map to 400 (`bad_request`), 401 (`unauthorized` or `pairing_rate_limited`),
409 (`conflict`), 413 (`payload_too_large`), 422 (`validation_error`), or 500
(`internal_error`, with internal database/file details redacted).

- `GET /v1/health`: unauthenticated; `{status:"ok", version:"1"}` after a local DB
  health query.
- `POST /v1/pair`: `{token,device_id,device_name}` returns
  `{device_token,tenant_name,branch_name,expires_at}`. Device IDs are 1–120 ASCII
  letters/digits/dots/hyphens/underscores; names are 1–120 characters without
  controls. IDs never become filesystem paths.
- `GET /v1/medicines/search?q=...`: delegates to the existing permission-gated
  reference catalogue search, capped at 25. Returns
  `[{id,name,pack,mrp_paise,composition,manufacturer}]`. IDs here are **global
  catalogue IDs as strings**, not branch medicine IDs; selection creates nothing.
  The catalogue must have been explicitly loaded on the desktop. An empty or
  unseeded catalogue truthfully returns an empty array.
- `POST /v1/scan`: `{barcode,mode:"sale"|"stock"}` returns
  `{found,medicine?,needs_batch}`. Known barcodes resolve only active branch
  medicines; returned `medicine.id` is a **branch master ID**. Pack describes
  verified branch conversion; MRP is the current earliest unexpired available lot's
  per-unit MRP or zero when no such lot exists. Sale needs a batch when no
  unexpired stock is available; stock mode always needs batch input. Unknown
  barcode returns `{found:false,needs_batch:false}`.
- `GET /v1/medicines/branch-search?q=...`: branch medicine masters via the
  permission-gated `search_medicines` (Bill or ManageInventory), capped at 8.
  Returned IDs are branch master IDs, suitable for barcode registration.
- `POST /v1/barcodes/register`: `{barcode,medicine_id}` assigns a scanned
  barcode to an existing active branch medicine. Requires ManageInventory
  (bridge and storage both check). Barcode rules match medicine creation
  (trimmed, 6–20 ASCII letters/digits, leading zeros kept). Re-registering
  the same pair returns `already_registered:true`; a barcode owned by
  another medicine is 409 `conflict`; malformed barcodes and unknown
  medicines are 422. An audit entry records the assignment. Creating a new
  medicine remains a desktop-only, explicitly confirmed operation.
- `POST /v1/scan/batch`: `{batch_number}` (trimmed, 1–40 characters) returns
  every unexpired, on-hand branch batch with that exact printed batch
  number, ordered by expiry, as `{found, candidates:[{medicine,
  batch_number, expiry, units_on_hand, mrp_paise, barcodes}]}`. Batch
  numbers are manufacturer-scoped and can repeat across medicines, so the
  phone presents candidates for the operator to choose; nothing is
  dispensed or received by this lookup alone.
- `POST /v1/sales/scan`: `{barcode,qty}` validates active medicine, positive whole
  quantity 1–9999, and currently available unexpired stock; inserts a pending
  `mobile_cart_additions` row. Returns `{ok,line_name,qty,message}`. Insufficient
  current stock is 409. **No sale, stock reservation, dispensing, or invoice is
  posted.** The desktop revalidates availability and prescription/schedule rules
  when consuming/posting its cart. Pending rows do not reserve stock.
- `POST /v1/sales/quote`: same cart fields as create without
  `client_sale_id`. Runs the existing quote transaction, so offers, free units,
  loyalty redemption, GST and rounding match checkout. Returns line benefits,
  subtotal, loyalty deduction and payable.
- `POST /v1/sales`: creates a real invoice through
  `create_invoice_with_loyalty`, or `create_invoice_with_doctor` when the
  optional `doctor_id` is supplied. A selected doctor must be active in the
  branch; the master name/registration replace the request's free-text values
  and referral commission is posted inside the invoice transaction. Required
  `client_sale_id` is 8–128 ASCII
  letters/digits/hyphens/underscores; it is reserved in `mobile_sales` before the
  invoice and marked posted afterward. Replaying an identical request returns the
  stored response. Reusing the id with a different payload, or retrying while a
  reservation is still pending, is 409. Returns the invoice identity, amounts,
  loyalty result, line summary and rendered receipt text. A credit sale requires
  `customer_id`; a phone bill is subject to the same stock, prescription, offer
  and loyalty rules as the desktop.
- `GET /v1/held-bills`, `POST /v1/held-bills`, `DELETE /v1/held-bills/{id}`:
  counter bills parked from the phone or the desktop, under the same
  `held_bills` rows and **Bill** permission as the desktop counter. `POST`
  takes `{label, draft}` with the domain `HeldBillDraft` (customer/doctor
  snapshot, `payment_mode_code`, `loyalty_points`, optional
  `tenders:[{mode_code,amount_paise}]`, and `lines:[{medicine_id,units,
  discount_bp}]`). Only medicine ids and units are stored; prices and
  availability are re-quoted from the desktop when the bill resumes. `GET`
  returns `{id,label,created_at,draft}` newest first; `DELETE` returns
  `{ok,deleted}` and is idempotent. Payload size and line counts reuse the
  storage-held-bill caps; an empty line list or an invalid draft is 422.
- `GET /v1/customers/search?q=...`: name/mobile prefix search capped at 8, with
  derived outstanding paise and loyalty points. Only active branch customers.
- `GET /v1/doctors/search?q=...`: active-doctor search by name, registration or
  specialty, capped at 8. Returns `{id,name,registration,specialty}`; requires
  Bill permission like the sale endpoints.
- `GET /v1/medicines/{id}/batches`: the medicine's recorded batches in the
  active branch (`[{batch_id, batch_number, expiry, units_on_hand,
  mrp_paise}]`, earliest expiry first). Requires ManageInventory; an
  unknown or inactive medicine is 422.
- `POST /v1/stock/audit`: `{lines:[{medicine_id, batch_number,
  counted_units}]}` (1–500 lines) records a physical count dated today
  through the same `create_stock_audit` transaction as the desktop,
  returning `{audit_id, audit_date, line_count, total_variance}`. Requires
  ManageInventory; an unknown batch is 422.
- `POST /v1/stock/scan`: `{barcode,qty,batch_no,expiry,mrp_paise,cost_paise}` calls
  existing `Database::receive_stock` with a `StockReceipt` and the desktop actor.
  Expiry must be exactly `YYYY-MM-DD`; existing rules reject expired lots and
  invalid batch numbers/prices. Amounts are integer paise; cost zero is allowed.
  Returns `{ok,medicine_name,message}` plus actual `batch_id`, `batch_number`,
  `units_received`, `units_on_hand`. A top-up uses the actual existing batch and
  writes the existing purchase movement and stock audit entry. Quantity overflow
  is 409, validation errors 422. No purchase invoice is silently fabricated.
- `POST /v1/bills`: optional `supplier_hint`, `invoice_no_hint`,
  `client_upload_id`, and required
  `pages:[{image_b64,mime,ocr_text,blocks:[{text,x,y,w,h}]}]`. Returns durable
  `{upload_id,status:"needs_review"}` only after files and all DB rows are saved.
  `client_upload_id` (1–128 ASCII letters/digits/hyphens/underscores) is scoped to
  the device and terminal; a repeated request returns the original upload and
  status instead of writing duplicate evidence.
  Images go to `<data_root>\bills\<generated UUID>\page-1.jpg`, etc. Every page
  retains its exact OCR text and block JSON; block coordinates refer to that JPEG.
- `GET /v1/bills/{upload_id}`: returns `{upload_id,status,message,draft_lines}`
  only to the original device in the same scope. Other/missing IDs return 422;
  invalid credential/scope returns 401. It never accepts filesystem paths or serves
  arbitrary files. Status is `needs_review`, `posted`, or `failed`; local desktop
  review may update it. There is no asynchronous hidden OCR/cloud job.

Barcode strings preserve leading zeros and follow existing retail master rules:
6–20 ASCII letters/digits. Phone JSON may not supply unknown fields. Wrong JSON
types/syntax return 400; correctly typed but invalid business values return 422.

## Concrete draft_lines schema

Each array element contains these exact fields. Null means unknown; it is never
replaced with an invented quantity, price, medicine, batch, or date.

| Field | JSON type | Meaning |
| --- | --- | --- |
| `id` | string | Stable UUID for this local draft line |
| `line_no` | integer | One-based order across uploaded pages |
| `raw_text` | string | Original trimmed OCR line |
| `medicine_id` | string or null | Unique active branch master match, never a catalogue ID |
| `name` | string | Matched catalogue/master label or original OCR label |
| `qty` | integer or null | Explicitly labelled quantity, 1–9999; dispensing-unit conversion still needs review |
| `unit_cost_paise` | integer or null | Explicitly labelled cost/rate parsed from rupees without floats |
| `mrp_paise` | integer or null | Explicitly labelled positive MRP parsed from rupees |
| `batch_number` | string or null | Valid explicitly labelled manufacturer batch |
| `expiry_date` | string or null | Valid explicitly labelled exact ISO date |
| `free_units` | integer or null | Printed scheme/bonus units, never payable |
| `discount_bp` | integer or null | Printed supplier discount in basis points |
| `pack_units` | integer or null | Printed units per strip/box |
| `qty_basis` | string or null | `unit`, `strip` or `box` |
| `gst_rate_percent` | integer or null | Printed 0/5/12/18 slab |
| `tax_basis` | string or null | `intra` (CGST+SGST) or `inter` (IGST) |
| `confidence` | number | Completeness heuristic from 0–1, not a calibrated probability |
| `needs_review` | boolean | A missing/uncertain mapping or receipt field requires correction |

The parser has two conservative paths. A supplier table with a detectable column
header (`Qty`, `Free`, `Rate`, `Disc`, `GST`, `MRP`, `Batch`, `Expiry`, `Pack`) is
mapped right to left, or position by position when the token count matches the
header exactly. A shifted or merged OCR row is declined instead of guessed. Without
an active header, explicitly labelled fields (`Qty:10`, `Rate:100`) are used. Both
paths recognize `Qty`/`Quantity`, `Free`/`Bonus`, `Cost`/`Rate`/`PTR`,
`Disc`/`Discount`, `GST`/`Tax`, `Pack`, `MRP`, `Batch`/`Batch_no`/`Batchno`/`B.no`,
and `Exp`/`Expiry`, separated from values by spaces, `:` or `=`. A printed discount
reduces the printed taxable rate; a printed pack (`10x10`, `10's`) records the
quantity basis. Month-only expiry uses the last calendar day of that month.

It matches catalogue names and compositions, links only unique branch name and
manufacturer matches, and preserves unknown product lines. Composition-only
suggestions remain unmapped and uncertain. Common invoice/total/header lines are
skipped. Ambiguous unlabelled columns, Tamil handwriting and OCR mistakes still
need manual review. The parser does not infer a missing tax slab, convert a strip
or box quantity into dispensing units without a printed or master pack, or supply
cost from catalogue MRP. All lines, including complete suggestions
with `needs_review:false`, require explicit desktop approval. `needs_review:false`
means fields were found, not that a purchase is safe to post.

## Limits and durability

- Eight accepted connections at a time; one HTTP/1.1 request per connection.
- 16 KiB headers, 16 KiB bodies on ordinary endpoints, 6 MiB JSON on `/v1/bills`.
  Oversized declared length is rejected before reading/allocating that body.
- No chunked encoding, `Expect`, duplicate headers, keep-alive, pipelining,
  redirects, CORS or cookies. Content-Length and JSON Content-Type are required
  for POST. Header/body deadline 15 seconds; response write deadline 10 seconds.
- One to five pages, at most 750 KiB **decoded** each, standard canonical Base64
  without whitespace, `image/jpeg`, complete JPEG markers and real JPEG decoding.
  JPEG dimensions are at most 4096 × 4096 with a 32 MiB decode allocation limit.
  Android normally produces at most 1600-pixel pages. Decode runs on the blocking
  worker pool; it does not block the event loop.
- At most 64 KiB OCR text/page, 1000 blocks/page, 4096 bytes/block text; rectangles
  must have nonnegative dimensions/coordinates inside the decoded JPEG. OCR
  suggestions are limited to 500 non-header lines/upload. Hints are at most 200
  characters without controls.
- All upload paths use bridge-generated canonical UUIDs and fixed page names.
  Supplier hints, invoice text, device names and OCR never determine a path.
  Upload directories/files are created exclusively. The configured data root is
  trusted desktop configuration, canonicalized once at startup.
- JPEG files are written and flushed before one transaction inserts upload,
  pages and suggestions. A normal file/DB failure removes the new upload directory
  and rolls back rows. A crash or forced runtime cancellation between file flush
  and DB commit can leave an orphan image directory. There is no cross-resource
  atomic transaction or automatic orphan deletion; inspect/reconcile locally.
- There is no automatic retention/quota policy or retry in v1. Phone sales have a
  durable `client_sale_id` idempotency row; stock posts and purchase uploads do
  not. A lost stock/upload response may follow a successful mutation; check
  desktop state before retrying. The phone cannot find an upload when its initial
  returned ID was lost.

Migration tables include tenant/branch/terminal ownership, foreign keys, status and
numeric checks, credential uniqueness, scoped pending/device/upload indexes, and
the `mobile_sales` idempotency row.
Pair/device hashes and OCR are local records and are not enqueued to cloud sync.

## Desktop review and cart integration

Storage exports `Database::pool()` for trusted integration, `connect_existing(path)`
for opening the same existing business DB, and
`scoped_to_branch(branch_id, terminal_id)` to pin operations to a validated identity.
The last helper is **not** an authorization boundary; UI/bridge callers must check
their actor. The following UI queue helpers require an explicit active actor in
the same tenant/branch and scope results to that terminal:

```rust,ignore
database.pending_mobile_cart_additions(limit, actor_id).await?; // Bill; max 100
database.consume_mobile_cart_addition(id, actor_id).await?;    // Bill; bool
database.pending_mobile_bill_uploads(limit, actor_id).await?; // Purchase; max 100
database.mobile_bill_upload(id, actor_id).await?;             // Purchase; Option
database.set_mobile_bill_status(id, "failed", message, actor_id).await?; // bool
```

`MobileCartAddition` exposes queue ID, device ID, barcode, branch medicine ID,
medicine name, quantity, terminal ID and creation time. Add it through the active
desktop cart's normal validation path, then acknowledge its ID only on success.
Consumption is conditional on pending status and returns false on a duplicate,
foreign or absent acknowledgement. It does not atomically persist an in-memory
cart; retain processed queue IDs with cart state if crash-safe exactly-once cart
insertion is required. Never acknowledge before cart addition succeeds.

`MobileBillUpload` exposes ownership, hints, status/message/timestamps,
`draft_lines: Vec<MobileBillDraftLine>` and `pages: Vec<MobileBillPage>` (path, OCR,
block JSON, MIME and page order). The desktop must implement supplier matching,
invoice number/date and duplicate checks, product mapping/creation confirmation,
pack conversion, quantity/cost/MRP/batch/expiry/tax review, and explicit approval.
Call existing `post_purchase_bill` with a reviewed `PurchaseBillDraft` and actor.
Only after confirmed posting call `set_mobile_bill_status(id,"posted",message,actor)`.
Already posted uploads cannot be reopened by that helper. Posting and marking the
upload are separate operations; recover a lost acknowledgement by checking the
supplier/invoice uniqueness of the posted bill before posting again.

### Desktop Mobile screen

The desktop **Mobile** navigation entry is visible to actors with Administer, Bill
or Purchase. It uses the existing native Slint 1.9.2 controls, rows and palette.
The whole screen scrolls at the minimum 1180 × 820 window size.

- **Administer or Bill** exposes bridge start/stop, pairing and device
  administration. Startup accepts an actor with Bill, Purchase or
  ManageInventory; bill-only cashiers can pair a phone that posts sales, while
  stock and purchase endpoints still enforce their stronger permissions.
- The default port is **7345**. A dedicated desktop worker detects a private LAN
  IPv4 address using a UDP route lookup without sending a datagram. Verify or
  correct it before starting; either a private IPv4 address or an HTTPS base URL
  with the matching listener port is accepted. Public, loopback, link-local,
  credentialed, HTTP and path/query/fragment URLs are rejected. Stop the bridge
  to change its address/port. The screen displays the advertised HTTPS URL, actual
  port, pinned tenant/branch/terminal and starting/running/stopping/error state.
- Start, stop, pairing, revocation, device refresh and all mobile queue database
  work run on one dedicated worker using the application's Tokio runtime. The
  Slint timer only drains bounded worker results and updates the local countdown;
  it performs no mobile database or network calls. Controls disable during a
  transition. A running bridge is explicitly shut down and restarted after an
  actor or active-branch change, with fresh scope and cleared pairing/row state.
  Obsolete worker results cannot populate the new session. Closing the desktop
  joins this worker after explicit bridge shutdown.
- **Create pairing code** uses `BridgeHandle::create_pairing_token` and the bridge's
  exact `qr_payload` implementation. Dark modules render as native rectangles
  with a four-module quiet zone. The URL, selectable one-time code and exact
  selectable payload remain available for manual pairing. A local countdown hides
  the QR at expiry and tells the operator to generate a new code. The screen
  cannot determine whether an unexpired code has already been consumed; use a new
  code after a successful pairing or a phone-reported reuse error. Codes/secrets
  are not logged or persisted by the desktop presentation layer.
- Device refresh lists name/ID, created, last seen (or Never), expiry and paired,
  expired or revoked state. Times are explicitly UTC. Revoke requires an inline
  confirmation. A false acknowledgement reports that no change was made and
  refreshes the list; permission/storage errors remain visible. Device metadata
  is refreshed at bridge startup and on explicit **Refresh** while running, not
  on every queue tick. Last-loaded device rows can remain visible while stopped;
  start the bridge and refresh before acting on them. Revocation is disabled while
  stopped.
- **Bill** exposes up to 100 oldest pending phone scans with barcode (including
  leading zeros), medicine, dispensing quantity, device ID and UTC enqueue time.
  While running, a light worker timer polls this cart queue every three seconds.
  Explicit **Refresh** also reads it while stopped. **Add to bill** re-reads the
  pending row, verifies its medicine/barcode mapping and uses the same candidate
  cart and `quote_invoice` validation as ordinary barcode entry. The Slint thread
  commits the validated candidate only if its session and current cart still
  match. Only after that actual addition does the worker call
  `consume_mobile_cart_addition`. A validation failure leaves the scan pending.
  An acknowledgement failure retains an acknowledgement-only retry, backed by
  processed queue IDs held for this desktop process's lifetime. Clearing/posting
  the cart does not make that retry add the same scan again. Nothing reserves
  stock, dispenses medicine or posts a sale; normal Billing completion and
  prescription/schedule checks still apply.
- **Purchase** exposes up to 100 oldest pending phone bills, with supplier/invoice
  hints, page count, UTC upload time, originating phone and a `needs_review` badge.
  Startup and explicit **Refresh** load this terminal-scoped queue, including while
  the listener is stopped. Empty and error states are explicit. **Review evidence**
  opens the review below. Posting/discarding refreshes the queue and count.

Cart insertion and queue acknowledgement remain separate operations. The
in-memory processed-ID guard prevents ordinary duplicate retries only while this
desktop process lives. A crash after insertion but before acknowledgement can
leave a pending scan, and the cart itself is not durable. Check the current bill
and any completed invoice after a crash; this is not crash-safe exactly-once
processing. No storage, bridge or cloud semantics were changed for this screen.

The persistent warning requires the HTTPS listener to stay on the trusted Private
LAN with a LocalSubnet firewall restriction. The desktop does not create firewall
rules or prove LAN reachability.

### Desktop evidence review and approved posting (Phase 2)

`install_mobile_review` keeps its editable draft/evidence state separate from
pairing and cart acknowledgements. It sends work through the existing owned mobile
worker; queue reads, scope/permission checks, image-path checks, posting and status
writes run there. Closing the window joins that worker. The native Slint 1.9.2
detail view has separate evidence and form scroll areas, with page navigation,
the stored local JPEG and selectable original OCR text beside the corrections.
Missing, inaccessible, wrongly named or out-of-root paths show an explicit warning
and preserve the OCR. Images must resolve beneath the configured local
`%LOCALAPPDATA%\DzyBills\mobile\bills\<upload UUID>\page-N.jpg` directory;
the desktop does not open arbitrary document paths. The listener need not run for
local review.

1. Pick an existing branch supplier; the supplier hint is displayed but does not
   create or select a supplier. **Create supplier in Purchasing** opens the existing
   supplier flow. Return to Mobile and choose that supplier. The open review is
   retained during navigation, but unsaved corrections are held only in memory.
2. A conservative invoice-number hint may prefill the number; ambiguous OCR labels,
   controls and URLs stay blank. Enter/confirm the actual supplier invoice date as
   `YYYY-MM-DD`. V1 has no invoice-date hint, so upload time is never substituted.
3. Select each draft line. Original `raw_text`, matched/suggested name, heuristic
   confidence and original `needs_review` remain visible. Map to an active branch
   medicine by name/composition/manufacturer search. For absent products, **Find /
   create from catalogue** uses Purchasing's existing reference search, resolution
   and inline creation callbacks, including explicit GST/HSN/schedule/conversion
   confirmation. After creation, refresh the branch matches and explicitly map the
   new master. Creating a master is a separate immediate save. Reference MRP never
   replaces the phone line's unit MRP or cost.
4. Correct dispensing quantity, landed unit cost, actual unit MRP, manufacturer
   batch and exact ISO expiry, or remove the line. Unknowns stay blank. Required
   fields and invalid amounts/dates block posting. Explicit zero cost is supported;
   MRP and quantity must be positive. Previews use checked integer paise, with no
   inferred tax/discounts/bonus units or pack conversion. **Confirm line reviewed**
   is required even for complete OCR suggestions; editing/remapping clears that
   line's approval. Confirm the supplier/invoice header before **Approve & post
   purchase bill**. Storage remains authoritative for current-date, active-master,
   supplier, permission, scope and duplicate validation.
5. Approval builds a `PurchaseBillDraft` and calls `post_purchase_bill` with the
   signed-in actor on the pinned branch. Only a confirmed success is followed by
   `set_mobile_bill_status(id, "posted", message, actor)`. Success displays the
   actual supplier invoice number and persisted bill ID, and refreshes purchase
   history, inventory and the pending queue. Home refreshes through its normal
   navigation/refresh action.

Status transitions are `needs_review -> posted` after a confirmed purchase post,
or `needs_review -> failed` through **Discard upload as failed**, which requires a
reason and has no bill/stock effects. Validation/permission/duplicate posting
failures leave the upload `needs_review` and preserve the form. Discarding does not
delete page/OCR evidence. Review changes are not written back to OCR draft rows.

`DuplicatePurchaseInvoice` is checked by the atomic post API, not a UI preflight
query. The UI explains that no additional stock was received. Check Purchasing
history for the same supplier and exact invoice number; correct a mistaken header
or discard a duplicate capture with a reason. Never alter a real invoice number
just to bypass uniqueness.

Posting and status marking are separate operations. If marking fails or returns
false, the UI says the bill **posted** but the upload status is stale, identifies
the actual bill, blocks posting/discard in that review, and offers **Retry status
only**. A worker-owned process-lifetime guard also prevents reposting a confirmed
upload after navigation or scope resets. On restart that guard is gone: first
verify Purchasing history by supplier/invoice, then discard duplicate evidence
with an explanatory reason. A lost/crashed result is not permission to receive
stock again. There is no cross-resource transaction or durable upload-to-bill link.

Branch changes wait for review writes to finish and clear the form/evidence;
queued results carry the existing generation guard. Public storage APIs enforce
Purchase permission and tenant/branch/terminal ownership on every upload read and
status write. No storage, bridge or cloud semantics change for this UI.

## Verification scope

Phase 1's actual desktop/workspace command results, test counts and native UI
verification limits are recorded in
[`ui/mobile-phase1-verification.txt`](ui/mobile-phase1-verification.txt).

Phase 2's desktop helper counts, seven-command verification, synthetic native
review evidence and runtime limits are recorded in
[`ui/mobile-phase2-verification.txt`](ui/mobile-phase2-verification.txt).

`crates/bridge/tests/bridge.rs` uses ephemeral TCP ports, temporary business DBs and
temporary image roots; it never contacts a phone/cloud or a user's live database.
Tests cover schema scope, pairing/expiry/reuse/concurrency/revocation, authorization,
search/scan, sale queue acknowledgement, real stock receipts/overflow, HTTP framing,
bill image/OCR limits, conservative parsing, status ownership and path safety.
The OCR fixture includes one fully labelled product, one uncertain line and one
composition-only suggestion. Real Windows firewall behavior, phone camera/ML Kit,
physical LAN connectivity and the separate desktop review screen are outside
these loopback tests.
