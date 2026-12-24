# DzyBills Android companion: camera and phone sales

The Android project is self-contained in `apps/mobile`. It pairs with a desktop on the same trusted LAN; it does not implement the desktop bridge. Android 8.0/API 26 or newer and Google Play services are required for the scanner UI. Latin OCR is bundled for offline recognition. Version 0.1.0 uses Compose Material 3 in a light theme.

The default APK targets ARM phones (`armeabi-v7a` and `arm64-v8a`), compresses OCR native libraries, and omits preview tooling. Add `-PincludeEmulatorAbis=true` to include x86/x86_64 for later emulator validation. Release configuration enables R8 code/resource shrinking.

## API contract (v1)

Base URL: `https://<desktop-lan-ip>:<port>`. Pairing requires HTTPS without paths, queries, fragments or credentials. Amounts are integer paise. Quantities are positive integers. Expiry is `YYYY-MM-DD`. Barcode strings retain leading zeros.

Pairing QR payload:

```text
dzybills://pair?v=2&url=<urlencoded base>&token=<one-time-token>.<desktop-key-pin>
```

Upgrade both apps, then scan a new QR directly from the trusted desktop. For manual pairing copy the full code including the dot and fingerprint. Android checks the desktop's SHA-256 public key fingerprint, certificate validity and address before sending the one-time token. It stores the pin and bearer token together under Android Keystore protection. Background sync uses the same checks. Old HTTP sessions require re-pairing. Keep the same address, port, pharmacy and branch when upgrading to preserve drafts and pending transactions. Sync before changing destinations; avoid unpairing or clearing app data during the upgrade.

```text
POST /v1/pair
{token, device_id, device_name}
-> {device_token, tenant_name, branch_name, expires_at?}

All other requests carry Authorization: Bearer <device_token>.

GET /v1/health
-> {status, version}

GET /v1/medicines/search?q=<text>
-> [{id, name, pack, mrp_paise, composition, manufacturer}]

POST /v1/scan
{barcode, mode:"sale"|"stock"}
-> {found, medicine?, needs_batch}

POST /v1/sales/scan
{barcode, qty}
-> {ok, line_name, qty, message}

POST /v1/sales/quote
{payment_mode, lines:[{medicine_id, units, discount_bp?}],
 customer_id?, loyalty_points?}
-> {lines:[{medicine_id, medicine_name, units, free_units, offer_name,
           discount_bp, unit_price_paise, discount_paise, total_paise}],
    taxable_paise, cgst_paise, sgst_paise, round_off_paise,
    subtotal_paise, loyalty_discount_paise, payable_paise}

POST /v1/sales
{client_sale_id, payment_mode, lines, customer_id?, loyalty_points?,
 customer_name?, customer_phone?, patient_address?,
 doctor_id?, doctor_name?, prescriber_registration?, prescription_number?,
 tenders?: [{mode, amount_paise}]}
-> {ok, client_sale_id, invoice_id, invoice_number, payment_mode,
    total_paise, taxable_paise, cgst_paise, sgst_paise, round_off_paise,
    loyalty_points_earned, loyalty_points_redeemed,
    loyalty_discount_paise, receipt_text, lines}

GET /v1/held-bills
-> [{id, label, created_at, draft:{customer_id?, customer_name?,
    customer_phone?, payment_mode_code, loyalty_points,
    tenders:[{mode_code, amount_paise}],
    lines:[{medicine_id, units, discount_bp}]}}]

POST /v1/held-bills
{label, draft:{...same draft as GET...}}
-> {ok, id}

DELETE /v1/held-bills/{id}
-> {ok, deleted}   (deleted is false when the bill was already gone)

GET /v1/doctors/search?q=<text>
-> [{id, name, registration, specialty}]

GET /v1/sales/lookup?invoice_number=<invoice>
-> {invoice_number, customer_name, lines:[{invoice_line_id, medicine_name,
    batch_number, expiry, sold_units, returned_units, returnable_units,
    unit_price_paise, line_total_paise, gst_rate_percent}]}

POST /v1/returns
{client_return_id, invoice_number, invoice_line_id, units, reason?}
-> {ok, client_return_id, invoice_number, credit_note_number,
    medicine_name, units, taxable_paise, cgst_paise, sgst_paise,
    igst_paise, round_off_paise, total_paise}

GET /v1/customers/search?q=<text>
-> [{id, name, phone, outstanding_paise, points}]

POST /v1/stock/scan
{barcode, qty, batch_no, expiry, mrp_paise, cost_paise}
-> {ok, medicine_name, message}

GET /v1/medicines/branch-search?q=<text>
-> [{id, name, pack, mrp_paise, composition, manufacturer}] (branch masters only)

POST /v1/barcodes/register
{barcode, medicine_id}
-> {ok, medicine_id, barcode, already_registered, medicine_name}

POST /v1/scan/batch
{batch_number}
-> {found, candidates:[{medicine, batch_number, expiry,
    units_on_hand, mrp_paise, barcodes}]}

POST /v1/bills
{supplier_hint?, invoice_no_hint?, client_upload_id?, pages:[
  {image_b64, mime, ocr_text, blocks:[{text, x, y, w, h}]}
]}
-> {upload_id, status}

GET /v1/bills/{upload_id}
-> {upload_id, status, message, draft_lines?}

Errors: JSON {error, message}, HTTP 400/401/409/413/422/500.
```

`medicine` has the same shape as a search result. The phone preserves optional `draft_lines` as JSON and shows a count if it is an array; the exact server schema is documented in [mobile bridge](mobile-bridge.md#concrete-draft_lines-schema). Authoritative review happens on the desktop. OCR block coordinates are integer pixels relative to the uploaded, rotated JPEG, with origin at its top left. `image_b64` is standard Base64 without line wrapping, `mime` is `image/jpeg`, and omitted hints are absent rather than JSON null.

401 invalidates the saved device credential and requests pairing again. 413 explains that the image payload is too large and asks the operator to remove pages or recapture them. Other JSON errors show the desktop's message. HTML/proxy errors get a readable generic message. Redirects and automatic network retries are disabled so credentials cannot follow another host and writes are not silently replayed. A timeout on a write may mean the desktop accepted it; check the cart/stock or pending bills before retrying. Phone sales use a device-generated `client_sale_id`: retry the same sale unchanged and the desktop returns the original invoice instead of posting a duplicate. A changed payload with the same id is a 409, and a still-processing id is also 409. Phone returns use the same contract with `client_return_id`; retry returns the original credit note, and stock is restored only once. Purchase uploads carry a phone-generated `client_upload_id`; retrying the same identity returns the original upload instead of storing duplicate evidence.

## Held bills, split payment and repeat

**Hold this bill for later** parks the current phone cart on the paired
desktop with a short label, so it can resume on the phone or at the counter
(desktop billing screen's **Held bills** list). The draft carries customer, doctor,
payment mode, loyalty and line medicine ids/units only; no price or stock is
reserved. **Show held bills** lists the branch's parked bills with their line
and unit counts; **Resume** loads one into the cart, re-quotes it through
`POST /v1/sales/quote` (fresh FEFO batch, price, offers and stock) and removes
it from the held list so two operators cannot post it twice. **Delete**
removes a bill that is no longer needed.

**Split payment** takes several modes in one bill: enter an amount for cash,
UPI, card and/or credit. At least one amount must be positive, each mode may
appear once, and the parts must sum exactly to the quoted payable; the first
non-zero mode (in cash, UPI, card, credit order) becomes the bill's headline
mode. A credit part requires a selected customer account, exactly like a
whole credit sale. The phone sends the parts as
`tenders:[{mode,amount_paise}]` on quote and create, and the desktop applies
its normal validation (positive parts, unique modes, first mode equal to
`payment_mode`, exact sum).

After a sale posts (or queues offline), the phone keeps a local copy of the
cart. **Repeat last bill** reloads those medicines, customer and payment
mode at today's prices and re-quotes before the operator completes it; the
copy is cleared on unpair and is never used to skip stock or prescription
checks.

## Pairing and security

Open the desktop's companion pairing screen, then scan its QR or type the base URL and one-time token. Review the server URL and tap Pair. Both devices need to be on the same LAN and the desktop firewall must allow the bridge port. Pairing returns the tenant/branch identity shown on the phone. Pairing and every operational screen have real error states; no local write is represented as desktop success.

The sale screen can search and select an active referral doctor. Selecting a
master sends its `doctor_id`; the desktop snapshots the master name and
registration and posts referral commission. Free-text prescriber details remain
available when no master is selected.

The phone generates a random device ID; the device name is editable. The bearer token is encrypted using an AES-GCM key held by Android Keystore, with ciphertext in private app preferences. App backup is disabled. Tokens and bill contents are never logged by the app. Unpairing erases the local credential and local bill pages; an administrator can revoke the paired device from desktop Mobile. A 401 retains bill work for pairing to the same desktop again. Pairing a different base URL, tenant or branch clears bill drafts/upload history and any pending offline sale/return queue to prevent sending previous pharmacy work to a new destination.

Phone-side sales and returns can be
queued in private app storage when the desktop is unreachable or returns a
server-side failure. The queue is capped at 50 writes, keeps the original
`client_sale_id`/`client_return_id`, and is retried with **Sync pending
sales/returns**; rejected items do not block later ones and can be discarded
explicitly. It also retries automatically on app start when the desktop is
reachable, when Android reports a newly available network, and through a
WorkManager periodic worker with a connected-network constraint (15-minute
minimum) even while the app is closed. The worker uses the same queue and client
identities; transport failures retry and permanent rejections stay for manual
review. Use a trusted isolated pharmacy LAN and verify the URL against the desktop. Keep the bridge off the public Internet. Images and text go only to the paired desktop. Google Play services may download the camera scanner/barcode module separately.

## Stock audit

**Stock audit** on Home counts from the shelf: scan a medicine, read its
recorded batches (`GET /v1/medicines/{id}/batches`), enter the counted
units per batch into the basket, scan the next medicine, then submit once
(`POST /v1/stock/audit`, inventory permission). The desktop posts the same
transaction as its own stock-audit screen — variances adjust batch stock
and write movements — and the phone confirms the batch count and net
variance. Counts are keyed by medicine + batch number, exactly like the
desktop audit. Unknown barcodes can be registered to a branch medicine
from this screen too.

## Printing a bill via Bluetooth

On a posted phone sale, **Print via Bluetooth** sends the desktop receipt
text as ESC/POS to a bonded thermal printer over the standard SPP profile
(`₹` becomes `Rs.`, glyphs outside the printer code page become `?`, the
`TOTAL` line is bold, paper is fed and cut). Printers must already be
paired in Android **Settings → Bluetooth**; the app lists bonded devices,
asks for the `BLUETOOTH_CONNECT` permission at runtime, and remembers the
last printer used. Printing never changes the sale — failures only report
on the phone. Desktop Bluetooth printing is not implemented.

## Sharing bills and payment reminders

Sharing always opens the operator's own WhatsApp or SMS app with the message
prefilled; the app never sends messages itself and holds no provider
credentials. On the posted-sale screen, **Share bill on WhatsApp**,
**Share bill via SMS** and the generic **Share bill…** chooser send the
desktop-rendered receipt text. When a customer with an outstanding balance
is selected on the sale screen, **Remind on WhatsApp** / **Remind by SMS**
prefill the payment-reminder wording (`Hello <name>, this is <pharmacy>.
Your outstanding balance is ₹…`) addressed to that customer's mobile when
one is recorded. Indian numbers are normalised to `91…`; without a usable
number the generic WhatsApp picker link is used. The desktop offers the
same bill sharing (Billing → **WhatsApp bill**) and reminders (Customers →
**Remind on WhatsApp**). Hosted WhatsApp Business API / SMS-gateway sending,
bulk reminders and scheduled auto-reminders are not implemented.

## Phone returns

**Return a sale** loads a completed invoice from the paired desktop, lists only
returnable lines, and posts the chosen units/reason. The desktop uses its normal
return transaction: stock is restored, GST is reversed, the credit note is
numbered, and doctor commission is reversed. The phone shows the actual credit
note and refund total only after desktop confirmation. `client_return_id`
provides the same idempotent retry behavior as sales. The phone cannot cancel a
sale, edit a credit note, or return more than the remaining paid units.

## Capture and OCR

Google code scanner supplies the camera UI; the requested `play-services-mlkit-barcode-scanning` supplies photo barcode recognition. This avoids CameraX and an in-app camera permission. System camera capture uses a private FileProvider URI, and gallery import uses the Android content picker. Scan again can repeat camera scans, and duplicate product scans increment the pending quantity. Sending is explicit.

When a scan matches no medicine, the Sale and Stock screens offer **register this barcode**: search branch medicines, choose the intended master, and the desktop assigns the scanned barcode to it (inventory permission required, duplicate-owned barcodes are rejected, re-registering the same pair reports `already_registered`). Creating a brand-new medicine stays on the desktop, where GST/HSN/schedule/conversion must be confirmed explicitly. A **pack photo** can also be read for its printed batch number: the phone OCRs the photo and only explicitly labelled `Batch`/`B.No` and `EXP`/`Expiry` values are used — on Stock they prefill the batch/expiry fields for the operator to check, and on Sale the batch is looked up on the desktop (`POST /v1/scan/batch`), which returns every in-stock medicine using that batch for the operator to choose from.

Bill pages are decoded sequentially using sample sizes, EXIF rotation is applied, the longest side is limited to 1600 pixels, and JPEG compression bounds each page to 750 KiB. At most five pages are accepted per upload. OCR runs against that exact JPEG so block coordinates match it. Small thumbnails are decoded separately; full page bitmaps are not retained in Compose state. Private bill drafts and upload history survive process restart. Nothing uploads automatically when connectivity returns.

ML Kit `text-recognition:16.0.1` recognizes Latin text and numeric fields on printed Indian bills. It is not a Tamil OCR model. Tamil handwriting, cursive notes, glare, blur, small print, skew, stamps and unusual layouts can fail. OCR text can be reviewed/edited; block text remains the recognizer's original output. A page with no recognized text may still be uploaded as an image after OCR completes. Recognition failures require retry or page removal before upload. The phone never interprets a purchase bill as posted stock; the desktop produces a draft for human review.

## Desktop review and recovery

The [desktop bridge](mobile-bridge.md) implements the v1 endpoints and Mobile screen. A Purchase-authorized operator opens a pending upload in **Mobile > Review evidence**. The original local page images, per-page OCR, raw draft lines, confidence and review flags remain visible beside the editable receipt. Phone OCR is evidence only: it never approves a supplier, medicine, tax classification, quantity, price or stock posting.

Choose an existing branch supplier (or use the existing supplier creation flow), confirm the invoice number and actual printed date, map every retained line to an active branch medicine, and correct dispensing quantity/cost/MRP/batch/expiry. Missing fields block posting. Catalogue search and inline medicine creation reuse Purchasing's explicit GST/HSN/schedule/conversion confirmation; a created master must then be explicitly mapped to the phone line. All lines and the header require operator confirmation, including complete OCR suggestions. No absent values, invoice date or unit conversion are guessed. Corrections stay in desktop memory until posting; closing/reopening a review or changing branch loses unsaved corrections while original evidence remains stored.

**Approve & post purchase bill** uses the existing atomic purchase API; it receives stock once and returns the actual bill/invoice identity. Only confirmed posting marks the upload `posted`. Successful completion refreshes desktop purchase history/stock and the pending list. **Discard upload as failed** requires a reason and changes only the upload status, retaining its evidence. The phone sees `needs_review`, `posted`, or `failed` and the associated desktop message through its original-device status endpoint.

A duplicate supplier invoice is rejected by the purchase post API with no extra stock and leaves the upload `needs_review`. Verify Purchasing history for the same supplier and exact invoice number, correct an erroneous header, or discard a duplicate capture with a reason. Do not change a real invoice number to bypass the duplicate check. If the purchase posted but marking the upload failed, the desktop explicitly warns that status is stale, identifies the posted bill and offers **Retry status only**. Do not post again. After a desktop restart, verify history first, then discard duplicate evidence with a reason. V1 still has no durable upload-to-bill link, mutation idempotency key or automatic background retry.

## Build and validation

Use JDK 17 and Android SDK 35. The Gradle wrapper is included; `local.properties` is ignored. Set `ANDROID_HOME` or add your own `sdk.dir` if required.

```powershell
$env:JAVA_HOME = 'C:\Program Files\Eclipse Adoptium\jdk-17.0.19.10-hotspot'
$env:ANDROID_HOME = 'C:\Android\android-sdk'
cd apps/mobile
.\gradlew.bat :app:assembleDebug --stacktrace
.\gradlew.bat :app:testDebugUnitTest
```

On macOS/Linux, use `./gradlew` with the same task names and a JDK 17 installation. Debug APK: `apps/mobile/app/build/outputs/apk/debug/app-debug.apk`. Unit-test HTML: `apps/mobile/app/build/reports/tests/testDebugUnitTest/index.html`.

No emulator or physical device is attached in this environment. Camera intents, Google scanner/ML Kit runtime behavior, permission/Play-services flows, visual layout, and real LAN upload are not runtime-tested here. JVM tests verify pairing, request serialization, error mapping, OCR normalization, duplicate handling and HTTP contract behavior against a local test server.

The included wrapper built the debug APK successfully. JVM tests: **40 passed, 0 failed, 0 errors, 0 skipped**. Android lint: **0 errors, 11 warnings**; see the verification file for details. Full commands, suite counts, APK checksum and verification limits are in [`apps/mobile/VERIFICATION.md`](../apps/mobile/VERIFICATION.md).
