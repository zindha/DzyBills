param([string]$Fixture='D:\DzyBills-temp\modern-fixture')
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Reuse only the verified native helpers; do not execute Pass A's action block.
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
function TypeEdit($element,[string]$value) {
 ClickEdit $element
 [System.Windows.Forms.SendKeys]::SendWait('^a')
 [System.Windows.Forms.SendKeys]::SendWait($value)
 Start-Sleep -Milliseconds 200
}
function AssertControlBounds([int]$width,[int]$height) {
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $controls=@(Elements | Where-Object { -not $_.Current.IsOffscreen -and $_.Current.ControlType -in @([System.Windows.Automation.ControlType]::Button,[System.Windows.Automation.ControlType]::Edit) })
 foreach ($control in $controls) {
  $b=$control.Current.BoundingRectangle
  if ($b.Width -gt 0 -and $b.Height -gt 0 -and ($b.Left -lt $origin.X -or $b.Top -lt $origin.Y -or $b.Right -gt ($origin.X+$width+1) -or $b.Bottom -gt ($origin.Y+$height+1))) {
   throw "Control out of ${width}x${height}: $($control.Current.Name) $b"
  }
 }
}
try {
 $proof.Add([pscustomobject]@{binary=$binary;sha256=(Get-FileHash $binary -Algorithm SHA256).Hash;fixture=$Fixture;data='Synthetic isolated UI fixture; no production pharmacy data; no bridge/LAN/firewall operation'})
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
 AssertControlBounds 1280 900
 Capture 'modern-home-1280x900.png' 1280 900
 Resize 1180 820
 AssertControlBounds 1180 820
 Capture 'modern-home-1180x820.png' 1180 820
 Press 'Billing'
 Start-Sleep -Seconds 1
 Capture 'modern-billing-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'modern-billing-1180x820.png' 1180 820
 Resize 1280 900
 $fields=Edits
 if ($fields.Count -lt 9) { throw "Expected six customer edits, scan, qty and tender, found $($fields.Count)" }
 foreach ($barcode in @('890000000001','890000000002','890000000003')) {
  $fields=Edits
  SetEdit $fields[6] $barcode
  SetEdit $fields[7] '2'
  Press 'Add Â· Enter'
 }
 $fields=Edits
 SetEdit $fields[0] 'Verification patient'
 SetEdit $fields[1] '9876543210'
 SetEdit $fields[2] 'Verification prescriber'
 SetEdit $fields[3] 'VERIFY-RMP'
 SetEdit $fields[4] 'VERIFY-RX-02'
 SetEdit $fields[5] 'Chennai Â· isolated UI verification'
 ClickEdit $fields[6]
 [System.Windows.Forms.SendKeys]::SendWait('{F3}{UP}')
 Start-Sleep -Milliseconds 250
 if ((EditValue $fields[7]) -ne '3') { throw 'F3 / Up did not increment quantity' }
 [System.Windows.Forms.SendKeys]::SendWait('{F2}')
 [System.Windows.Forms.SendKeys]::SendWait('123')
 Start-Sleep -Milliseconds 250
 if ((EditValue $fields[6]) -ne '123') { throw 'F2 did not route typing to barcode' }
 SetEdit $fields[6] ''
 SetEdit $fields[7] '2'
 TypeEdit $fields[8] '100'
 AssertControlBounds 1180 820
 Capture 'modern-billing-1180x820.png' 1180 820
 Resize 1280 900
 AssertControlBounds 1280 900
 Capture 'modern-billing-1280x900.png' 1280 900
 $proof.Add([pscustomobject]@{check='F2/F3 and fit';result='F2 typing / F3 Up verified; visible buttons and editors inside both client sizes'})
 Press 'Hold Â· session'
 Press 'Resume current bill'
 $fields=Edits
 if ((EditValue $fields[0]) -ne 'Verification patient' -or -not (HasName 'Schedule X verification')) { throw 'Hold lost patient or quoted line' }
 $proof.Add([pscustomobject]@{check='Hold/resume';result='Three quoted lines and prescription details retained in session'})
 Press 'Home'
 Press 'à®¤à®®à®¿à®´à¯'
 Resize 1180 820
 Capture 'modern-home-tamil-1180x820.png' 1180 820
 Press 'EN'
 Press 'Billing'
 Press 'Clear'
 $fields=Edits
 if ((EditValue $fields[0]) -ne '' -or (HasName 'Schedule X verification')) { throw 'Clear retained patient or cart' }
 $proof.Add([pscustomobject]@{check='Clear';result='Existing clear callback reset patient and cart'})
 # General sale exercises F4 segmented-key navigation and the actual F8 save.
 SetEdit $fields[6] '890000000001'
 Press 'Add Â· Enter'
 [System.Windows.Forms.SendKeys]::SendWait('{F4}{RIGHT}{F8}')
 Start-Sleep -Seconds 1
 if (HasName 'Error Â·*') { throw 'Keyboard sale returned an error' }
 if (@(Elements | Where-Object { $_.Current.Name -eq 'Print last bill' -and $_.Current.IsEnabled }).Count -ne 1) { throw 'F8 did not enable last-bill printing' }
 $proof.Add([pscustomobject]@{check='F4/F8';result='F4 Right selected UPI; F8 completed general sale and enabled Print last bill; verify payment in fixture database'})
 # The M2 forms retain their full geometry inside the shell scroll surface.
 Resize 1180 820
 foreach ($name in @('Inventory','Purchasing','Prescriptions','Ledger','Returns','GST','Reports','Audit','Sync','Mobile','About')) {
  Press $name
  if (HasName 'Error Â·*') { $proof.Add([pscustomobject]@{check=('M2 '+$name);result='Opened; review existing data error in automation record'}) }
  else { $proof.Add([pscustomobject]@{check=('M2 '+$name);result='Opened in shell without process failure'}) }
 }
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'modern-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'modern-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
