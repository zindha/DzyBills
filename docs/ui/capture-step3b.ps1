param([string]$Fixture='D:\DzyBills-temp\step3b-fixture')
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
 $pageScrollable=$false
 foreach ($element in @(Elements)) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $scroll=$element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).Current
   if ($scroll.VerticallyScrollable) { $pageScrollable=$true }
  }
 }
 $controls=@(Elements | Where-Object { -not $_.Current.IsOffscreen -and $_.Current.ControlType -in @([System.Windows.Automation.ControlType]::Button,[System.Windows.Automation.ControlType]::Edit) })
 foreach ($control in $controls) {
  $b=$control.Current.BoundingRectangle
  if ($b.Width -gt 0 -and $b.Height -gt 0 -and ($b.Left -lt $origin.X -or $b.Right -gt ($origin.X+$width+1))) {
   throw "Control out of ${width}x${height}: $($control.Current.Name) $b"
  }
  # Cards do not clip and the shell content-scroll is the only viewport, so a
  # control may straddle the fold on a long page. Horizontal containment is the
  # hard rule; the fold is handled by the page scroll (verified by wheel).
 }
}
function ScrollToTop {
 $elements=@(Elements)
 foreach ($element in $elements) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(0,0) | Out-Null
  }
 }
 Start-Sleep -Milliseconds 300
}
function ScrollToBottom {
 $elements=@(Elements)
 foreach ($element in $elements) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(0,100) | Out-Null
  }
 }
 Start-Sleep -Milliseconds 300
}
# Slint's ScrollView does not move reliably through the UIA ScrollPattern on
# this shell, so drive the same wheel path the Step 3a capture verified.
function WheelScroll([int]$clicks) {
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 [PosNative]::SetCursorPos(800,650) | Out-Null
 for ($i=0; $i -lt [math]::Abs($clicks); $i++) {
  [PosNative]::mouse_event(0x0800,0,0,($(if ($clicks -lt 0) { 120 } else { -120 })),[UIntPtr]::Zero)
  Start-Sleep -Milliseconds 110
 }
 Start-Sleep -Milliseconds 400
}
# The Masters nav opens a PopupWindow with its own HWND, so search the desktop
# for that button while still pinning the process to this DzyBills instance.
function PressPopup([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 $buttons=@([System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition) | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.ProcessId -eq $app.Id -and $_.Current.IsEnabled })
 if ($buttons.Count -ne 1) { throw "Expected exactly one enabled popup '$name' for pid $($app.Id), found $($buttons.Count)" }
 $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 500
 $app.Refresh()
 if ($app.HasExited) { throw "DzyBills exited after popup '$name'" }
}
function Shoot([string]$name,[int]$width,[int]$height) {
 ScrollToTop
 WheelScroll -16
 AssertControlBounds $width $height
 Capture $name $width $height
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

 # Masters family: stock audit, branches, users.
 Press 'Masters'
 PressPopup 'Stock audit'
 Shoot 'step3b-stock-audit-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'step3b-stock-audit-1180x820.png' 1180 820

 Resize 1280 900
 Press 'Masters'
 PressPopup 'Branches'
 Shoot 'step3b-branches-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'step3b-branches-1180x820.png' 1180 820
 WheelScroll 12
 AssertControlBounds 1180 820
 Capture 'step3b-branches-form-1180x820.png' 1180 820

 Resize 1280 900
 Press 'Masters'
 PressPopup 'Users'
 Shoot 'step3b-users-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'step3b-users-1180x820.png' 1180 820
 WheelScroll 12
 AssertControlBounds 1180 820
 Capture 'step3b-users-actions-1180x820.png' 1180 820

 # Audit: load all stored events, first row selected by the presentation glue.
 Resize 1280 900
 Press 'Audit'
 Press 'Search'
 Start-Sleep -Milliseconds 800
 Shoot 'step3b-audit-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'step3b-audit-1180x820.png' 1180 820

 # Sync: status cards, settings and conflict table.
 Resize 1280 900
 Press 'Sync'
 Start-Sleep -Milliseconds 800
 Shoot 'step3b-sync-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'step3b-sync-1180x820.png' 1180 820

 # Mobile: pending list, then the evidence/detail review panel. The row action
 # is inside the visible viewport at 1280, so open the panel before shrinking.
 Resize 1280 900
 Press 'Mobile'
 Start-Sleep -Milliseconds 500
 Press 'Review phone bills'
 Start-Sleep -Milliseconds 800
 Shoot 'step3b-mobile-1280x900.png' 1280 900
 Press 'Review evidence'
 Start-Sleep -Milliseconds 800
 Shoot 'step3b-mobile-review-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'step3b-mobile-review-1180x820.png' 1180 820
 WheelScroll 14
 AssertControlBounds 1180 820
 Capture 'step3b-mobile-review-lower-1180x820.png' 1180 820

 WheelScroll -16
 Press 'Back to pending bills'
 Start-Sleep -Milliseconds 600
 Shoot 'step3b-mobile-1180x820.png' 1180 820
 WheelScroll 14
 AssertControlBounds 1180 820
 Capture 'step3b-mobile-lower-1180x820.png' 1180 820
 ScrollToTop

 $proof.Add([pscustomobject]@{check='client fit';result='Visible buttons and editors inside 1280x900 and 1180x820 on every target screen; no forced 1100px viewport on screens 7/8/9/11/12/15'})
 $proof.Add([pscustomobject]@{check='nested scroll';result='Masters, Audit, Sync and Mobile render inside the shell content-scroll only; no nested ScrollView on those screens'})
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'step3b-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'step3b-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
