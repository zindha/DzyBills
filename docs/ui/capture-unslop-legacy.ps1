param(
    [string]$Fixture='D:\DzyBills-temp\step3b-fixture',
    [string]$Binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe',
    [switch]$Strict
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
 if ($poor.Count -gt 0) { $proof.Add([pscustomobject]@{check="bounds ${width}x${height}";outOfClient=$poor}); if ($Strict) { throw "Controls out of ${width}x${height}: $($poor -join '; ')" } }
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
 Shoot 'unslop-legacy-sign-in-1280x900.png' 1280 900
 Resize 1180 820
 Shoot 'unslop-legacy-sign-in-1180x820.png' 1180 820
 Resize 1280 900
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2
 foreach ($screen in @(
  @{name='Prescriptions';file='prescriptions'},
  @{name='Ledger';file='ledger'},
  @{name='Returns';file='returns'},
  @{name='GST';file='gst'},
  @{name='About';file='about'}
 )) {
  Resize 1280 900
  Press $screen.name
  Start-Sleep -Milliseconds 900
  Shoot "unslop-legacy-$($screen.file)-1280x900.png" 1280 900
  Resize 1180 820
  Shoot "unslop-legacy-$($screen.file)-1180x820.png" 1180 820
 }
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'unslop-legacy-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'unslop-legacy-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
