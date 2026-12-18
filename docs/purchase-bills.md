# Direct purchase bills

A pharmacy operator enters a supplier invoice and receives its stock with one
post. There is no separate receipt after posting the bill. Purchase orders remain
optional planning records: closing an order still changes its status only and
does not receive stock or create a purchase bill.

## Desktop Purchasing flow

The **Purchasing** screen requires the Purchase permission. Its **Purchase bill**
tab receives a supplier invoice directly; **Purchase orders & suppliers** retains
the existing order, supplier creation, and supplier payment workflows.

Opening Purchasing checks the local catalogue status on a worker. An unseeded or
partially loaded catalogue shows **Medicine catalogue not loaded — 244,579
medicines ready** and **Load catalogue**. Only that explicit action starts the
background import. The panel reports cumulative rows, batches, inserted/skipped
counts, and errors; retry resumes committed batches. A completed catalogue shows
**Catalogue ready · N medicines**. See [catalogue loading](medicine-catalog.md).

Choose an existing supplier, enter its invoice number, ISO invoice date
(`YYYY-MM-DD`), and optional notes. Add a supplier on the orders/suppliers tab if
needed. Search by medicine name, composition, or manufacturer; search waits 300 ms
after editing, runs off the UI thread, and displays up to 25 results with name,
pack, pack MRP, composition, and manufacturer. Old search results cannot replace
a newer query. Select a result to resolve it against the active branch master.

A single exact name/manufacturer match links to that master and shows its GST,
HSN, schedule, and conversion. No existing master is overwritten. Without a unique
match, the inline **Create medicine** panel offers an explicit existing-master
choice or a new medicine prefilled with name, composition, and manufacturer;
reference pack and MRP remain visible. GST **12%**, HSN **3004**, schedule
**None / General**, and conversion **1 × 1** are unverified defaults, visibly marked
**confirm**. Dosage form is required and is not inferred. The operator must check
**I confirm GST, HSN, drug schedule and dispensing-unit conversion** before
**Confirm & create medicine** calls the existing medicine creation API. Cancelling
the line creates no medicine. Creating a master is an immediate, separate save;
clearing or cancelling the later bill does not undo that master.

Once linked, enter positive whole dispensing units, batch, ISO expiry, **taxable
unit cost (pre-GST)**, actual unit MRP, purchase GST rate (0/5/12/18) and
intra-state CGST+SGST or inter-state IGST. MRP starts at the catalogue's
integer-paise pack price, formatted as rupees without floating-point conversion;
the operator must correct it for the actual dispensing unit and pack. Cost is
required (explicit zero is supported). The posted line keeps the pre-GST cost as
stock/COGS value; GST is computed on top and stored as ITC, while the bill stores
taxable goods total, input tax and grand total. **Add line** preserves repeated
medicines/batches as separate invoice lines; **Remove** removes a draft line.
Line and bill previews show GST-inclusive amounts using checked integer paise.
Add or cancel the pending product before posting.

**Post purchase bill** uses the signed-in actor and the existing atomic post API
on a worker. Controls disable while work is pending. A duplicate invoice explicitly
says it is already posted for that supplier and that no additional stock was
received. Any failure preserves the header and added lines. Only a confirmed
successful post clears the form, shows the supplier invoice number and total,
and refreshes bill history, inventory, and the local overview. History displays
the latest 50 branch bills with supplier, invoice, date, total, and expandable
receipt lines in their original order. Loading, empty, retry, error, and success
states use the existing UI tokens and native keyboard controls.
At the supported desktop sizes, the bill form scrolls independently from history;
long result lists and confirmation forms need vertical scrolling.

Switching branches clears this draft and history; it waits for pending purchase
resolution, creation, or posting to finish so a form cannot cross branch scope.
Catalogue import is global and can continue across navigation/branch changes.
The desktop owns its worker handles and joins outstanding work when it closes.

![Purchase GST and tax type fields](ui/set10-purchase-itc.png)

## Shortbook and purchase orders from shortages

The **Purchase orders & suppliers** tab maintains a **shortbook**: active
medicines whose unexpired stock is below their configured reorder level.
Each row shows stock on hand, the reorder level, units sold in the last 30
days, the suggested quantity — the larger of the top-up to the reorder
level and the last 30 days of sales — plus the medicine's last supplier and
unit cost from purchase history. Medicines without a reorder level are not
listed. **Create purchase orders** groups short items by last supplier and
creates one ordinary purchase order per supplier (notes: “Auto-created
from shortbook”) for review in the orders list; items with no purchase
history are reported as needing a supplier first, and a failure for one
supplier does not stop the others. Nothing is sent to a supplier
automatically.

## Importing a distributor bill file

The **Purchase bill** tab can import a bill supplied as a **CSV/TSV** file or
an **XLSX/XLS/ODS** spreadsheet (first sheet). Enter the file path (or leave
it blank on first use to create a template at
`%LOCALAPPDATA%\DzyBills\import\purchase-bill.csv`) and choose **Import bill
file**. Importing never posts stock: matched lines are added to the normal
draft for review, and the existing **Post purchase bill** flow — including
the duplicate supplier-invoice check — still applies.

Columns are matched by header name (case-insensitive), so distributor files
can use common synonyms: `name`/`product`, `qty`/`quantity`, `rate`/
`unit cost`/`PTR`, `mrp`, `batch`/`batch no`, `expiry`/`exp`, plus optional
`manufacturer`, `barcode`, `free qty`, `gst_rate`, `qty_basis`
(`unit`/`strips`/`boxes`) and `tax_type` (`intra`/`inter`). Required:
name, quantity, unit cost, MRP, batch, expiry. Money may carry `₹`/`Rs.`
and thousands separators; expiry may be `YYYY-MM-DD`, `DD/MM/YYYY`,
`MM/YYYY` or `MM/YY` (month-only values resolve to the month-end).

Matching is conservative: a line is added only when it resolves to exactly
one active branch medicine — by exact barcode first, otherwise by unique
name + manufacturer. Ambiguous or unknown rows are listed in the import
report for manual entry, rows that fail validation are reported by row
number, and quantity/free-quantity strips or boxes are converted with the
matched master's pack. When the file omits GST, the master GST rate is used
in the draft; the operator reviews every line before posting. **PDF bills
are not imported yet** — use the phone photo/OCR flow for those.

## Workflow and API

1. Choose a supplier already belonging to the active branch.
2. Resolve each product to an active branch medicine master. The UI may use the
   [reference catalogue](medicine-catalog.md) to help with selection, but must
   confirm and resolve that reference to a tenant `medicine_id` before posting.
3. Enter the supplier invoice number/date, optional notes, and each medicine's
   dispensing-unit quantity, pre-GST taxable unit cost, actual per-unit MRP,
   GST rate/tax type, batch number, and expiry date.
4. Call `Database::post_purchase_bill(&draft, actor_user_id)` once. On success it
   returns a `PurchaseBillRecord` containing all persisted receipt lines and
   totals. The stock is already available for normal inventory/FEFO operations.
5. Use `Database::purchase_bills(limit)` for active-branch history. Results are
   newest first by posting time, then insertion order for timestamp ties; lines
   retain invoice entry order. The limit is clamped to 1–100, like other bounded
   storage history APIs. This read API follows the existing purchase-order
   history convention and has no actor parameter.

`PurchaseBillDraft`, `PurchaseBillLineDraft`, and `PurchaseBillError` are exported
by `dzybills-domain`. `PurchaseBillRecord` and `PurchaseBillLineRecord` are exported
by `dzybills-storage`. Draft dates use `BusinessDate`; record dates use ISO text,
matching existing storage records. Monetary fields use integer-paise `Money`.

## Validation and prices

Supplier ID, invoice number, and each medicine ID must be nonempty after trimming
and at most 200 characters. Notes are optional and at most 200 trimmed characters.
Bills contain 1–1000 lines; a medicine may appear more than once, allowing separate
batches or repeated supplier invoice lines. Quantities are positive whole
dispensing units, pre-GST unit costs are nonnegative, and MRP must be positive.
Zero-cost stock is permitted.

`validate()` checks fields and checked totals. `validate_for(today)` additionally
rejects future invoice dates and stock expired before `today`. Posting obtains
`today` from the existing local SQLite business date, just like `receive_stock`.
An expiry equal to today is accepted. An old supplier invoice never permits
receiving stock that has already expired at posting time. Dates use the existing
`BusinessDate` calendar range and rules. Batch numbers use exactly the existing
`StockReceipt` rules: a nonempty, bounded ASCII batch identifier made of letters,
digits, hyphens, slashes, or periods.

Each line total is `paid_units × unit_cost_paise`, where
`paid_units = units - free_units`. Scheme free units are received into stock but
never contribute to the payable total or input tax. Both operations use checked `i64` arithmetic and reject overflow. Batch
top-ups also check both cumulative received quantity and quantity on hand.
`total_paise` is the pre-GST goods total; `tax_paise` and `grand_total_paise`
carry captured input tax and the payable total. This API does not infer
discounts, freight, or rounding adjustments.

**HSN and drug schedule come from the branch medicine master; the purchase GST
rate and intra/inter-state tax type are entered per bill line.** Posting
does not infer, change, or validate their classification from the product name,
catalogue composition, or source MRP. The operator must verify the medicine master
and dispensing-unit conversion before posting. Catalogue pack MRP is reference
data and is not automatically the unit MRP or purchase cost on this bill.

## Schema and duplicate invoices

Migration `0013_purchase_bills.sql` adds:

- `purchase_bills`: bill identity, tenant/branch/supplier foreign keys, supplier
  invoice number/date, nonnegative `total_paise`, notes, posting user, and creation
  and update timestamps. An index covers `(branch_id, created_at)`.
- `purchase_bill_lines`: line identity, cascading bill foreign key, medicine
  foreign key, positive units, nonnegative `unit_cost_paise`, positive `mrp_paise`,
  batch number, expiry date, nonnegative `line_total_paise`, and creation time.
  An index covers `purchase_bill_id`.

`0027_purchase_gst.sql` adds supplier GSTIN plus line GST rate, intra/inter
state, taxable value and input CGST/SGST/IGST. `0028_purchase_tax_header.sql`
adds bill-level `tax_paise` and `grand_total_paise`; `total_paise` stays the
pre-GST goods total. Existing rows backfill taxable value from `line_total_paise`
with zero tax, and grand total from the goods total.

`UNIQUE(branch_id, supplier_id, invoice_number)` prevents a supplier invoice being
received twice, including retries of the same post. The saved invoice number is
trimmed; comparison is SQLite's case-sensitive default. The same number from a
different supplier or branch is permitted. A duplicate returns
`StorageError::DuplicatePurchaseInvoice` without receiving any additional stock.
There is no update/delete API for posted bills or their lines. The schema's
cascade is a referential-integrity safeguard, not a supported bill deletion
workflow. Supplier and medicine display names in history come from their current
masters; invoice amounts, batch details, and dates remain the stored snapshots.

## Stock receipt and atomicity

One SQLite transaction contains the entire post:

- Validate the supplier's tenant and branch and insert the unique bill header.
- For each line, require an active medicine in that tenant and branch; create
  or top up its batch, write one `purchase` stock movement, and insert the bill
  line. The movement reference is the trimmed supplier invoice number.
- Write one `PURCHASE_BILL_POSTED` audit entry and one finalized `purchase_bill`
  `create` sync-outbox event, including the full bill and per-line batch identity,
  quantity, cost, MRP, expiry, totals, and resulting stock balance.
- Commit only when every write succeeds.

Both `receive_stock` and purchase bill posting use the same transaction-level
batch helper. Batch identity is medicine + trimmed batch number + expiry in the
active branch. A match increases received/on-hand units and adopts the latest
cost and MRP; a different expiry creates a different lot. Existing receipt date
and batch identity remain unchanged on top-up. Repeated matching lines on one
bill top up sequentially and each gets its own movement. Existing standalone
`receive_stock` still writes its original stock-received audit and batch-number
movement reference; it does not create a purchase bill.

A missing/inactive/foreign medicine, missing/foreign supplier, invalid receipt,
duplicate invoice, quantity/amount overflow, or database/audit/outbox failure
leaves no partial bill, lines, batch changes, movements, audit entry, or event.
The tests inject a late outbox failure to verify that even an earlier top-up's
quantity and latest prices are restored by rollback.

## Permissions and synchronization

Posting requires `Permission::Purchase`. Explicit unknown, inactive, or
unauthorized actors receive `StorageError::Forbidden`; an otherwise capable
actor from another tenant is also rejected. `None` retains the existing trusted
system-context convention; interactive callers must pass the signed-in user ID.
All bill reads and referenced supplier/medicine checks scope to the active tenant
and branch.

The finalized outbox event is enqueued in the same transaction as stock and audit.
Normal sync retry and immutable-entity conflict rules apply. Offline replay must
validate the captured receipt and monetary invariants without comparing expiry
to the later replay date: valid stock may expire while a device remains offline.
The cloud reference service accepts validated `purchase_bill` snapshots into its
existing immutable event log for push/pull and conflict handling. This change
does not add a cloud purchase-report projection or replay received quantities
into another branch's inventory.
