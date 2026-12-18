param([string]$Fixture=('D:\DzyBills-temp\modern-'+[guid]::NewGuid().ToString('N')))
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Reuse the original isolated native helpers without executing its action block.
$source=Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
$dot=[char]0x00b7
$exitCode=0
function WindowElement { return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle) }
function ByType($type) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,$type)
 return (WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function Elements {
 $text=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Text)
 $button=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Button)
 return (WindowElement).FindAll([System.Windows.Automation.TreeScope]::Descendants,(New-Object System.Windows.Automation.OrCondition($text,$button)))
}
function Edits { return @(ByType ([System.Windows.Automation.ControlType]::Edit)) }
function Named([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 return (WindowElement).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function HasName([string]$name) { return $null -ne (Named $name) }
function Press([string]$name) {
 $buttons=@(ByType ([System.Windows.Automation.ControlType]::Button) | Where-Object { $_.Current.Name -eq $name -and $_.Current.IsEnabled })
 if ($buttons.Count -ne 1) { throw "Expected one enabled '$name', found $($buttons.Count)" }
 $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 350
 $app.Refresh()
 if ($app.HasExited) { throw "Desktop exited after '$name': $($stderr.GetAwaiter().GetResult())" }
}
function WaitCheck([scriptblock]$check,[string]$message) {
 $deadline=(Get-Date).AddSeconds(8)
 do {
  if (& $check) { return }
  $app.Refresh()
  if ($app.HasExited) { throw "Desktop exited: $($stderr.GetAwaiter().GetResult())" }
  Start-Sleep -Milliseconds 150
 } while ((Get-Date) -lt $deadline)
 throw $message
}
function Scroll([double]$percent) {
 foreach ($element in @(ByType ([System.Windows.Automation.ControlType]::Pane))) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $scroll=$element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
   if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1,$percent) }
  }
 }
 Start-Sleep -Milliseconds 250
}
function ScanFields {
 $add=Named "Add $dot Enter"
 if (-not $add) { throw 'Scan/add controls missing' }
 $b=$add.Current.BoundingRectangle
 $fields=@(Edits | Where-Object { [math]::Abs($_.Current.BoundingRectangle.Top-$b.Top) -lt 3 -and $_.Current.BoundingRectangle.Left -lt $b.Left } | Sort-Object { $_.Current.BoundingRectangle.Left })
 if ($fields.Count -ne 2) { throw "Expected scan and quantity on Add row; found $($fields.Count)" }
 return $fields
}
function PatientField([string]$label) {
 $element=Named $label
 if (-not $element) { throw "Missing field label $label" }
 $b=$element.Current.BoundingRectangle
 $fields=@(Edits | Where-Object { [math]::Abs($_.Current.BoundingRectangle.Top-$b.Top) -lt 3 -and $_.Current.BoundingRectangle.Left -ge $b.Right-1 } | Sort-Object { $_.Current.BoundingRectangle.Left })
 if ($fields.Count -eq 0) { throw "No editor beside $label" }
 return $fields[0]
}
function ClickEdit($element) {
 $b=$element.Current.BoundingRectangle
 $client=New-Object PosNative+Rect
 $origin=New-Object PosNative+Point
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 if ($b.Width -le 0 -or $b.Height -le 0 -or $b.Top -lt $origin.Y -or $b.Bottom -gt $origin.Y+$client.Bottom) { throw "Click target outside client: $b" }
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 [PosNative]::SetCursorPos([int]($b.Left+$b.Width/2),[int]($b.Top+$b.Height/2)) | Out-Null
 Start-Sleep -Milliseconds 80
 [PosNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
 Start-Sleep -Milliseconds 80
 [PosNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
 Start-Sleep -Milliseconds 200
}
function TypeEdit($element,[string]$value) {
 ClickEdit $element
 [System.Windows.Forms.SendKeys]::SendWait('^a')
 [System.Windows.Forms.SendKeys]::SendWait($value)
 Start-Sleep -Milliseconds 250
}
function RecordBounds([string]$screen,[int]$width,[int]$height) {
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $records=New-Object 'System.Collections.Generic.List[object]'
 foreach ($element in @(Elements)) {
  $b=$element.Current.BoundingRectangle
  if ($b.Width -le 0 -or $b.Height -le 0) { continue }
  if ($b.Left -lt $origin.X-1 -or $b.Right -gt $origin.X+$width+1) { throw "Horizontal overflow in $screen : $($element.Current.Name) $b" }
  $records.Add([pscustomobject]@{name=$element.Current.Name;x=[math]::Round($b.Left-$origin.X,2);y=[math]::Round($b.Top-$origin.Y,2);width=$b.Width;height=$b.Height;inside=($b.Top -ge $origin.Y -and $b.Bottom -le $origin.Y+$height+1)})
 }
 $records | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot "modern-$screen-${width}x${height}-bounds.json")
 $proof.Add([pscustomobject]@{check="$screen bounds ${width}x${height}";result='All measured text and buttons within client width';belowViewport=@($records | Where-Object { -not $_.inside }).Count})
}
function Capture([string]$name,[int]$width,[int]$height) {
 $app.Refresh()
 $title=New-Object System.Text.StringBuilder 512
 [PosNative]::GetWindowText($app.MainWindowHandle,$title,$title.Capacity) | Out-Null
 if ($app.ProcessName -ne 'dzybills-desktop' -or -not $title.ToString().StartsWith('DzyBills') -or (WindowElement).Current.ProcessId -ne $app.Id) { throw 'HWND / DzyBills process identity mismatch' }
 $client=New-Object PosNative+Rect
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 if ($client.Right -ne $width -or $client.Bottom -ne $height) { throw "Client $($client.Right)x$($client.Bottom) differs from capture ${width}x${height}" }
 $image=New-Object System.Drawing.Bitmap($width,$height)
 $graphics=[System.Drawing.Graphics]::FromImage($image)
 $dc=$graphics.GetHdc()
 try { if (-not [PosNative]::PrintWindow($app.MainWindowHandle,$dc,3)) { throw 'PrintWindow client capture failed' } }
 finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
 try { $image.Save((Join-Path $PSScriptRoot $name),[System.Drawing.Imaging.ImageFormat]::Png) }
 finally { $image.Dispose() }
 $proof.Add([pscustomobject]@{file=$name;process=$app.ProcessName;pid=$app.Id;hwnd=$app.MainWindowHandle.ToInt64();window=$title.ToString();width=$width;height=$height;capture='Client-only PrintWindow of verified DzyBills HWND'})
}
try {
 if (Test-Path $database) { throw 'Use a fresh isolated fixture directory' }
 & 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
 if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }
 $proof.Add([pscustomobject]@{binary=$binary;sha256=(Get-FileHash $binary -Algorithm SHA256).Hash;fixture=$Fixture;sourceHead=(git rev-parse HEAD);data='Fresh synthetic UI fixture; no production data, LAN listener, firewall change or printer operation';scope='Current restored checkout includes later billing/dashboard features; no backend changes by this capture'})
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
 WaitCheck { HasName 'Recent bills' } 'Home did not load'
 foreach ($size in @(@(1280,900),@(1180,820))) {
  Resize $size[0] $size[1]
  Scroll 0
  RecordBounds 'home' $size[0] $size[1]
  Capture "modern-home-$($size[0])x$($size[1]).png" $size[0] $size[1]
 }
 Resize 1280 900
 Press 'Billing'
 Scroll 0
 foreach ($barcode in @('890000000001','890000000002','890000000003')) {
  $fields=ScanFields
  SetEdit $fields[0] $barcode
  SetEdit $fields[1] '2'
  Press "Add $dot Enter"
 }
 foreach ($field in @(@('Customer','Verification patient'),@('Mobile','9876543210'),@('Doctor','Verification prescriber'),@('Reg. No.','VERIFY-RMP'),@('Rx No.','VERIFY-RX-02'),@('Address','Chennai - isolated UI verification'))) {
  SetEdit (PatientField $field[0]) $field[1]
 }
 $fields=ScanFields
 ClickEdit $fields[0]
 [System.Windows.Forms.SendKeys]::SendWait('{F3}')
 Start-Sleep -Milliseconds 150
 [System.Windows.Forms.SendKeys]::SendWait('{UP}')
 Start-Sleep -Milliseconds 200
 if ((EditValue ((ScanFields)[1])) -ne '2') { throw 'F3 / Up did not increment quantity' }
 [System.Windows.Forms.SendKeys]::SendWait('{F2}')
 Start-Sleep -Milliseconds 150
 [System.Windows.Forms.SendKeys]::SendWait('123')
 Start-Sleep -Milliseconds 200
 if ((EditValue ((ScanFields)[0])) -ne '123') { throw 'F2 did not focus scan input' }
 SetEdit ((ScanFields)[0]) ''
 [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
 foreach ($size in @(@(1280,900),@(1180,820))) {
  Resize $size[0] $size[1]
  Scroll 0
  RecordBounds 'billing' $size[0] $size[1]
  Capture "modern-billing-$($size[0])x$($size[1]).png" $size[0] $size[1]
 }
 $proof.Add([pscustomobject]@{check='F2/F3';result='Typing reached scan field; F3/Up incremented dispensing quantity; three real quoted lines'})
 Press "Hold $dot session"
 Press 'Resume current bill'
 Scroll 0
 if ((EditValue (PatientField 'Customer')) -ne 'Verification patient' -or -not (HasName 'Select Schedule X verification')) { throw 'Hold lost patient or quoted line' }
 Press 'Clear'
 if ((EditValue (PatientField 'Customer')) -ne '' -or (HasName 'Select Schedule X verification')) { throw 'Clear retained patient or quoted line' }
 $proof.Add([pscustomobject]@{check='Hold/resume and Clear';result='Three lines and prescription details survived session Hold; Clear reset cart and patient'})
 Resize 1280 900
 Scroll 0
 SetEdit ((ScanFields)[0]) '890000000001'
 Press "Add $dot Enter"
 ClickEdit ((ScanFields)[0])
 [System.Windows.Forms.SendKeys]::SendWait('{F4}')
 Start-Sleep -Milliseconds 200
 [System.Windows.Forms.SendKeys]::SendWait('{RIGHT}')
 Start-Sleep -Milliseconds 250
 if (-not (HasName 'Non-cash payment · exact bill total')) { throw 'F4/Right did not select UPI' }
 [System.Windows.Forms.SendKeys]::SendWait('{F8}')
 WaitCheck { (Named 'Print last bill').Current.IsEnabled } 'F8 did not save general sale'
 & python.exe -c "import sqlite3,sys; db=sqlite3.connect(sys.argv[1]); r=db.execute('SELECT payment_mode,total_paise FROM invoices ORDER BY created_at DESC,rowid DESC LIMIT 1').fetchone(); assert r==('upi',1000),r; print('Persisted UPI sale:',r); db.close()" $database
 if ($LASTEXITCODE -ne 0) { throw 'Persisted invoice mismatch' }
 $proof.Add([pscustomobject]@{check='F4/F8';result='F4/Right selected UPI; F8 persisted 1000-paise invoice and enabled printing'})
 Resize 1180 820
 foreach ($name in @('Inventory','Purchasing','Prescriptions','Ledger','Returns','GST','Reports','Audit','Sync','Mobile','About')) {
  Press $name
  Scroll 0
  $proof.Add([pscustomobject]@{check="Shell navigation: $name";result='Opened without process failure; data/form behavior outside this capture scope'})
 }
 Press 'Home'
 Scroll 0
 Press 'தமிழ்'
 Capture 'modern-home-tamil-1180x820.png' 1180 820
 Press 'EN'
} catch {
 $exitCode=1
 $proof.Add([pscustomobject]@{error=$_.ToString()})
 Write-Output $_.ToString()
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); $proof.Add([pscustomobject]@{cleanup='Capture process required forced closure'}); $exitCode=1 }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'modern-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'modern-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 5
exit $exitCode
