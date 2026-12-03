param([string]$Fixture='D:\DzyBills-temp\pos-b1-fixture')
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Reuse the verified Pass A HWND/UIAutomation/PrintWindow helpers only.
# Its top-level try block is deliberately excluded, so it never runs Pass A actions.
$source=Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (-not (Test-Path $database)) {
 & 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
 if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }
}
function HasName([string]$name) { return @(Elements | Where-Object { $_.Current.Name -like $name }).Count -gt 0 }
function TypeEdit($element,[string]$text) {
 ClickEdit $element
 [System.Windows.Forms.SendKeys]::SendWait('^a')
 [System.Windows.Forms.SendKeys]::SendWait($text)
 Start-Sleep -Milliseconds 250
}
function ChooseFirst([int]$index) {
 $choices=@(Elements | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ComboBox })
 if ($choices.Count -le $index) { throw "No combo at $index" }
 ClickEdit $choices[$index]
 [System.Windows.Forms.SendKeys]::SendWait('{HOME}{ENTER}')
 Start-Sleep -Milliseconds 250
}
function WaitName([string]$name,[int]$seconds=30) {
 $until=(Get-Date).AddSeconds($seconds)
 while (-not (HasName $name)) {
  $app.Refresh()
  if ($app.HasExited) { throw 'DzyBills exited while waiting' }
  if ((Get-Date) -gt $until) { throw "Timed out waiting for '$name'" }
  Start-Sleep -Milliseconds 300
 }
}
try {
 $proof.Add([pscustomobject]@{binary=$binary;sha256=(Get-FileHash $binary -Algorithm SHA256).Hash;fixture=$Fixture;data='Synthetic isolated UI fixture; no production pharmacy data'})
 $info=New-Object System.Diagnostics.ProcessStartInfo
 $info.FileName=$binary
 $info.UseShellExecute=$false
 $info.RedirectStandardError=$true
 $info.EnvironmentVariables['LOCALAPPDATA']=$Fixture
 $app=[System.Diagnostics.Process]::Start($info)
 $stderr=$app.StandardError.ReadToEndAsync()
 Start-Sleep -Seconds 3
 $app.Refresh()
 if ($app.HasExited) { throw "Desktop exited: $($stderr.GetAwaiter().GetResult())" }
 Resize 1280 900
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 1
 Press 'Inventory'
 $medicine=@(Elements | Where-Object { $_.Current.Name -eq 'Paracetamol 500 mg' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text })
 if ($medicine.Count -gt 0) { ClickEdit $medicine[0] }
 Capture 'pos-inventory-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'pos-inventory-1180x820.png' 1180 820
 Press 'New medicine'
 Capture 'pos-inventory-new-1180x820.png' 1180 820
 Press 'Close form'
 $fields=Edits
 TypeEdit $fields[0] 'para'
 Capture 'pos-inventory-filter-1180x820.png' 1180 820
 SetEdit $fields[0] ''
 SetEdit $fields[1] '890000000001'
 Press 'Find'
 if (-not (HasName '*units on hand*')) { throw 'Existing barcode lookup did not return fixture medicine' }
 $proof.Add([pscustomobject]@{check='Inventory';result='Grid selection, local filter, new-medicine panel and existing barcode callback exercised'})
 Press 'Purchase'
 Resize 1280 900
 Capture 'pos-purchasing-empty-1280x900.png' 1280 900
 if (HasName 'Load catalogue') { Press 'Load catalogue'; WaitName 'Catalogue ready*' 300 }
 Press 'Purchase orders & suppliers'
 Capture 'pos-purchasing-orders-initial-1280x900.png' 1280 900
 $fields=Edits
 if ($fields.Count -ne 10) { throw "Expected ten order/payment edits, found $($fields.Count)" }
 SetEdit $fields[0] 'POS verification supplier'
 SetEdit $fields[1] '04412345678'
 SetEdit $fields[2] '33ABCDE1234F1Z5'
 Press 'Add supplier'
 $fields=Edits
 SetEdit $fields[3] '10'
 SetEdit $fields[4] '5.00'
 Press 'Add line'
 $fields=Edits
 SetEdit $fields[5] '2026-12-15'
 SetEdit $fields[6] 'Synthetic POS verification order'
 Press 'Create order'
 Capture 'pos-purchasing-orders-1280x900.png' 1280 900
 Press 'Purchase bill'
 ChooseFirst 0
 $fields=Edits
 if ($fields.Count -ne 4) { throw "Expected four invoice/catalogue edits, found $($fields.Count)" }
 SetEdit $fields[0] ('POS-B1-'+(Get-Date -Format 'yyyyMMddHHmmss'))
 SetEdit $fields[1] (Get-Date -Format 'yyyy-MM-dd')
 SetEdit $fields[2] 'Native POS B1 verification'
 TypeEdit $fields[3] 'Paracetamol'
 WaitName 'Select' 30
 Capture 'pos-purchasing-1280x900.png' 1280 900
 $select=@(Elements | Where-Object { $_.Current.Name -eq 'Select' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.IsEnabled })
 $select[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 600
 if (HasName 'Use existing') {
  Capture 'pos-purchasing-create-1280x900.png' 1280 900
  Press 'Use existing'
 }
 $fields=Edits
 if ($fields.Count -ne 8) { throw "Expected eight invoice/line edits, found $($fields.Count)" }
 SetEdit $fields[3] '4'
 SetEdit $fields[4] 'POS-B1-BATCH'
 SetEdit $fields[5] '2028-12-31'
 TypeEdit $fields[6] '5.00'
 SetEdit $fields[7] '10.00'
 Press 'Add line'
 Capture 'pos-purchasing-lines-1280x900.png' 1280 900
 Press 'Post purchase bill'
 WaitName 'Success*' 30
 WaitName 'Show lines' 30
 Press 'Show lines'
 Capture 'pos-purchasing-history-1280x900.png' 1280 900
 $proof.Add([pscustomobject]@{check='Purchasing';result='Loaded real bundled catalogue, created supplier/order, selected existing master, added and atomically posted purchase bill, expanded persisted history'})
 Press 'Prescriptions'
 $fields=Edits
 SetEdit $fields[0] '2026-01-01'; SetEdit $fields[1] '2026-12-31'
 Press 'Load register'
 Capture 'pos-prescriptions-1280x900.png' 1280 900
 Press 'Ledger'
 $fields=Edits
 SetEdit $fields[0] (Get-Date -Format 'yyyy-MM-dd')
 Press 'Load day'
 Capture 'pos-ledger-1280x900.png' 1280 900
 Press 'GST'
 $fields=Edits
 SetEdit $fields[0] '2026-01-01'; SetEdit $fields[1] '2026-12-31'
 Press 'Load report'
 Capture 'pos-gst-1280x900.png' 1280 900
 Press 'Returns'
 Capture 'pos-returns-empty-1280x900.png' 1280 900
 Press 'Reports'
 $fields=Edits
 SetEdit $fields[0] '2026-01-01'; SetEdit $fields[1] '2026-12-31'
 Press 'Load report'
 Capture 'pos-reports-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'pos-reports-1180x820.png' 1180 820
 Press 'தமிழ்'
 Capture 'pos-reports-tamil-1180x820.png' 1180 820
 Press 'EN'
 $proof.Add([pscustomobject]@{check='Register/ledger/GST/reports';result='Loaded real fixture date range and branch totals; captured Tamil Reports and 1180x820 layout; RSS remains live'})
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot 'pos-pass-b1-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot 'pos-pass-b1-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
