param(
    [string]$Fixture='D:\DzyBills-temp\step3b-fixture',
    [string]$Binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
)
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
$source=Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$dot=[char]0x00b7
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (-not (Test-Path $database)) { throw "Seed the isolated fixture first: $database" }
function WindowElement { return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle) }
function NamedElement([string]$name) {
 $condition=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty,$name)
 return (WindowElement).FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function HasName([string]$name) { return $null -ne (NamedElement $name) }
function HasTextLike([string]$pattern) { return @(Elements | Where-Object { $_.Current.Name -like $pattern }).Count -gt 0 }
function FocusedName {
 $focused=@(Elements | Where-Object { $_.Current.HasKeyboardFocus })
 if ($focused.Count -eq 0) { return '' }
 return $focused[0].Current.Name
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
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2
 Press 'Billing'
 Start-Sleep -Milliseconds 800
 foreach ($query in @('Paracetamol','Amoxicillin')) {
  $fields=Edits
  SetEdit $fields[6] $query
  SetEdit $fields[7] '1'
  Press "Add $dot Enter"
  Start-Sleep -Milliseconds 500
 }
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 Start-Sleep -Milliseconds 300
 [System.Windows.Forms.SendKeys]::SendWait('{F2}')
 Start-Sleep -Milliseconds 300
 $proof.Add([pscustomobject]@{check='F2 focus';focused=(FocusedName)})
 $tabbed=@()
 $rowReached=$false
 for ($i=0; $i -lt 10; $i++) {
  [System.Windows.Forms.SendKeys]::SendWait('{TAB}')
  Start-Sleep -Milliseconds 250
  $name=FocusedName
  $tabbed+=("$($i+1): $name")
  if ($name -like 'Select *') { $rowReached=$true; break }
 }
 if (-not $rowReached) { throw "Tab did not reach a bill row: $($tabbed -join ' | ')" }
 $rowName=$name.Substring(7)
 $proof.Add([pscustomobject]@{check='Tab order';result=($tabbed -join ' | ');row=$rowName})
 [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
 Start-Sleep -Milliseconds 400
 if (-not (HasTextLike ("Line * " + $dot + " " + $rowName))) { throw "Enter on focused row '$rowName' did not select it" }
 Capture 'unslop-keyboard-row-1280x900.png' 1280 900
 $proof.Add([pscustomobject]@{check='Enter selects row';row=$rowName;result='Keyboard-focused bill row selected; line editor visible; focus ring captured'})
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Verification process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'unslop-keyboard-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'unslop-keyboard-proof.json')
}
$proof | ConvertTo-Json -Depth 4
