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

F4 selects payment and arrow keys change it; F8 saves through the existing stock,
permission and prescription validation. Cash tender/change, Print last bill,
Hold · session and Clear retain their existing behavior. Hold keeps discounts
within the current process; it does not reserve stock or persist a held bill.

The Billing grid uses local 11px cells and 34px rows with a 234px payment card.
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
