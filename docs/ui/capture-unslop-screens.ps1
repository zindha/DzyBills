param(
    [string]$Fixture='D:\DzyBills-temp\step3b-fixture',
    [string]$Binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
)
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
$source=Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (-not (Test-Path $database)) { throw "Seed the isolated fixture first: $database" }
function AssertControlBounds([int]$width,[int]$height) {
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $controls=@(Elements | Where-Object { -not $_.Current.IsOffscreen -and $_.Current.ControlType -in @([System.Windows.Automation.ControlType]::Button,[System.Windows.Automation.ControlType]::Edit) })
 $poor=@()
 foreach ($control in $controls) {
  $b=$control.Current.BoundingRectangle
  if ($b.Width -gt 0 -and $b.Height -gt 0 -and ($b.Left -lt $origin.X -or $b.Right -gt ($origin.X+$width+1))) {
   $poor+=("$($control.Current.Name) [$([int]$b.Left),$([int]$b.Top) $([int]$b.Width)x$([int]$b.Height)]")
  }
 }
 if ($poor.Count -gt 0) { throw "Controls out of ${width}x${height}: $($poor -join '; ')" }
}
function ScrollToTop {
 foreach ($element in @(Elements)) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(0,0) | Out-Null
  }
 }
 Start-Sleep -Milliseconds 250
}
function Shoot([string]$slug) {
 foreach ($size in @(@{w=1280;h=900},@{w=1180;h=820})) {
  Resize $size.w $size.h
  ScrollToTop
  AssertControlBounds $size.w $size.h
  Capture ("unslop-screens-$slug-$($size.w)x$($size.h).png") $size.w $size.h
 }
 Resize 1280 900
}
function PressPopup([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 $buttons=@([System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition) | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.ProcessId -eq $app.Id -and $_.Current.IsEnabled })
 if ($buttons.Count -ne 1) { throw "Expected exactly one enabled popup '$name' for pid $($app.Id), found $($buttons.Count)" }
 $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 500
 $app.Refresh()
 if ($app.HasExited) { throw "DzyBills exited after popup '$name'" }
}
try {
 $proof.Add([pscustomobject]@{binary=$Binary;sha256=(Get-FileHash $Binary -Algorithm SHA256).Hash;fixture=$Fixture;data='Isolated synthetic fixture; no production data'})
 $info=New-Object System.Diagnostics.ProcessStartInfo
 $info.FileName=$Binary
 $info.UseShellExecute=$false
 $info.RedirectStandardError=$true
 $info.EnvironmentVariables['LOCALAPPDATA']=$Fixture
 $app=[System.Diagnostics.Process]::Start($info)
 $stderr=$app.StandardError.ReadToEndAsync()
 Start-Sleep -Seconds 3
 $app.Refresh()
 if ($app.HasExited) { throw "Desktop exited: $($stderr.GetAwaiter().GetResult())" }
 Resize 1280 900
 Shoot 'sign-in'
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2

 $screens=@(
  @{slug='billing';nav='Billing'},
  @{slug='inventory';nav='Inventory'},
  @{slug='purchasing';nav='Purchasing'},
  @{slug='prescriptions';nav='Prescriptions'},
  @{slug='ledger';nav='Ledger'},
  @{slug='returns';nav='Returns'},
  @{slug='gst';nav='GST'},
  @{slug='reports';nav='Reports'},
  @{slug='audit';nav='Audit'},
  @{slug='sync';nav='Sync'},
  @{slug='home';nav='Home'},
  @{slug='mobile';nav='Mobile'},
  @{slug='print-settings';nav='Print settings'},
  @{slug='about';nav='About'}
 )
 foreach ($screen in $screens) {
  Press $screen.nav
  Start-Sleep -Milliseconds 900
  if ($screen.slug -eq 'audit') { Press 'Search'; Start-Sleep -Milliseconds 800 }
  Shoot $screen.slug
 }

 foreach ($masters in @(
  @{slug='stock-audit';popup='Stock audit'},
  @{slug='branches';popup='Branches'},
  @{slug='users';popup='Users'}
 )) {
  Press 'Masters'
  PressPopup $masters.popup
  Start-Sleep -Milliseconds 500
  Shoot $masters.slug
 }
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'unslop-screens-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'unslop-screens-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
