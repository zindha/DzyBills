param([string]$Fixture=('D:\DzyBills-temp\dashboard-print-'+[guid]::NewGuid().ToString('N')), [switch]$ExerciseOutput)
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Reuse only the existing isolated HWND, native input, resize and edit helpers.
$source=Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
$exitCode=0
$ownedNotepads=New-Object 'System.Collections.Generic.HashSet[int]'
function WindowElement { return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle) }
function NamedElement([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 return (WindowElement).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function Elements {
 $text=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Text)
 $button=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Button)
 return (WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,(New-Object System.Windows.Automation.OrCondition($text,$button)))
}
function Edits {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Edit)
 return @((WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition))
}
function Press([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Button)
 $buttons=(WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
 $button=@($buttons | Where-Object { $_.Current.Name -eq $name -and $_.Current.IsEnabled })
 if ($button.Count -ne 1) { throw "Expected one enabled '$name', found $($button.Count)" }
 $button[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 400
 $app.Refresh()
 if ($app.HasExited) { throw "Desktop exited after '$name': $($stderr.GetAwaiter().GetResult())" }
}
function PreviewText {
 return @((Elements) | Where-Object { $_.Current.Name.Contains('NOT A SALE') -and $_.Current.Name.Contains('TOTAL') } | ForEach-Object { $_.Current.Name }) -join "`n"
}
function Toggle([string]$name) {
 $element=NamedElement $name
 if (-not $element) { throw "Missing checkbox $name" }
 $element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
 Start-Sleep -Milliseconds 200
}
function AssertHorizontalBounds([string]$page,[int]$width) {
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $bounds=New-Object 'System.Collections.Generic.List[object]'
 foreach ($element in (Elements)) {
  $b=$element.Current.BoundingRectangle
  if ($b.Width -gt 0 -and $b.Height -gt 0 -and ($b.Left -lt $origin.X-1 -or $b.Right -gt $origin.X+$width+1)) { throw "Horizontal clipping on $page at width ${width}: $($element.Current.Name) $b" }
  $bounds.Add([pscustomobject]@{name=$element.Current.Name;x=[math]::Round($b.Left-$origin.X,2);y=[math]::Round($b.Top-$origin.Y,2);width=$b.Width;height=$b.Height})
 }
 $bounds | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot "$page-$width-bounds.json")
 $proof.Add([pscustomobject]@{check="Horizontal bounds $page / $width";result='All text and buttons within verified client width'})
}
function Capture([string]$name,[int]$width,[int]$height) {
 $app.Refresh()
 $title=New-Object System.Text.StringBuilder 512
 [PosNative]::GetWindowText($app.MainWindowHandle,$title,$title.Capacity) | Out-Null
 if ($app.ProcessName -ne 'dzybills-desktop' -or -not $title.ToString().StartsWith('DzyBills') -or (WindowElement).Current.ProcessId -ne $app.Id) { throw 'HWND identity mismatch' }
 $client=New-Object PosNative+Rect
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 if ($client.Right -ne $width -or $client.Bottom -ne $height) { throw "Unexpected client size $($client.Right)x$($client.Bottom)" }
 $image=New-Object System.Drawing.Bitmap($width,$height)
 $graphics=[System.Drawing.Graphics]::FromImage($image)
 $dc=$graphics.GetHdc()
 try { if (-not [PosNative]::PrintWindow($app.MainWindowHandle,$dc,3)) { throw 'PrintWindow failed' } }
 finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
 try { $image.Save((Join-Path $PSScriptRoot $name),[System.Drawing.Imaging.ImageFormat]::Png) }
 finally { $image.Dispose() }
 $proof.Add([pscustomobject]@{file=$name;pid=$app.Id;hwnd=$app.MainWindowHandle.ToInt64();window=$title.ToString();width=$width;height=$height;capture='Client-only PrintWindow; verified process/HWND; no full tree dump or Bitmap.Clone'})
}
function CloseReceiptEditors {
 foreach ($editorId in $ownedNotepads) {
  $editor=Get-Process -Id $editorId -ErrorAction SilentlyContinue
  if ($editor -and -not $editor.HasExited) {
   $editor.CloseMainWindow() | Out-Null
   if (-not $editor.WaitForExit(5000)) { $editor.Kill(); $editor.WaitForExit() }
  }
 }
}
function RecordReceiptEditors {
 Start-Sleep -Milliseconds 700
 foreach ($editor in @(Get-Process -Name Notepad -ErrorAction SilentlyContinue)) {
  $ownedNotepads.Add($editor.Id) | Out-Null
 }
}
function SaveGeneralBill {
 Press 'Billing'
 $fields=Edits
 SetEdit $fields[0] 'Sample receipt patient'
 SetEdit $fields[2] 'Sample receipt prescriber'
 SetEdit $fields[6] '890000000001'
 SetEdit $fields[7] '1'
 Press 'Add · Enter'
 Press 'Save · F8'
}
function StartFixtureDesktop {
 $script:app=[System.Diagnostics.Process]::Start($info)
 $script:stderr=$app.StandardError.ReadToEndAsync()
 Start-Sleep -Seconds 3
 $app.Refresh()
 if ($app.HasExited) { throw "Desktop exited: $($stderr.GetAwaiter().GetResult())" }
 Resize 1280 900
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2
}
try {
 if (Test-Path $database) { throw 'Use a fresh isolated fixture directory.' }
 & 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
 if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }
 $proof.Add([pscustomobject]@{binary=$binary;sha256=(Get-FileHash $binary -Algorithm SHA256).Hash;fixture=$Fixture;data='Fresh synthetic SQLite fixture; no production data, LAN listener or firewall changes'})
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
 Start-Sleep -Seconds 2
 foreach ($name in @('Top medicines','Stock & expiry','TN compliance','Payments','Out of stock · medicines','Near expiry · units ≤30d','Expired · units','Stock at cost','Stock at MRP')) {
  if (-not (NamedElement $name)) { throw "Home missing $name" }
 }
 foreach ($value in @('₹20.00','₹2.14','₹1490.00','₹2980.00','298','Amoxicillin 250 mg')) {
  if (-not (NamedElement $value)) { throw "Home did not render known fixture value $value" }
 }
 $proof.Add([pscustomobject]@{check='Real dashboard fixture values';result='2-unit / 20.00 sale; GST 2.14; stock 298 units, cost 1490.00, MRP 2980.00; actual top medicine rendered'})
 AssertHorizontalBounds 'dashboard-home' 1280
 Capture 'dashboard-home-1280x900.png' 1280 900
 Resize 1180 820
 AssertHorizontalBounds 'dashboard-home' 1180
 Capture 'dashboard-home-1180x820.png' 1180 820
 Press 'Print settings'
 Start-Sleep -Milliseconds 500
 $wide42=PreviewText
 if (-not $wide42.Contains('Sample patient') -or -not $wide42.Contains('Sample prescriber')) { throw 'Labelled sample preview missing' }
 Press '32'
 $narrow=PreviewText
 Press '58'
 $wide=PreviewText
 if ($narrow -eq $wide -or $wide -eq '' -or $narrow -eq '') { throw 'Width did not reflow actual preview' }
 if (@($narrow -split "`n" | Where-Object { $_.Length -gt 32 }).Count -gt 0) { throw '32-character preview exceeds requested width' }
 AssertHorizontalBounds 'print-settings-58' 1180
 Capture 'print-settings-58-1180x820.png' 1180 820
 $proof.Add([pscustomobject]@{check='Live width preview';result='32/42/58 produce actual renderer output; 32 stays within width';narrowLines=($narrow -split "`n").Count;wideLines=($wide -split "`n").Count})
 foreach ($toggle in @('GSTIN','Doctor','Patient','Batch / expiry','GST breakup')) { Toggle $toggle }
 $hidden=PreviewText
 foreach ($label in @('Customer','Doctor','Batch','GSTIN','CGST','SGST')) { if ($hidden.Contains($label)) { throw "Visibility switch retained $label" } }
 foreach ($toggle in @('GSTIN','Doctor','Patient','Batch / expiry','GST breakup')) { Toggle $toggle }
 $proof.Add([pscustomobject]@{check='Live visibility preview';result='All five visibility switches remove and restore actual rendered sections'})
 $fields=Edits
 if ($fields.Count -ne 5) { throw "Expected five print settings editors, found $($fields.Count)" }
 SetEdit $fields[4] '4'
 Press 'Save settings'
 if (-not @((Elements) | Where-Object { $_.Current.Name -like 'Error*copies*' -or $_.Current.Name -like 'Error*Copies*' }).Count) { throw 'Invalid copies were not rejected' }
 SetEdit $fields[4] '2'
 SetEdit $fields[0] 'Sample Counter Pharmacy'
 SetEdit $fields[3] 'Sample receipt terms. Please retain this sample for demonstration only.'
 Press '42'
 Press 'Save settings'
 if (-not (NamedElement 'Success · print settings saved on this computer.')) { throw 'Save success missing' }
 Press 'Reload'
 if ((EditValue ((Edits)[0])) -ne 'Sample Counter Pharmacy' -or (EditValue ((Edits)[4])) -ne '2') { throw 'Reload lost saved form settings' }
 $proof.Add([pscustomobject]@{check='Settings validation and persistence';result='4 copies rejected; 2 copies, identity and terms saved; Reload restores saved settings'})
 Resize 1280 900
 AssertHorizontalBounds 'print-settings' 1280
 Capture 'print-settings-1280x900.png' 1280 900
 Resize 1180 820
 Press '32'
 AssertHorizontalBounds 'print-settings' 1180
 Capture 'print-settings-1180x820.png' 1180 820
 & python.exe -c "import sqlite3,json,sys; db=sqlite3.connect(sys.argv[1]); s=json.loads(db.execute('SELECT value FROM app_settings WHERE setting_key = ?',('print_settings',)).fetchone()[0]); assert s['paper_width_chars']==42 and s['copies']==2 and s['pharmacy_name']=='Sample Counter Pharmacy',s; print('Persisted print settings:',s); db.close()" $database
 if ($LASTEXITCODE -ne 0) { throw 'Persisted settings did not match successful save' }
 if ($ExerciseOutput) {
  if (@(Get-Process -Name Notepad -ErrorAction SilentlyContinue).Count -gt 0) { throw 'Output exercise requires no existing Notepad process so editor cleanup stays isolated.' }
  SaveGeneralBill
  if (Test-Path (Join-Path $Fixture 'DzyBills\receipts')) { throw 'Auto-print off unexpectedly generated a receipt' }
  Press 'Print settings'
  foreach ($toggle in @('GSTIN','Doctor','Patient','Batch / expiry','GST breakup','Auto-print · open receipt after Save bill')) { Toggle $toggle }
  Press '32'
  Press 'Save settings'
  SaveGeneralBill
  RecordReceiptEditors
  $receipts=@(Get-ChildItem (Join-Path $Fixture 'DzyBills\receipts') -Filter '*.txt')
  if ($receipts.Count -ne 1) { throw "Expected one text receipt, found $($receipts.Count)" }
  $receipt=Get-Content -Raw -Encoding UTF8 $receipts[0].FullName
  if (-not $receipt.Contains('Sample Counter Pharmacy') -or -not $receipt.Contains('Sample receipt terms.')) { throw 'Actual receipt lost configured identity or footer' }
  foreach ($label in @('Customer','Doctor','Batch','GSTIN','CGST','SGST')) { if ($receipt.Contains($label)) { throw "Actual text receipt retained hidden $label" } }
  if (@($receipt -split "`n" | Where-Object { $_.TrimEnd("`r").Length -gt 32 }).Count -gt 0) { throw 'Actual receipt exceeds 32-character width' }
  if (-not @((Elements) | Where-Object { $_.Current.Name.Contains('2 copies requested') -and $_.Current.Name.Contains('No printer job submitted') }).Count) { throw 'Output status did not explain requested copies and printer limit' }
  if ($ownedNotepads.Count -eq 0) { throw 'Auto-print did not open a text editor' }
  $receipt | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'dashboard-print-receipt-32.txt')
  CloseReceiptEditors
  Press 'Print last bill'
  RecordReceiptEditors
  if (@(Get-ChildItem (Join-Path $Fixture 'DzyBills\receipts') -Filter '*.txt').Count -ne 1) { throw 'Manual reprint duplicated receipt files' }
  CloseReceiptEditors
  $proof.Add([pscustomobject]@{check='Actual receipt output';result='Auto-print off creates no file; auto-print on opens one configured 32-column text receipt; identity/footer and five hidden sections verified; requested 2 copies stated explicitly; manual last-bill output reopens that one file; owned editors closed'})
 }
 # Reuse only this disposable fixture user to exercise the permission boundary.
 $app.CloseMainWindow() | Out-Null
 if (-not $app.WaitForExit(15000)) { $app.Kill(); $app.WaitForExit(); throw 'Owner fixture desktop did not exit normally' }
 $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'dashboard-print-owner-stderr.txt')
 & python.exe -c "import sqlite3,sys; d=sqlite3.connect(sys.argv[1]); uid=d.execute('SELECT id FROM users WHERE username=?',('ui-check',)).fetchone()[0]; rid=d.execute('SELECT id FROM roles WHERE code=?',('CASHIER',)).fetchone()[0]; d.execute('DELETE FROM user_roles WHERE user_id=?',(uid,)); d.execute('INSERT INTO user_roles(user_id,role_id,assigned_at) VALUES(?,?,0)',(uid,rid)); d.commit(); d.close()" $database
 if ($LASTEXITCODE -ne 0) { throw 'Could not prepare isolated Cashier role' }
 StartFixtureDesktop
 Press 'Print settings'
 $save=NamedElement 'Save settings'
 if (-not $save -or $save.Current.IsEnabled) { throw 'Cashier should read settings with Save disabled' }
 if (-not (NamedElement 'Read only · an administrator can save changes.')) { throw 'Read-only role message missing' }
 if (@(Edits | Where-Object { $_.Current.IsEnabled }).Count -gt 0) { throw 'Read-only settings retained enabled editors' }
 if (-not (PreviewText).Contains('NOT A SALE')) { throw 'Read-only user cannot read the sample preview' }
 $proof.Add([pscustomobject]@{check='Read-only Reports role';result='Cashier can load Print settings and sample preview; Save and all editors disabled'})
 $app.CloseMainWindow() | Out-Null
 if (-not $app.WaitForExit(15000)) { $app.Kill(); $app.WaitForExit(); throw 'Cashier fixture desktop did not exit normally' }
 $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'dashboard-print-cashier-stderr.txt')
 & python.exe -c "import sqlite3,sys; d=sqlite3.connect(sys.argv[1]); uid=d.execute('SELECT id FROM users WHERE username=?',('ui-check',)).fetchone()[0]; rid=d.execute('SELECT id FROM roles WHERE code=?',('AUDITOR',)).fetchone()[0]; d.execute('DELETE FROM user_roles WHERE user_id=?',(uid,)); d.execute('INSERT INTO user_roles(user_id,role_id,assigned_at) VALUES(?,?,0)',(uid,rid)); d.commit(); d.close()" $database
 if ($LASTEXITCODE -ne 0) { throw 'Could not prepare isolated Auditor role' }
 StartFixtureDesktop
 if (NamedElement 'Print settings') { throw 'A user without Reports permission received Print settings navigation' }
 Press 'Home'
 if (-not (NamedElement 'Sales and stock point-outs require Reports permission.')) { throw 'Home missing Reports permission message' }
 if (NamedElement 'Payments') { throw 'Reports-restricted payment totals leaked to Auditor Home' }
 $proof.Add([pscustomobject]@{check='No Reports role';result='Auditor has no Print settings nav; Home explicitly withholds sales/stock/payment point-outs'})
} catch {
 $exitCode=1
 $proof.Add([pscustomobject]@{error=$_.ToString()})
 Write-Output $_.ToString()
 if ($app -and -not $app.HasExited) {
  try { $client=New-Object PosNative+Rect; [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null; Capture 'dashboard-print-failure.png' $client.Right $client.Bottom } catch { Write-Output "Failure capture: $_" }
 }
} finally {
 CloseReceiptEditors
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(15000)) { $app.Kill(); $app.WaitForExit(); $proof.Add([pscustomobject]@{cleanup='Capture desktop needed forced closure'}) }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'dashboard-print-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'dashboard-print-capture-proof.json')
}
exit $exitCode
