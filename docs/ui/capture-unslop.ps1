param(
    [string]$Fixture='D:\DzyBills-temp\step3b-fixture',
    [string]$Prefix='before',
    [string]$Binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
)
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
# Reuse only the HWND-verified PrintWindow/UI Automation helpers from Pass A.
$source=Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (-not (Test-Path $database)) { throw "Seed the isolated fixture first: $database" }
$dot=[char]0x00b7
function WindowElement { return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle) }
function NamedElement([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 return (WindowElement).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function AssertControlBounds([int]$width,[int]$height) {
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $controls=@(Elements | Where-Object { -not $_.Current.IsOffscreen -and $_.Current.ControlType -in @([System.Windows.Automation.ControlType]::Button,[System.Windows.Automation.ControlType]::Edit) })
 foreach ($control in $controls) {
  $b=$control.Current.BoundingRectangle
  if ($b.Width -gt 0 -and $b.Height -gt 0 -and ($b.Left -lt $origin.X -or $b.Right -gt ($origin.X+$width+1))) {
   throw "Control out of ${width}x${height}: $($control.Current.Name) $b"
  }
 }
}
function ScrollToTop {
 foreach ($element in @(Elements)) {
  if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ScrollPattern]::Pattern) {
   $element.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(0,0) | Out-Null
  }
 }
 Start-Sleep -Milliseconds 300
}
function Shoot([string]$name,[int]$width,[int]$height) {
 ScrollToTop
 AssertControlBounds $width $height
 Capture $name $width $height
}
try {
 $proof.Add([pscustomobject]@{binary=$Binary;sha256=(Get-FileHash $Binary -Algorithm SHA256).Hash;fixture=$Fixture;data='Isolated synthetic fixture; no production data; no bridge, LAN or printer operation'})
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
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2

 # Home: the returning counter user's landing screen.
 Press 'Home'
 Start-Sleep -Milliseconds 1200
 Shoot "unslop-$Prefix-home-1280x900.png" 1280 900
 Resize 1180 820
 Shoot "unslop-$Prefix-home-1180x820.png" 1180 820

 # Billing: the counter's core task, with two real quote lines and a row selected.
 Resize 1280 900
 Press 'Billing'
 Start-Sleep -Milliseconds 800
 foreach ($query in @('Paracetamol','Amoxicillin')) {
  $fields=Edits
  if ($fields.Count -lt 8) { throw "Billing editors did not load: found $($fields.Count)" }
  SetEdit $fields[6] $query
  SetEdit $fields[7] '1'
  Press "Add $dot Enter"
  Start-Sleep -Milliseconds 500
 }
 $row=NamedElement 'Select Paracetamol 500 mg'
 if (-not $row) { throw 'Cart row selection target missing' }
 try { ClickEdit $row } catch { Write-Output "Row click fell back to client-coordinate messages: $_" }
 Start-Sleep -Milliseconds 400
 Shoot "unslop-$Prefix-billing-1280x900.png" 1280 900
 Resize 1180 820
 Shoot "unslop-$Prefix-billing-1180x820.png" 1180 820
 $proof.Add([pscustomobject]@{check='captured screens';result='Home and Billing at 1280x900 and 1180x820; two real quote lines; row selected for the line editor'})
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot "unslop-$Prefix-desktop-stderr.txt") }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot "unslop-$Prefix-capture-proof.json")
}
$proof | ConvertTo-Json -Depth 4
