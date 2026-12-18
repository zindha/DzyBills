# Billing counter entry

## Medicine search, scan and quantity

Billing has one **Search medicine or scan barcode** box. F2 focuses it; F3
focuses quantity, where Up/Down changes whole dispensing units. Enter in either
box, or **Add · Enter**, adds the selected medicine and returns focus to search.

Typing searches active medicines in the current branch after a 180ms pause,
using the existing permission-checked `search_medicines` API. Up to six compact
suggestions show name, dosage form, strip/box pack conversion, schedule, GST and
actual total stock. The result hint spells out **Up/Down to select**; Enter adds
and Esc closes suggestions. Exact
barcode matches take priority on Enter, including leading zeroes. A single name
result adds directly. If several results arrive before a selection is available,
Enter opens the list for selection. An empty result shows **No medicine found.
Check the name or barcode.**

Enter refreshes the search and preserves the selected medicine's ID, so changing
the query cannot reuse an earlier selection. Name-selected masters can be added
without a registered barcode. Adding an existing medicine increments its units
and preserves its line discount. Invalid quantities or unavailable stock leave
the current cart unchanged.

## Quote-backed POS grid and line discounts

The grid shows **#, Medicine, Sch, Batch, Exp, Qty, Pur ₹, Sale ₹, MRP ₹,
Disc %, Disc ₹, Amount ₹**. Every field comes from the existing `QuoteLine`;
money columns show rupees per dispensing unit, or line totals as labelled.
Schedule abbreviations are **Gen / Sch H / Sch H1 / Sch X**. Expiry is displayed
as **MM/YY**, while stored dates remain ISO.

FEFO can span batches and prices. A quote's absent common batch, expiry, purchase
rate, sales rate or MRP (`None`) displays **Mixed**, never a literal `None`,
blank, zero or an arbitrary representative lot/rate. A present but empty batch
label or invalid expiry displays **-**; a real zero money value displays **0.00**.
This is a display rule for the existing quote, not a replacement FEFO calculation.

Select a cart row to edit **Discount %** in the compact detail panel. Enter `0`,
`10`, `10.5` or another value from 0 through 100 with at most two decimal places,
then press Enter or **Apply**. Parsing uses exact integer basis points (`10.5`
becomes `1050`) and updates `SaleLineDraft.discount_bp`; there is no separate
discount calculation/model in the UI. Re-quoting supplies the actual discount
amount and net line total. Invalid input keeps the previous quote and cart.
The customer card includes a **place of supply** state code; blank uses the selected customer's GSTIN state, otherwise Tamil Nadu. A different state charges IGST, and the payment card shows an IGST row. B2C inter-state invoices above ₹2.5 lakh enter GSTR-1 B2CL.

The payment card shows gross before discount, total discount, the existing GST
split, round-off and net payable. Saving persists the same per-line discounts.

## Billing core contract and rounding

`Database::search_medicines(query: &str, limit: u32, actor_user_id: Option<&str>)`
returns `Result<Vec<MedicineRecord>, StorageError>`. It trims the query; an empty
query or zero limit returns no rows. The hard limit is 30. Exact text barcodes
rank first, case-insensitive name prefixes second, and name substrings third;
ties sort by name, strength and ID. Barcodes remain strings, so `001234` is
different from `1234`. `%`, `_` and `\` are literal search characters. Only
active medicine masters in the active or pinned branch are returned. An explicit
actor needs `Bill` or `ManageInventory`; permission checks also run for empty
queries. `None` follows the storage API's trusted internal-caller convention;
interactive callers must supply their actor ID.

`SaleLineDraft::new(medicine_id, units)` creates a zero-discount line;
`.with_discount_bp(bp)` sets the requested rate. The public `discount_bp: u16`
field is validated in `InvoiceDraft::validate` and pricing accepts only
`0..=10000`: one basis point is 0.01%, and 1000 is 10%.

`quote_invoice` and `create_invoice` both use `sale_line_data` and its FEFO
allocations. Batch number, expiry, purchase rate and MRP come from the batches
actually allocated, never from the medicine-list `nearest_*` hints. Retail
sales rate is the allocated MRP. Wholesale pricing can use its configured PTR,
with the actual batch MRP still exposed separately. Each `Option` quote field
is evaluated independently: two distinct batches can have a mixed batch number
but a common expiry and common prices. `unit_price` is present only when every
allocated unit price agrees. `schedule_code` / `schedule_name` come from the
medicine master (for example `h1` / `Schedule H1`); the UI abbreviates the label.
A quote does not reserve stock, so another sale or receipt can change the next
checkout's allocations.

For a sale line, amounts are integer paise:

```text
gross = sum(allocated paid units × allocated sales rate)
discount = floor((gross × discount_bp + 5000) / 10000)
net = gross − discount
taxable = floor((net × 100 + (100 + GST%) / 2) / (100 + GST%))
GST = net − taxable
CGST = floor(GST / 2); SGST = GST − CGST
```

The operations are checked for overflow. Half-paise discounts round upward.
For a line spanning FEFO batches, cumulative gross determines the cumulative
rounded discount; each batch receives the difference from the preceding
cumulative discount. This rounds once per medicine line and preserves the
result when the line splits into batches. For example, two batches at 105 paise
each with 10% off have gross 210, discount 21, and net 189; the batch discounts
are 11 and 10, and their nets 94 and 95. GST is split on each persisted batch's
net, with an odd tax paise assigned to SGST. Inter-state sales put the tax in
IGST. Invoice totals sum those batch splits, then round the final net to the
nearest rupee, with 50 paise rounding upward. `LineTotals`, `QuoteLine` and
`InvoiceTotals` expose `gross` and `discount`; their `total` remains net.

Migration `0015_line_discounts.sql` adds `discount_bp` (0–10000) and
`discount_paise` (non-negative) to both `invoices` and `invoice_lines`. Existing
rows default both values to zero without changing their money totals. Invoice
lines persist the effective rate and their allocated discount; the header
stores the common rate or zero when rates differ, plus the exact summed discount.
`InvoiceRecord` exposes `gross`, `discount`, `discount_bp` and `totals()`;
`InvoiceLineRecord` exposes `gross`, `discount`, `discount_bp`.
`InvoiceDetailLine` exposes the original discount fields for return/history reads.
The header zero-rate sentinel must not be interpreted as a zero discount amount.

Discounted refunds use the original persisted line net, prorated over its paid
units. Successive credit notes use cumulative differences for net and tax, so
partial returns together restore the original line amounts, including a FEFO
rounding remainder. Discounted invoice refunds round the cumulative returned
net, then subtract previous refunds, preventing per-note rounding from refunding
more than the original rounded payable. Free scheme units are not refundable;
loyalty and customer-credit handling remain separate from the line discount.
Older invoice rows whose saved monetary discount is nonzero but whose rate is
zero also use that persisted net when returned; they are not refunded at gross.

Receipt structures keep the same fields. The text/thermal renderer derives each
line's discount as paid quantity times its rate minus its saved net, prints the
gross multiplication, then shows **Discount** and **Net** for a discounted line.

Cloud invoice replay now groups one medicine's FEFO batch lines in payload
order and applies the same cumulative discount rounding as local checkout before
splitting GST on each batch net. A valid cumulative batch discount such as the
11/10-paise example therefore replays successfully rather than being rejected.
Customer-return replay continues to validate the supplied net line total and its
tax split; the local cumulative refund remains exact. The reference cloud service
still does not materialize a full inventory/accounting reconstruction.

F4 selects payment and arrow keys change it; F8 saves through the existing stock,
permission and prescription validation. Cash tender/change and Print last bill
retain their existing behavior.

**Split tender** pays one bill with several modes: tick **Split tender** in
the payment card and enter the Cash/UPI/Card/Credit amounts; the remaining
indicator must reach zero before saving. Tender amounts must be positive,
each mode appears once, and the first tender becomes the bill's payment
mode. The tenders must sum exactly to the post-loyalty payable or the save
is rejected with both amounts shown. A credit tender posts only its portion
to the customer's udhaar ledger (and counts only that portion against a
wholesale credit limit) and requires a selected customer. Receipts print
each tender when split. Returns allocate the refund across the original
tenders proportionally (cumulative rounding), so drawer cash and udhaar
reversals follow the cash/credit shares. Day-book cash and the payment-split
report total tenders, not the headline payment mode. Held bills and Repeat
last bill preserve the split. Phone sales accept the same optional
`tenders` list through the bridge; the Android UI still offers single-mode
payment only.

**Hold bill** saves the current cart — lines with discounts, customer,
patient/prescriber details, referral doctor, payment mode, place of supply
and loyalty redemption — as a durable branch draft (`held_bills`, migration
`0044`), then clears the counter. Held bills survive restarting the app and
appear under **Held bills** on the Billing screen (refreshed when entering
Billing). **Resume** re-quotes the lines at current stock and MRP through the
normal FEFO path and restores the entered fields; a medicine that is no
longer active, or a quote failure, keeps the held bill saved. Resuming
consumes the draft. **Delete** discards it. Holding never reserves stock.

**Promise orders** record customer demand that cannot be met today
(Billing → Promise orders panel): enter the medicine name or scan its
barcode, quantity, and the customer's name/mobile (falling back to the
bill customer fields), then **Record promise**. When the medicine resolves
to a branch master, the best in-stock substitute is stored and shown —
same normalised generic name, with strength and dosage form matching when
both sides carry them; it is a suggestion to verify, never auto-billed.
Open promises list newest demand first with **Fulfil** (optionally linked
to the supplying invoice in storage) and **Cancel** actions. Promises
reserve no stock and create no invoice; they are branch records for
follow-up when stock arrives.

**Repeat last bill** (enabled with an empty cart after a save) rebuilds the
cart from the last completed invoice: paid units per medicine (free scheme
units excluded), per-line discounts, customer/doctor names and payment
mode, then re-quotes so current stock and prices apply before saving.

The Billing grid uses local 12px cells and 34px rows with a 234px payment card.
The **Disc %** header and values share a 56px column so the complete label fits.
The payment card uses 6px vertical gaps to keep its bottom edge visible at
1180×820 with three cart lines.
The shell `content-scroll` is its only scroller, including when suggestions or
more cart rows increase the page height. There is no nested horizontal or
vertical `ScrollView` in Billing (Slint 1.9.2).

## Native visual evidence

Fresh synthetic fixtures and HWND verification are reproduced with:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\capture-billing-pos.ps1
```

The script seeds a fresh database with the existing `ui_smoke_seed.exe`, removes
only that fixture's Schedule X barcode to exercise name/ID entry, and verifies
the DzyBills process/title/HWND before client-only `PrintWindow`. UI Automation
queries filter for the required controls and take one bounds snapshot per size;
captures avoid whole-tree dumps and `Bitmap.Clone`. No LAN listener or firewall
operation is involved. It closes its desktop process on success or failure.
Editor handles are refreshed after re-quoting because Slint can reconstruct the
selected-line editor; an old automation handle must not drive later clicks.
Mouse input allows a short move/press/release interval. The F4/F8 check waits
for re-quoting and payment selection before saving rather than sending those
keys in one uninterrupted burst.

- [Billing at 1280×900](ui/billing-pos-1280x900.png)
- [Billing at 1180×820](ui/billing-pos-1180x820.png)
- [Name suggestions](ui/billing-pos-search-1280x900.png)
- [Capture, keyboard and persisted-discount proof](ui/billing-pos-capture-proof.json)
- [STEP 1 verification record](ui/billing-pos-verification.md)
- [1280×900 control bounds](ui/billing-pos-1280x900-bounds.json) and
  [1180×820 control bounds](ui/billing-pos-1180x820-bounds.json)

![Billing grid with selected-line discount at 1280×900](ui/billing-pos-1280x900.png)

![Billing grid and payment at 1180×820](ui/billing-pos-1180x820.png)

The final native capture exits **0**. It verifies three medicine rows, the
three-result suggestion list, barcode and no-barcode name entry, keyboard and
mouse selection, F2/F3, invalid-discount retention, Hold/resume and Clear. The
selected three-unit Paracetamol row changes from **0 / 0.00 / 30.00** to
**10.5 / 3.15 / 26.85** in Disc %, Disc ₹ and Amount ₹. A later one-unit F4/F8
sale persists UPI, **1050 basis points / 105 paise discount / 895 paise line
net**, rounded to **900 paise payable**. Desktop stderr is empty.

All twelve column headings and the complete Payment card are visible in both
renders. At 1180×820 the bottom shortcut legend falls below the first viewport;
Billing keeps the shell's single scroll owner. The synthetic capture does not
start the mobile bridge or change firewall rules.

Run the seven Cargo gates with the same single-job target/profile environment:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\verify-billing-pos.ps1
```

The runner stores per-gate stdout/stderr and command/exit/duration records in
`ui/billing-pos-gates/`. Its `run.json` also records source SHA-256 hashes and
the target, debug, incremental, temporary-directory and job settings, so a
later constructor or layout patch can be distinguished from the verified run.
The final 2026-12-01 run exits **0 for all seven gates**, with **289 tests
passed / 0 failed / 0 ignored** (bridge 28, cloud 17, desktop 40, domain 92,
storage 112). Current source and captured-binary hashes match the gate record.
The AST-only graph update exits **0** with **5,490 nodes / 9,553 edges /
484 communities**; its existing parser/metadata warnings are recorded in the
[verification record](ui/billing-pos-verification.md#knowledge-graph).

## Printed-pack expiry and Enter navigation

Enter printed pack expiry as **MM/YY**, for example `02/27`. A month-only
expiry means the **last calendar day of that month**: `02/27` becomes
`2027-02-28`, `02/28` becomes `2028-02-29`, and `11/26` becomes `2026-11-30`.
The batch remains valid through that last day and is expired the following day.
Two-digit years mean 2000–2099. `MM/YYYY`, `YYYY-MM`, and a full `YYYY-MM-DD`
are also accepted; a full date keeps its actual day. Impossible dates and
years outside 1900–2999 are rejected.

Inventory and purchase/mobile receipt lines display **MM/YY**. Stored batch,
purchase, invoice, export and report dates remain ISO `YYYY-MM-DD`. Viewing an
existing mobile line and changing its quantity or price preserves an existing
exact expiry day. Editing the expiry month applies the month-end rule. Original
phone/OCR evidence remains untouched. Supplier invoice dates and other business
dates still require ISO dates.

Enter advances through the counter-entry text fields while Tab and Shift+Tab
keep their native order:

- Stock receipt: units → batch → expiry → unit cost → MRP → Receive stock.
  The last field focuses Receive stock; press Enter again or click to receive.
- Purchase bill: search/select medicine → quantity → batch → expiry → unit
  cost → MRP → Add line. Adding a valid line clears and focuses medicine search.
  After search results arrive, Enter selects the first displayed medicine;
  verify its identity before adding the line, or use another result's Select.
- Purchase order line: units → unit cost → Add line.
- Medicine creation: Enter advances through the visible text fields to the
  final confirmation/save controls. Classification and pack conversion still
  require explicit verification.
- Billing: search by name or scan/type a barcode and press Enter to add;
  focus returns to the same search box for the next item.

Advancing from a final numeric field focuses its action button. It does not
post a receipt or bill. Errors stay on the active form for correction.
Native choice controls keep their arrow/Enter selection behavior and Tab order;
medicine classification confirmation remains an explicit checkbox action.
