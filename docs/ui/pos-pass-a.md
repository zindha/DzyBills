# Pharmacy POS — Pass A

This pass applies the supplied Indian pharmacy reference to the shared theme,
authenticated shell, Home and Billing. The other screens inherit the compact
controls and palette; their forms have not been rewritten.

## Visual system

- Deep-blue `#1f4e79` title bar, white header text, cool-gray `#e8edf2`
  canvas, white data surfaces, `#dbe5ee` grid headers, `#c7d2dc` rules.
- Squared 1–2px corners; 11/12/13/16/24px type; Consolas money; 28px
  controls and data rows. Teal is reserved for actions/success, amber/red for
  attention and restricted schedules.
- 30px identity strip, 28px permission-filtered module strip, Masters menu,
  and 24px status strip. Branch/terminal, authenticated account, IST clock,
  measured resident memory and English/Tamil switching remain live.
- Home is a today strip, recent-invoice table, TN checklist and compact
  actions. Billing has a boxed bill header, barcode/quantity toolbar, aligned
  medicine grid, 290px summary/payment panel and keyboard strip.

## Data and behavior

Recent bills come from the existing branch-scoped `recent_invoices(12)` query,
shown only with Reports permission. Today's figures use the existing ledger
and medicine records. The expiry figure counts stocked medicine masters whose
earliest on-hand expiry is already due or within 30 days; it is not a fabricated
batch count or a claim that every batch has been reviewed.

`QuoteLine.unit_price` is the real allocated rate only when all FEFO allocations
for that medicine have the same rate. The grid displays `Mixed` otherwise.
Gross uses the quote's exact pre-rounding line total; taxes, round-off and net
come from the existing invoice totals. No batch, expiry or MRP is invented for
the bill grid. Discount is explicitly `Not applied`, since this checkout has no
discount entry feature.

Bill numbers remain `On save` until issued by the existing transaction.
Save and Print invoke the existing callbacks. Hold keeps the current single
cart and patient/prescriber inputs in this process and returns to Home; it is
explicitly labeled `Hold · session`. It is not persisted and does not reserve
stock. Clear resets the cart, totals and patient inputs. F2/F3/F4/F8 retain
their existing barcode/quantity/payment/save actions.

Billing focus is deferred by 50ms when the conditional workspace opens.
Immediate focus during construction caused Slint 1.9.2 to recursively query
the new ancestor layout through its accessibility geometry. The native
verification log retains that failed attempt separately from final evidence.

## Reproduce verification

Run from `D:\Projects\DzyBills`:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\verify-pos-pass-a.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\capture-pos-pass-a.ps1
```

The verification script sets the requested D: target/temp paths, disables
incremental compilation and dev/test debug info, and runs the seven Cargo
commands sequentially with `-j1` where supported. Final commands, exits,
timings and per-suite counts are recorded in `pos-pass-a-gates/`.

The capture script uses an isolated fixture at
`D:\DzyBills-temp\pass-a-fixture`, initially created by the existing
`ui_smoke_seed.exe`; the login is the synthetic UI verification account.
It verifies process name, window title, HWND ownership and exact client size,
then calls Windows `PrintWindow` on that DzyBills HWND and crops to the client.
Images are real native renders, not OpenChamber or browser mockups. The proof
JSON records binary hash, fixture, process ID and screenshot dimensions. No LAN
bridge or firewall configuration is involved.

Required images are `pos-home-1280x900.png`, `pos-home-1180x820.png`,
`pos-billing-1280x900.png` and `pos-billing-1180x820.png`. A Tamil Home image,
automation trees, native stderr and `pos-pass-a-capture-proof.json` accompany
them.

## Pass B

- Convert Inventory, Purchase, prescription register, ledger, Returns, GST,
  Reports, Masters, Audit, Sync and Mobile into individually tuned dense
  screens; this pass only changes their inherited theme/controls.
- Design batch/expiry/MRP columns from actual allocated batch records if the
  bill model is extended to expose them.
- Persist multiple held bills and add an explicit recall workflow if required;
  the current action holds one session draft.
- Add discount input only alongside a real domain/checkout discount model.
- Review long translations, large datasets, horizontal/vertical scrolling,
  tab order and print-layout polish across the remaining modules.
