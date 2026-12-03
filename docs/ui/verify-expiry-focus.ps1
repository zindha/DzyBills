param([string]$Fixture = 'D:\DzyBills-temp\expiry-entry-fixture')
$ErrorActionPreference = 'Stop'
$CaptureRoot = $PSScriptRoot
$source = Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap = (($source -split '(?m)^try \{', 2)[0] -replace '^param\([^\r\n]*\)\r?\n', '').Replace('$PSScriptRoot', '$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$binary = 'D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database = Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (Test-Path $database) { throw 'Use a fresh isolated expiry fixture; existing databases are never overwritten.' }
& 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }

function HasName([string]$name) { return @(Elements | Where-Object { $_.Current.Name -like $name }).Count -gt 0 }
function WaitName([string]$name, [int]$seconds = 30) {
    $until = (Get-Date).AddSeconds($seconds)
    while (-not (HasName $name)) {
        $app.Refresh()
        if ($app.HasExited) { throw 'Desktop exited while waiting for expiry verification' }
        if ((Get-Date) -gt $until) { throw "Timed out waiting for '$name'" }
        Start-Sleep -Milliseconds 250
    }
}
function TypeEdit($element, [string]$text) {
    ClickEdit $element
    [System.Windows.Forms.SendKeys]::SendWait('^a')
    [System.Windows.Forms.SendKeys]::SendWait($text)
    Start-Sleep -Milliseconds 150
}
function AssertFocus($element, [string]$label, [string]$action = 'Enter') {
    Start-Sleep -Milliseconds 150
    if (-not $element.Current.HasKeyboardFocus) {
        $actual = [System.Windows.Automation.AutomationElement]::FocusedElement
        $actualValue = if ($actual.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit) { EditValue $actual } else { $actual.Current.Name }
        throw "Expected focus on $label at $($element.Current.BoundingRectangle); found '$actualValue' ($($actual.Current.ControlType.ProgrammaticName)) at $($actual.Current.BoundingRectangle)"
    }
    $proof.Add([pscustomobject]@{ focus = $label; result = "HasKeyboardFocus after $action" })
}
function EnterNext($element, [string]$label) {
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    AssertFocus $element $label
}
function EnterToControl([System.Windows.Automation.ControlType]$type, [string]$label) {
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 150
    $actual = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($actual.Current.ControlType -ne $type -or -not $actual.Current.HasKeyboardFocus) {
        throw "Expected $label after Enter; found '$($actual.Current.Name)' ($($actual.Current.ControlType.ProgrammaticName))"
    }
    $proof.Add([pscustomobject]@{ focus = $label; result = 'HasKeyboardFocus after Enter' })
    return $actual
}
function ScrollPage([int]$wheelDelta) {
    [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    [PosNative]::SetCursorPos(700, 780) | Out-Null
    [PosNative]::mouse_event(0x0800, 0, 0, $wheelDelta, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
}
function ScrollToName([string]$name) {
    for ($attempt = 0; $attempt -lt 12 -and -not (HasName $name); $attempt++) { ScrollPage (-480) }
    if (-not (HasName $name)) { throw "Could not reach '$name' using the shell scroller" }
}
function EnabledButton([string]$name) {
    $buttons = @(Elements | Where-Object { $_.Current.Name -eq $name -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.IsEnabled } | Sort-Object { $_.Current.BoundingRectangle.Top })
    if ($buttons.Count -eq 0) { throw "No enabled button '$name'" }
    return $buttons[-1]
}
function ReadBatch([string]$batch) {
    $result = @'
import json, sqlite3, sys
with sqlite3.connect('file:' + sys.argv[1] + '?mode=ro', uri=True) as c:
    rows = c.execute('select expiry_date, units_on_hand from batches where batch_number=?', (sys.argv[2],)).fetchall()
    print(json.dumps({'count': len(rows), 'expiry': rows[0][0] if rows else None, 'units': rows[0][1] if rows else None}))
'@ | & python - $database $batch
    if ($LASTEXITCODE -ne 0) { throw 'Could not inspect isolated receipt batch' }
    return ($result | ConvertFrom-Json)
}
function ReadMedicineCount([string]$name) {
    $result = @'
import sqlite3, sys
with sqlite3.connect('file:' + sys.argv[1] + '?mode=ro', uri=True) as c:
    print(c.execute('SELECT COUNT(*) FROM medicines WHERE name=?', (sys.argv[2],)).fetchone()[0])
'@ | & python - $database $name
    if ($LASTEXITCODE -ne 0) { throw 'Could not inspect isolated medicine count' }
    return [int]$result
}
try {
    $proof.Add([pscustomobject]@{ binary = $binary; sha256 = (Get-FileHash $binary).Hash; fixture = $Fixture; data = 'Synthetic isolated fixture; no LAN or firewall changes' })
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $binary
    $info.UseShellExecute = $false
    $info.RedirectStandardError = $true
    $info.EnvironmentVariables['LOCALAPPDATA'] = $Fixture
    $app = [System.Diagnostics.Process]::Start($info)
    $stderr = $app.StandardError.ReadToEndAsync()
    Start-Sleep -Seconds 3
    Resize 1280 900
    $fields = Edits
    SetEdit $fields[0] 'ui-check'
    SetEdit $fields[1] 'local-smoke-only'
    Press 'Sign in'
    WaitName 'Inventory'
    Press 'Inventory'
    $fields = Edits
    if ($fields.Count -ne 10) { throw "Expected ten inventory edits, found $($fields.Count)" }
    SetEdit $fields[2] '3'
    SetEdit $fields[3] 'EXP-KEYS-27'
    SetEdit $fields[4] '02/27'
    SetEdit $fields[5] '5.00'
    SetEdit $fields[6] '10.00'
    ClickEdit $fields[2]
    EnterNext $fields[3] 'Receipt batch'
    EnterNext $fields[4] 'Receipt Expiry (MM/YY)'
    EnterNext $fields[5] 'Receipt cost'
    EnterNext $fields[6] 'Receipt MRP'
    EnterNext (EnabledButton 'Receive stock') 'Receive stock button'
    if ((ReadBatch 'EXP-KEYS-27').count -ne 0) { throw 'Final receipt field silently received stock' }
    Capture 'expiry-receipt-1280x900.png' 1280 900
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    WaitName '*Received 3 units*'
    $batch = ReadBatch 'EXP-KEYS-27'
    if ($batch.count -ne 1 -or $batch.expiry -ne '2027-02-28' -or $batch.units -ne 3) { throw "Unexpected stored expiry receipt: $($batch | ConvertTo-Json -Compress)" }
    if (-not (HasName '02/27')) { throw 'Inventory did not display the new expiry as MM/YY' }
    $proof.Add([pscustomobject]@{ check = 'Stock receipt'; expiryInput = '02/27'; storedExpiry = '2027-02-28'; units = 3; finalField = 'Focused Receive without posting; second Enter received' })

    Press 'New medicine'
    $fields = Edits
    if ($fields.Count -ne 13) { throw "Expected thirteen inventory/create edits, found $($fields.Count)" }
    ClickEdit $fields[2]
    foreach ($index in 3..12) { EnterNext $fields[$index] "New medicine text field $index" }
    EnterNext (EnabledButton 'Save medicine') 'Save medicine button'
    Press 'Close form'

    Press 'Purchasing'
    Press 'Purchase orders & suppliers'
    $fields = Edits
    SetEdit $fields[0] 'Expiry verification supplier'
    Press 'Add supplier'
    $fields = Edits
    SetEdit $fields[3] '2'
    SetEdit $fields[4] '5.00'
    ClickEdit $fields[3]
    EnterNext $fields[4] 'PO unit cost'
    EnterNext (EnabledButton 'Add line') 'PO Add line button'
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 250
    if (HasName 'No lines yet.') { throw 'PO Add line did not add a line to the draft.' }
    $proof.Add([pscustomobject]@{ check = 'Purchase order line'; result = 'Enter on the focused Add line button added a visible draft line' })
    Press 'Purchase bill'
    WaitName 'Catalogue ready*' 300
    $choices = @(Elements | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ComboBox })
    if ($choices.Count -ne 1) { throw "Expected one purchase supplier choice, found $($choices.Count)" }
    # Slint 1.9.2's UIA popup-close path can reference a removed focus node.
    # The native closed-combo wheel handler selects the first item directly.
    $choiceBounds = $choices[0].Current.BoundingRectangle
    [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    [PosNative]::SetCursorPos([int]($choiceBounds.Left + $choiceBounds.Width / 2), [int]($choiceBounds.Top + $choiceBounds.Height / 2)) | Out-Null
    Start-Sleep -Milliseconds 150
    [PosNative]::mouse_event(0x0800, 0, 0, -120, [UIntPtr]::Zero)
    WaitName 'Expiry verification supplier'
    $proof.Add([pscustomobject]@{ check = 'Purchase supplier'; result = 'Explicitly selected the isolated supplier through the native closed-combo wheel handler' })
    $fields = Edits
    $invoiceNumber = 'EXP-ENTRY-' + (Get-Date -Format 'yyyyMMddHHmmss')
    SetEdit $fields[0] $invoiceNumber
    SetEdit $fields[1] (Get-Date -Format 'yyyy-MM-dd')
    TypeEdit $fields[3] 'Paracetamol'
    WaitName 'Select'
    ClickEdit $fields[3]
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    WaitName 'Use existing'
    if (-not (HasName 'Create medicine*')) { throw 'Catalogue selection did not open the medicine confirmation form' }
    $fields = Edits
    Capture 'expiry-purchase-create-debug-1280x900.png' 1280 900
    if ($fields.Count -lt 9) { throw "Expected the visible invoice and medicine edits, found $($fields.Count)" }
    $createdMedicineName = EditValue $fields[3]
    $medicineCountBefore = ReadMedicineCount $createdMedicineName
    SetEdit $fields[6] 'Tablet'
    $fields[3].SetFocus()
    AssertFocus $fields[3] 'Purchase medicine name before Enter chain' 'UI Automation SetFocus'
    foreach ($index in 4..8) { EnterNext $fields[$index] "Purchase medicine field $index" }
    $hsnTopBeforeScroll = $fields[8].Current.BoundingRectangle.Top
    ScrollPage (-720)
    $units = EnterToControl ([System.Windows.Automation.ControlType]::Edit) 'Purchase units per strip'
    if ($units.Current.BoundingRectangle.Top -ge $hsnTopBeforeScroll) { throw 'The shell did not scroll the medicine conversion fields into view' }
    $proof.Add([pscustomobject]@{ check = 'Shell scroll to medicine conversion'; hsnTopBefore = $hsnTopBeforeScroll; unitsTopAfter = $units.Current.BoundingRectangle.Top; result = 'Wheel scrolled the shell; Enter continued from HSN to the now-visible units field' })
    SetEdit $units '10'
    $strips = EnterToControl ([System.Windows.Automation.ControlType]::Edit) 'Purchase strips per box'
    SetEdit $strips '1'
    $confirmControl = EnterToControl ([System.Windows.Automation.ControlType]::CheckBox) 'Purchase medicine classification confirmation'
    [System.Windows.Forms.SendKeys]::SendWait(' ')
    $confirm = @(Elements | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::CheckBox -and $_.Current.Name -like 'I confirm GST*' })
    if ($confirm.Count -ne 1) { throw 'Expected one medicine classification confirmation checkbox' }
    if ($confirm[0].GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -ne [System.Windows.Automation.ToggleState]::On) { throw 'Space did not explicitly confirm medicine classification' }
    Capture 'expiry-purchase-create-1280x900.png' 1280 900
    Press 'Confirm & create medicine'
    ScrollPage 1200
    WaitName 'Add line' 30
    $fields = Edits
    if ($fields.Count -ne 8) { throw "Expected eight invoice/line edits, found $($fields.Count)" }
    AssertFocus $fields[3] 'Purchase quantity after medicine selection'
    $medicineCountAfter = ReadMedicineCount $createdMedicineName
    if ($medicineCountAfter -ne ($medicineCountBefore + 1)) { throw "Medicine creation did not insert exactly one master: $medicineCountBefore -> $medicineCountAfter" }
    $proof.Add([pscustomobject]@{ check = 'Purchase medicine creation'; medicine = $createdMedicineName; before = $medicineCountBefore; after = $medicineCountAfter; result = 'Explicit classification confirmation created exactly one medicine on the isolated fixture' })
    SetEdit $fields[3] '4'
    SetEdit $fields[4] 'EXP-PURCHASE-27'
    SetEdit $fields[5] '04/27'
    SetEdit $fields[6] '5.00'
    SetEdit $fields[7] '10.00'
    ClickEdit $fields[3]
    EnterNext $fields[4] 'Purchase batch'
    EnterNext $fields[5] 'Purchase Expiry (MM/YY)'
    EnterNext $fields[6] 'Purchase cost'
    EnterNext $fields[7] 'Purchase MRP'
    EnterNext (EnabledButton 'Add line') 'Purchase Add line button'
    Capture 'expiry-purchase-line-1280x900.png' 1280 900
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 350
    $fields = Edits
    if ($fields.Count -ne 4) { throw 'Purchase line was not added' }
    AssertFocus $fields[3] 'Medicine search after Add line'
    if (-not (HasName '*expiry 04/27*')) { throw 'Purchase line did not display MM/YY expiry' }
    if ((ReadBatch 'EXP-PURCHASE-27').count -ne 0) { throw 'Add line posted the purchase bill' }
    Capture 'expiry-purchase-added-1280x900.png' 1280 900
    $proof.Add([pscustomobject]@{ check = 'Purchase entry'; result = 'Search Enter selected first result; quantity through Add line focus verified; adding restored search and did not post stock' })
    if ((ReadBatch 'EXP-PURCHASE-27').count -ne 0) { throw 'Purchase line posted stock before the bill was posted' }
    ScrollToName 'Post purchase bill'
    Press 'Post purchase bill'
    WaitName '*Purchase bill posted*' 60
    $postedBatch = ReadBatch 'EXP-PURCHASE-27'
    if ($postedBatch.count -ne 1 -or $postedBatch.expiry -ne '2027-04-30' -or $postedBatch.units -ne 4) { throw "Unexpected posted purchase receipt: $($postedBatch | ConvertTo-Json -Compress)" }
    ScrollToName 'Show lines'
    WaitName 'Show lines' 30
    Press 'Show lines'
    Capture 'expiry-purchase-history-1280x900.png' 1280 900
    $proof.Add([pscustomobject]@{ check = 'Purchase bill'; result = 'Posted the confirmed medicine line; isolated SQLite batch shows 4 units and 2027-04-30 expiry' })
    $purchaseState = @'
import json, sqlite3, sys
with sqlite3.connect('file:' + sys.argv[1] + '?mode=ro', uri=True) as c:
    c.row_factory = sqlite3.Row
    rows = c.execute('''SELECT p.invoice_number, p.total_paise, m.name, l.units, l.batch_number,
        l.expiry_date, l.unit_cost_paise, l.mrp_paise, l.line_total_paise
        FROM purchase_bills p JOIN purchase_bill_lines l ON l.purchase_bill_id=p.id
        JOIN medicines m ON m.id=l.medicine_id WHERE p.invoice_number=?''', (sys.argv[2],)).fetchall()
    print(json.dumps([dict(row) for row in rows]))
'@ | & python - $database $invoiceNumber
    if ($LASTEXITCODE -ne 0) { throw 'Could not inspect posted purchase bill' }
    $postedLines = @($purchaseState | ConvertFrom-Json)
    if ($postedLines.Count -ne 1 -or $postedLines[0].name -ne $createdMedicineName -or $postedLines[0].units -ne 4 -or $postedLines[0].expiry_date -ne '2027-04-30' -or $postedLines[0].total_paise -ne 2000 -or $postedLines[0].line_total_paise -ne 2000 -or $postedLines[0].unit_cost_paise -ne 500 -or $postedLines[0].mrp_paise -ne 1000) { throw "Unexpected posted bill/medicine state: $purchaseState" }
    $proof.Add([pscustomobject]@{ check = 'Posted SQLite purchase bill and created medicine'; rows = $postedLines; mode = 'Read-only query of isolated fixture' })

    Press 'Billing'
    $fields = Edits
    TypeEdit $fields[6] '890000000001'
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 250
    $fields = Edits
    AssertFocus $fields[6] 'Billing barcode after adding scan'
    if ((EditValue $fields[6]) -ne '') { throw 'Billing did not clear the accepted barcode' }
    if (-not (HasName 'Paracetamol 500 mg')) { throw 'Billing Enter did not add the scanned medicine' }
    $proof.Add([pscustomobject]@{ check = 'Billing'; result = 'Barcode Enter added item, cleared the scan and restored barcode focus' })
} catch {
    $proof.Add([pscustomobject]@{ error = $_.Exception.Message; stack = $_.ScriptStackTrace })
    if ($app -and -not $app.HasExited) { Capture 'expiry-focus-failure-1280x900.png' 1280 900 }
    throw
} finally {
    if ($app -and -not $app.HasExited) {
        $app.CloseMainWindow() | Out-Null
        if (-not $app.WaitForExit(30000)) {
            $app.Kill()
            $app.WaitForExit()
            $proof.Add([pscustomobject]@{ closure = 'Forced after 30-second graceful-close timeout' })
            Write-Warning 'Verification process needed forced closure; see the recorded failure and desktop stderr.'
        }
    }
    if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot 'expiry-focus-desktop-stderr.txt') }
    $proof | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot 'expiry-focus-proof.json')
}
$proof | ConvertTo-Json -Depth 6
