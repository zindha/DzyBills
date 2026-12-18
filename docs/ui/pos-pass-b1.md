# Pharmacy POS — Pass B1

Pass B1 extends the approved deep-blue Pass A system to Inventory, Purchasing,
Prescriptions, Ledger, Returns, GST and Reports. Slint remains pinned to 1.9.2.

## Presentation

- Inventory uses a compact action/search/lookup toolbar, a six-column medicine
  grid and a boxed receive/return or new-medicine side form. Clicking a row
  selects the matching medicine in the receive chooser. Filtering retains the
  original model indices. Barcode lookup remains its existing callback.
- The GST/HSN cell reads the existing medicine record's actual rate and HSN;
  it does not parse the old descriptive string or invent a value. Refresh calls
  the existing inventory reload and updates both rows and medicine choices.
- Purchasing retains purchase-bill and orders/suppliers modes. Catalogue,
  draft lines, history, ordered history lines, PO lines and orders use compact
  grids. The post/clear actions and actual total stay in a fixed footer.
  Catalogue readiness/progress/errors, classification/conversion confirmation,
  selected-line validation, busy state, atomic posting and history retry remain.
- The catalogue status check runs once after login/onboarding, then automatically
  seeds an unseeded local catalogue through the existing worker. Screen changes do
  not cancel or restart it; manual Load remains available for retry. The
  supplier/order panel now uses the shell's single content scroll owner, with
  natural-height PO lines and no nested ScrollView.
- Prescriptions, Returns and GST have blue-gray table headers, aligned amounts,
  compact filters and the original load/print/export/post callbacks. The ledger
  is a 28px summary grid alongside the existing pharmacist/signature controls.
- Reports separates sales/payment amounts, current stock valuation/expiry and
  GST into three grids. Every amount has its own numeric column. Supplied branch
  and consolidated rows are preserved; local filters do not recalculate totals.
- Three small shared components were added: `GridRow`, `GridHeader` and
  `SummaryRow`. Data rows are 28px with 1px rules, alternate white surfaces,
  hover feedback and visible keyboard focus/selection. `DataRow` remains for
  screens outside this pass.

The only Rust changes are presentation glue: exposing the stored GST/HSN,
reusing inventory refresh behind its permission guard, and a pure case-insensitive
text filter because Slint 1.9.2 lacks the newer string methods. Domain/storage
rules, schema, allocation, financial totals, posting, permissions and RSS
measurement are unchanged. Tamil and TN regulatory surfaces remain available.

## Reproduce

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\verify-pos-pass-b1.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\capture-pos-pass-b1.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs\ui\capture-pos-runtime.ps1
```

Verification uses `D:\DzyBills-catalog-target`, disables incremental compilation
and dev/test debug data, and uses `D:\DzyBills-temp`. The seven gates run
sequentially with `-j1` where supported. Exact commands, exits, timings and test
suite results go to `pos-pass-b1-gates/`.

The capture script reuses only Pass A's native helper definitions. Its fixture
defaults to `D:\DzyBills-temp\pos-b1-fixture`, created by `ui_smoke_seed.exe`
only when absent. It verifies the DzyBills process, window title, HWND ownership
and exact client dimensions before `PrintWindow`. Proof includes executable
SHA-256 and fixture identity. Its `finally` block closes the app it launched.
The bundled catalogue is loaded locally; no bridge or firewall change is used.

## Runtime reliability follow-up

The final build, seven-gate exits, exact test totals and native verification
screenshots are recorded here after the current functional follow-up completes.
The isolated capture checks login-triggered first-load without opening Purchasing
or pressing Load, then switches screens during the worker; it also opens
Purchase orders & suppliers, adds multiple lines, checks the single page scroll
and reachable form actions at both target sizes, and captures Inventory,
Purchasing and Reports from the DzyBills HWND.

## Scope limits

Masters/Branches/Users, Audit, Sync, Mobile and Cash Bill preview are Pass B2.
Batch/expiry/MRP billing columns still require allocation-model work. Long real
receipt/order descriptions remain in their original detail field and can be
read by selecting a row; they are not split into fabricated model columns.
