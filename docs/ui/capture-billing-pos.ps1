param([string]$Fixture=('D:\DzyBills-temp\billing-pos-'+[guid]::NewGuid().ToString('N')), [switch]$Baseline, [switch]$DebugStack)
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Load only the existing HWND-verified PrintWindow/UI Automation helpers.
$source=Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class BillingInputNative {
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point point);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window,uint message,IntPtr wParam,IntPtr lParam);
}
'@
$binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (Test-Path $database) { throw 'Use a fresh isolated fixture directory.' }
& 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }
if (-not $Baseline) {
 # This new fixture's Schedule X master intentionally has no barcode: name
 # selection must reach the stable medicine-ID cart path.
 & python.exe -c "import sqlite3,sys; db=sqlite3.connect(sys.argv[1]); db.execute('DELETE FROM medicine_barcodes WHERE barcode = ?', ('890000000003',)); db.commit(); db.close()" $database
 if ($LASTEXITCODE -ne 0) { throw 'Could not prepare the isolated no-barcode fixture master' }
}
$prefix=if ($Baseline) { 'billing-baseline' } else { 'billing-pos' }
$dot=[char]0x00b7
# Filter in UIA rather than repeatedly cloning the entire descendant tree. Keep
# only the few editor references needed for the active Billing construction.
function WindowElement { return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle) }
function NamedElement([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 return (WindowElement).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function Elements {
 $text=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Text)
 $button=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Button)
 $condition=New-Object System.Windows.Automation.OrCondition($text,$button)
 return (WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function Edits {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Edit)
 return @((WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition))
}
function Press([string]$name) {
 $button=NamedElement $name
 if (-not $button -or -not $button.Current.IsEnabled) { throw "Missing enabled '$name'" }
 $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 350
 $app.Refresh()
 if ($app.HasExited) { throw "DzyBills exited after '$name': $($stderr.GetAwaiter().GetResult())" }
}
function HasName([string]$name) {
 if ($name.IndexOfAny([char[]]'*?[') -lt 0) { return $null -ne (NamedElement $name) }
 return @(Elements | Where-Object { $_.Current.Name -like $name }).Count -gt 0
}
function RowValues([string]$name) {
 $row=NamedElement ('Select '+$name)
 if (-not $row) { throw "Missing cart row: $name" }
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Text)
 return @($row.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition) | ForEach-Object { $_.Current.Name })
}
function ClickEdit($element) {
 $bounds=$element.Current.BoundingRectangle
 if ($bounds.Width -le 0 -or $bounds.Height -le 0) { throw "Cannot click stale or hidden '$($element.Current.Name)': $bounds" }
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $client=New-Object PosNative+Rect
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 Write-Output "Click '$($element.Current.Name)' bounds=$bounds; client=$($client.Right)x$($client.Bottom); origin=$($origin.X),$($origin.Y)"
 if ($bounds.Left -lt $origin.X -or $bounds.Top -lt $origin.Y -or $bounds.Right -gt $origin.X+$client.Right+1 -or $bounds.Bottom -gt $origin.Y+$client.Bottom+1) { throw 'Click target falls outside the current client' }
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 [PosNative]::SetCursorPos([int]($bounds.Left+$bounds.Width/2),[int]($bounds.Top+$bounds.Height/2)) | Out-Null
 Start-Sleep -Milliseconds 80
 [PosNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
 Start-Sleep -Milliseconds 80
 [PosNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
 Start-Sleep -Milliseconds 200
 $cursor=New-Object BillingInputNative+Point
 [BillingInputNative]::GetCursorPos([ref]$cursor) | Out-Null
 Write-Output "Pointer=$($cursor.X),$($cursor.Y); foreground=$([BillingInputNative]::GetForegroundWindow()); under-pointer=$([BillingInputNative]::WindowFromPoint($cursor)); expected=$($app.MainWindowHandle)"
}
function ClickClient($element) {
 $bounds=$element.Current.BoundingRectangle
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $x=[int]($bounds.Left+$bounds.Width/2-$origin.X)
 $y=[int]($bounds.Top+$bounds.Height/2-$origin.Y)
 $position=[IntPtr](($y -shl 16) -bor ($x -band 65535))
 [BillingInputNative]::PostMessage($app.MainWindowHandle,0x200,[IntPtr]::Zero,$position) | Out-Null
 [BillingInputNative]::PostMessage($app.MainWindowHandle,0x201,[IntPtr]1,$position) | Out-Null
 Start-Sleep -Milliseconds 80
 [BillingInputNative]::PostMessage($app.MainWindowHandle,0x202,[IntPtr]::Zero,$position) | Out-Null
 Start-Sleep -Milliseconds 200
}
function Capture([string]$name,[int]$width,[int]$height) {
 $app.Refresh()
 $title=New-Object System.Text.StringBuilder 512
 [PosNative]::GetWindowText($app.MainWindowHandle,$title,$title.Capacity) | Out-Null
 if ($app.ProcessName -ne 'dzybills-desktop' -or -not $title.ToString().StartsWith('DzyBills')) { throw "Wrong window: $title / $($app.ProcessName)" }
 if ((WindowElement).Current.ProcessId -ne $app.Id) { throw 'Window process ID mismatch' }
 $client=New-Object PosNative+Rect
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 if ($client.Right -ne $width -or $client.Bottom -ne $height) { throw "Capture client is $($client.Right)x$($client.Bottom), expected ${width}x${height}" }
 # PW_CLIENTONLY | PW_RENDERFULLCONTENT avoids Bitmap.Clone/crop allocations.
 $image=New-Object System.Drawing.Bitmap($width,$height)
 $graphics=[System.Drawing.Graphics]::FromImage($image)
 $dc=$graphics.GetHdc()
 try { if (-not [PosNative]::PrintWindow($app.MainWindowHandle,$dc,3)) { throw 'DzyBills PrintWindow failed' } }
 finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
 try { $image.Save((Join-Path $PSScriptRoot $name),[System.Drawing.Imaging.ImageFormat]::Png) }
 finally { $image.Dispose() }
 $proof.Add([pscustomobject]@{file=$name;process=$app.ProcessName;pid=$app.Id;window=$title.ToString();width=$width;height=$height;capture='PrintWindow client of verified DzyBills HWND; no tree dump or Bitmap.Clone'})
}
function WaitCheck([scriptblock]$check,[string]$message) {
 $deadline=(Get-Date).AddSeconds(8)
 do {
  if (& $check) { return }
  Start-Sleep -Milliseconds 100
  $app.Refresh()
  if ($app.HasExited) { throw "Desktop exited: $($stderr.GetAwaiter().GetResult())" }
 } while ((Get-Date) -lt $deadline)
 $values=@(Edits | ForEach-Object { EditValue $_ }) -join ' / '
 $errors=@(Elements | Where-Object { $_.Current.Name -like 'Error*' } | ForEach-Object { $_.Current.Name }) -join ' / '
 Write-Output "$message; edits=[$values]; errors=[$errors]"
 try {
  $client=New-Object PosNative+Rect
  [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
  Capture 'billing-pos-interaction-failure.png' $client.Right $client.Bottom
 } catch { Write-Output "Failure capture: $_" }
 throw "$message; edits=[$values]; errors=[$errors]"
}
function TypeEdit([int]$index,[string]$value) {
 # Re-quoting replaces the selected-line subtree; never reuse its old UIA node.
 $element=(Edits)[$index]
 $bounds=$element.Current.BoundingRectangle
 if ($bounds.Width -le 0 -or $bounds.Height -le 0) { throw "Editor $index has no current bounds" }
 ClickEdit $element
 WaitCheck { $element.Current.HasKeyboardFocus } 'Click did not focus editor'
 [System.Windows.Forms.SendKeys]::SendWait('^a')
 [System.Windows.Forms.SendKeys]::SendWait($value)
 Start-Sleep -Milliseconds 450
}
function AssertBillingBounds([int]$width,[int]$height) {
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $names=@('#','Medicine','Sch','Batch','Exp','Qty',('Pur '+[char]0x20b9),('Sale '+[char]0x20b9),('MRP '+[char]0x20b9),'Disc %',('Disc '+[char]0x20b9),('Amount '+[char]0x20b9),'Payment',"Save $dot F8",'Print last bill',"Hold $dot session",'Clear',"Save checks stock and Rx.`nPrint uses the last saved bill.")
 $elements=@(Elements)
 $boundsProof=New-Object 'System.Collections.Generic.List[object]'
 foreach ($name in $names) {
  $matching=@($elements | Where-Object { $_.Current.Name -eq $name })
  if ($matching.Count -eq 0) { throw "Missing billing column/control: $name" }
  foreach ($element in $matching) {
    $b=$element.Current.BoundingRectangle
    if ($b.Width -le 0 -or $b.Height -le 0) { throw "Column/control has no visible bounds at ${width}x${height}: $name" }
    if ($b.Width -gt 0 -and $b.Height -gt 0 -and ($b.Left -lt $origin.X -or $b.Top -lt $origin.Y -or $b.Right -gt ($origin.X+$width+1) -or $b.Bottom -gt ($origin.Y+$height+1))) { throw "Column/control clipped at ${width}x${height}: $name $b" }
    $boundsProof.Add([pscustomobject]@{name=$name;x=[math]::Round($b.Left-$origin.X,2);y=[math]::Round($b.Top-$origin.Y,2);width=$b.Width;height=$b.Height})
  }
 }
 $proof.Add([pscustomobject]@{check="Twelve columns and Payment at ${width}x${height}";result='Present, with bounds inside verified DzyBills client'})
 $boundsProof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot ("billing-pos-${width}x${height}-bounds.json"))
}
try {
 $proof.Add([pscustomobject]@{binary=$binary;sha256=(Get-FileHash $binary -Algorithm SHA256).Hash;fixture=$Fixture;data='Fresh synthetic fixture; no LAN or firewall changes'})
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
 Write-Output 'Stage: sign in'
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2
 if ($DebugStack) {
  $debugger=Start-Process python.exe -ArgumentList @('"C:\Users\ZK Tech\AppData\Local\Temp\opencode\billing-stack.py"',$app.Id) -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $PSScriptRoot 'billing-stacktrace.txt') -RedirectStandardError (Join-Path $PSScriptRoot 'billing-stacktrace-stderr.txt')
  $ready=Join-Path 'D:\DzyBills-temp' ('billing-debug-ready-'+$app.Id)
  for ($attempt=0; $attempt -lt 200 -and -not (Test-Path $ready) -and -not $debugger.HasExited; $attempt++) { Start-Sleep -Milliseconds 200 }
  if (-not (Test-Path $ready)) { throw 'Native debugger did not become ready' }
  Start-Sleep -Milliseconds 300
 }
 Write-Output 'Stage: open Billing'
 Press 'Billing'
 Start-Sleep -Milliseconds 500
 $app.Refresh()
 if ($app.HasExited) { throw "Billing exited: $($stderr.GetAwaiter().GetResult())" }
 Write-Output 'Stage: add three quote lines'
 foreach ($barcode in @('890000000001','Amoxicillin','890000000003')) {
  if ($Baseline -and $barcode -eq 'Amoxicillin') { $barcode='890000000002' }
  if (-not $Baseline -and $barcode -eq '890000000003') { $barcode='Schedule X' }
  $fields=Edits
  if ($fields.Count -lt 8) { throw "Billing editors did not load: found $($fields.Count)" }
  SetEdit $fields[6] $barcode
  SetEdit $fields[7] '2'
  Press "Add $dot Enter"
  Write-Output "Added $barcode"
 }
 if (-not $Baseline) {
  $fields=Edits
   TypeEdit 6 'a'
   if (-not (HasName '*matches*')) { throw 'Debounced multiple-name search did not show suggestions' }
   if (-not (HasName "3 matches $dot Up/Down to select $dot Enter to add $dot Esc to close")) { throw 'Three-result search hint did not show the plain Up/Down label' }
   Capture 'billing-pos-search-1280x900.png' 1280 900
  [System.Windows.Forms.SendKeys]::SendWait('{DOWN}{UP}{ESC}')
  Start-Sleep -Milliseconds 200
  if (HasName '*matches*') { throw 'Escape did not close suggestions' }
   TypeEdit 6 'a'
  [System.Windows.Forms.SendKeys]::SendWait('{DOWN}{DOWN}{ENTER}')
  Start-Sleep -Milliseconds 300
  if ((EditValue $fields[6]) -ne '' -or -not (HasName "Line 3 $dot Schedule X verification")) { throw 'Arrow selection / Enter did not add the third suggestion by medicine ID' }
   TypeEdit 6 'nonexistent-medicine-verify'
  if (-not (HasName 'No medicine found*')) { throw 'No-result message was not shown' }
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  if (-not (HasName 'No medicine found*')) { throw 'No-result Enter lost the message' }
   TypeEdit 6 'Paracetamol'
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  WaitCheck { (EditValue $fields[6]) -eq '' } 'Single-name Enter did not add and clear search'
  $fields=Edits
  ClickEdit $fields[6]
  [System.Windows.Forms.SendKeys]::SendWait('{F3}{UP}')
  Start-Sleep -Milliseconds 250
  if ((EditValue $fields[7]) -ne '2') { throw 'F3 / Up did not increment quantity' }
  [System.Windows.Forms.SendKeys]::SendWait('{F2}')
  WaitCheck { $fields[6].Current.HasKeyboardFocus } 'F2 did not focus the search editor'
  [System.Windows.Forms.SendKeys]::SendWait('123')
  Start-Sleep -Milliseconds 250
  if ((EditValue $fields[6]) -ne '123') {
   Capture 'billing-pos-keyboard-failure.png' 1280 900
   throw "F2 did not focus search: search='$(EditValue $fields[6])', qty='$(EditValue $fields[7])'"
  }
  [System.Windows.Forms.SendKeys]::SendWait('^a{BACKSPACE}{ESC}')
   SetEdit $fields[7] '1'
   # Last added medicine is selected. Apply via the real editor and Enter.
   $beforeDiscount=RowValues 'Paracetamol 500 mg'
   TypeEdit 8 '10.5'
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  Start-Sleep -Milliseconds 300
   if (-not (HasName 'Discount *3.15*Net *26.85*')) { throw '10.5% discount did not produce the quoted 3.15 / 26.85 amounts' }
   $afterDiscount=RowValues 'Paracetamol 500 mg'
   if ($beforeDiscount.Count -ne 12 -or $afterDiscount.Count -ne 12 -or $beforeDiscount[9] -ne '0' -or $beforeDiscount[10] -ne '0.00' -or $beforeDiscount[11] -ne '30.00' -or $afterDiscount[9] -ne '10.5' -or $afterDiscount[10] -ne '3.15' -or $afterDiscount[11] -ne '26.85') { throw "Grid discount cells did not update: before=$($beforeDiscount -join ' / '); after=$($afterDiscount -join ' / ')" }
   $proof.Add([pscustomobject]@{check='Quoted grid discount cells';medicine='Paracetamol 500 mg';columns=@('#','Medicine','Sch','Batch','Exp','Qty','Pur','Sale','MRP','Disc %','Disc amount','Amount');before=$beforeDiscount;after=$afterDiscount})
   TypeEdit 8 '100.01'
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  Start-Sleep -Milliseconds 250
  if (-not (HasName '*Discount must be 0*') -or -not (HasName 'Discount *3.15*Net *26.85*')) { throw 'Invalid discount did not preserve quoted totals' }
   TypeEdit 8 '10.5'
  Press 'Apply'
   $row=NamedElement 'Select Schedule X verification'
   if (-not $row) { throw 'Scheduled row selection target missing' }
   ClickEdit $row
   if ((EditValue ((Edits)[8])) -ne '0') {
    Write-Output 'Physical row click did not select; checking verified client-coordinate message delivery'
    ClickClient $row
    $proof.Add([pscustomobject]@{check='Schedule X row selection input';method='Verified HWND client-coordinate Windows mouse messages'})
   }
   $fields=Edits
   WaitCheck { (EditValue ((Edits)[8])) -eq '0' } 'Selecting another line did not load its discount'
   $row=NamedElement 'Select Paracetamol 500 mg'
   ClickEdit $row
   if ((EditValue ((Edits)[8])) -ne '10.5') { ClickClient $row; $proof.Add([pscustomobject]@{check='Paracetamol row selection input';method='Verified HWND client-coordinate Windows mouse messages'}) }
   $fields=Edits
   WaitCheck { (EditValue ((Edits)[8])) -eq '10.5' } 'Reselecting the discounted line lost its percentage'
  $proof.Add([pscustomobject]@{check='Search, keyboard, discount';result='Debounced multiple results; Up/Down and Esc; no-result Enter; single-name Enter; barcode add; F2/F3; exact 10.5% quote; 100.01% rejected without cart mutation'})
 }
 $fields=Edits
 SetEdit $fields[0] 'Verification patient'
 SetEdit $fields[1] '9876543210'
 SetEdit $fields[2] 'Verification prescriber'
 SetEdit $fields[3] 'VERIFY-RMP'
 SetEdit $fields[4] 'VERIFY-RX-02'
 SetEdit $fields[5] 'Chennai - isolated verification'
  Resize 1280 900
  if (-not $Baseline) { AssertBillingBounds 1280 900 }
 Capture ($prefix+'-1280x900.png') 1280 900
 Resize 1180 820
 if (-not $Baseline) { AssertBillingBounds 1180 820 }
 Capture ($prefix+'-1180x820.png') 1180 820
 $proof.Add([pscustomobject]@{check='Billing baseline';result='Three real quote lines; no crash at either client size'})
 if (-not $Baseline) {
  Press "Hold $dot session"
  Press 'Resume current bill'
  if (-not (HasName 'Discount *3.15*Net *26.85*')) { throw 'Hold/resume lost the line discount' }
  $fields=Edits
  if ((EditValue $fields[0]) -ne 'Verification patient' -or (EditValue $fields[5]) -ne 'Chennai - isolated verification') { throw 'Hold/resume lost patient fields' }
  Press 'Clear'
  if (HasName 'Select Paracetamol*') { throw 'Clear retained cart rows' }
  $proof.Add([pscustomobject]@{check='Hold/resume and Clear';result='Line discounts survive Hold/resume; Clear resets the cart'})
  $fields=Edits
  SetEdit $fields[6] '890000000001'
  Press "Add $dot Enter"
  $fields=Edits
    TypeEdit 8 '10.5'
   [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
   WaitCheck { HasName 'Discount *1.05*Net *8.95*' } 'Final sale discount did not finish re-quoting'
   ClickEdit ((Edits)[6])
   [System.Windows.Forms.SendKeys]::SendWait('{F4}')
   Start-Sleep -Milliseconds 200
   [System.Windows.Forms.SendKeys]::SendWait('{RIGHT}')
   WaitCheck { HasName 'Non-cash payment*' } 'F4 / Right did not select non-cash payment'
   [System.Windows.Forms.SendKeys]::SendWait('{F8}')
   WaitCheck { (NamedElement 'Print last bill').Current.IsEnabled } 'F8 did not complete the discounted sale'
  & python.exe -c "import sqlite3,sys; db=sqlite3.connect(sys.argv[1]); row=db.execute('SELECT i.payment_mode, i.total_paise, l.discount_bp, l.discount_paise, l.line_total_paise FROM invoices i JOIN invoice_lines l ON l.invoice_id=i.id ORDER BY i.created_at DESC LIMIT 1').fetchone(); assert row == ('upi',900,1050,105,895), row; print('Persisted discounted UPI sale:', row); db.close()" $database
  if ($LASTEXITCODE -ne 0) { throw 'Saved invoice did not retain the exact line discount / payment' }
  $proof.Add([pscustomobject]@{check='F4/F8 discounted save';result='Fixture invoice: UPI, total 900 paise, discount 1050 bp / 105 paise, net line 895 paise; real persisted invoice verified'})
 }
} catch {
  $proof.Add([pscustomobject]@{error=$_.ToString()})
  Write-Output $_.ToString()
  if ($app -and -not $app.HasExited) {
   try {
    $client=New-Object PosNative+Rect
    [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
    Capture 'billing-pos-interaction-failure.png' $client.Right $client.Bottom
   } catch { Write-Output "Failure capture: $_" }
  }
  throw
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); $proof.Add([pscustomobject]@{cleanup='Capture process needed forced closure'}) }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot ($prefix+'-desktop-stderr.txt')) }
 if ($debugger -and -not $debugger.HasExited) { if (-not $debugger.WaitForExit(10000)) { $debugger.Kill(); $debugger.WaitForExit() } }
 $proof | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot ($prefix+'-capture-proof.json'))
}
$proof | ConvertTo-Json -Depth 5
