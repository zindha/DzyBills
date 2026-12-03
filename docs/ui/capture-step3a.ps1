param([string]$Fixture='D:\DzyBills-temp\step3a-fixture')
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Reuse only the verified native helpers; do not execute Pass A's action block.
$source=Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (-not (Test-Path $database)) { throw "Seed the isolated fixture first: $database" }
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
function ScrollToTop {
 $elements=@(Elements)
 foreach ($element in $elements) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(0,0) | Out-Null
  }
 }
 Start-Sleep -Milliseconds 250
}
function ScrollToBottom {
 $elements=@(Elements)
 foreach ($element in $elements) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(0,100) | Out-Null
  }
 }
 Start-Sleep -Milliseconds 250
}
function WheelScroll([int]$clicks) {
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 [PosNative]::SetCursorPos(800,650) | Out-Null
 for ($i=0; $i -lt $clicks; $i++) {
  [PosNative]::mouse_event(0x0800,0,0,-120,[UIntPtr]::Zero)
  Start-Sleep -Milliseconds 120
 }
 Start-Sleep -Milliseconds 350
}
function PressOne([string]$name) {
 $buttons=@(Elements | Where-Object { $_.Current.Name -eq $name -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.IsEnabled })
 if ($buttons.Count -ne 1) { throw "Expected exactly one enabled '$name', found $($buttons.Count)" }
 $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 450
 $app.Refresh()
 if ($app.HasExited) { throw "DzyBills exited after '$name'" }
}
function TypeEdit($element,[string]$value) {
 ClickEdit $element
 [System.Windows.Forms.SendKeys]::SendWait('^a')
 [System.Windows.Forms.SendKeys]::SendWait($value)
 Start-Sleep -Milliseconds 250
}
function SetDate([string]$value,[int]$index) {
 $fields=Edits
 SetEdit $fields[$index] $value
 Start-Sleep -Milliseconds 200
 $fields=Edits
 if ((EditValue $fields[$index]) -ne $value) { TypeEdit $fields[$index] $value }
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

 # Reports: the first slice of this pass.
 Press 'Reports'
 SetDate '2026-01-01' 0
 SetDate '2026-12-31' 1
 Press 'Load report'
 Start-Sleep -Milliseconds 600
 ScrollToTop
 AssertControlBounds 1280 900
 Capture 'step3a-reports-sales-1280x900.png' 1280 900
 PressOne 'GST slab & HSN'
 Capture 'step3a-reports-gst-1280x900.png' 1280 900
 PressOne 'Stock & expiry'
 Capture 'step3a-reports-stock-1280x900.png' 1280 900
 Resize 1180 820
 PressOne 'Sales & payments'
 AssertControlBounds 1180 820
 Capture 'step3a-reports-sales-1180x820.png' 1180 820

 # Inventory: toolbar, table, receive panel, then the new-medicine form.
 Press 'Inventory'
 Start-Sleep -Milliseconds 500
 ScrollToTop
 AssertControlBounds 1180 820
 Capture 'step3a-inventory-receive-1180x820.png' 1180 820
 Resize 1280 900
 AssertControlBounds 1280 900
 Capture 'step3a-inventory-receive-1280x900.png' 1280 900
 PressOne 'New medicine'
 Capture 'step3a-inventory-new-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'step3a-inventory-new-1180x820.png' 1180 820

 # Purchasing: bill tab and orders/suppliers tab at both sizes.
 Press 'Purchasing'
 Start-Sleep -Seconds 3
 ScrollToTop
 AssertControlBounds 1180 820
 Capture 'step3a-purchasing-bill-1180x820.png' 1180 820
 PressOne 'Purchase orders & suppliers'
 Capture 'step3a-purchasing-orders-1180x820.png' 1180 820
 Resize 1280 900
 AssertControlBounds 1280 900
 Capture 'step3a-purchasing-orders-1280x900.png' 1280 900
 PressOne 'Purchase bill'
 Capture 'step3a-purchasing-bill-1280x900.png' 1280 900
 ScrollToBottom
 WheelScroll 10
 Capture 'step3a-purchasing-history-1280x900.png' 1280 900
 ScrollToTop
 $proof.Add([pscustomobject]@{check='client fit';result='Visible buttons and editors inside 1280x900 and 1180x820; no horizontal viewport minimum on Inventory/Purchasing/Reports'})
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'step3a-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'step3a-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
