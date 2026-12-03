param([string]$Fixture='D:\DzyBills-temp\pos-runtime-fixture',[int]$StartupSeconds=300,[switch]$Onboarding,[switch]$StartupOnly,[string]$RunName='pos-runtime')
$ErrorActionPreference='Stop'
$CaptureRoot=$PSScriptRoot
$source=Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap=(($source -split '(?m)^try \{',2)[0] -replace '^param\([^\r\n]*\)\r?\n','').Replace('$PSScriptRoot','$CaptureRoot')
. ([scriptblock]::Create($bootstrap))
$binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database=Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if ($Onboarding -and (Test-Path $database)) { throw 'Onboarding requires a fresh isolated database path' }
if (-not $Onboarding -and -not (Test-Path $database)) {
 & 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
 if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }
}
function HasName([string]$name) { return @(Elements | Where-Object { $_.Current.Name -like $name }).Count -gt 0 }
function WaitName([string]$name,[int]$seconds) {
 $until=(Get-Date).AddSeconds($seconds)
 while (-not (HasName $name)) {
  $app.Refresh()
  if ($app.HasExited) { throw "DzyBills exited while waiting: $($stderr.GetAwaiter().GetResult())" }
  if ((Get-Date) -gt $until) { throw "Timed out waiting for '$name' without opening Purchasing or clicking Load" }
  Start-Sleep -Milliseconds 250
 }
}
function CatalogSnapshot {
 $json=@'
import json, sqlite3, sys
with sqlite3.connect('file:' + sys.argv[1] + '?mode=ro', uri=True) as c:
    print(json.dumps({
        'rows': c.execute('select count(*) from medicine_catalog').fetchone()[0],
        'version': c.execute('select value from app_settings where setting_key=?', ('medicine_catalog_version',)).fetchone(),
        'masters': c.execute('select count(*) from medicines').fetchone()[0],
    }))
'@ | & python - $database
 if ($LASTEXITCODE -ne 0) { throw 'Could not inspect isolated catalogue fixture' }
 return $json | ConvertFrom-Json
}
function AssertReachable($element,[string]$label) {
 $bounds=$element.Current.BoundingRectangle
 $origin=New-Object PosNative+Point
 $client=New-Object PosNative+Rect
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 if ($element.Current.IsOffscreen -or $bounds.Width -le 0 -or $bounds.Height -le 0 -or $bounds.Left -lt $origin.X -or $bounds.Top -lt $origin.Y -or $bounds.Right -gt ($origin.X+$client.Right) -or $bounds.Bottom -gt ($origin.Y+$client.Bottom)) { throw "$label is outside the DzyBills client: $bounds" }
}
try {
 $before=if ($Onboarding) { [pscustomobject]@{rows=0;version=$null;masters=0} } else { CatalogSnapshot }
 $proof.Add([pscustomobject]@{binary=$binary;sha256=(Get-FileHash $binary -Algorithm SHA256).Hash;fixture=$Fixture;initialCatalog=$before;data='Synthetic isolated fixture; no LAN, firewall or production data'})
 $info=New-Object System.Diagnostics.ProcessStartInfo
 $info.FileName=$binary
 $info.UseShellExecute=$false
 $info.RedirectStandardError=$true
 $info.EnvironmentVariables['LOCALAPPDATA']=$Fixture
 $app=[System.Diagnostics.Process]::Start($info)
 $stderr=$app.StandardError.ReadToEndAsync()
 Start-Sleep -Seconds 3
 Resize 1280 900
 $signedOut=CatalogSnapshot
 if ($signedOut.rows -ne $before.rows) { throw 'Catalogue work started before login' }
 $fields=Edits
 if ($Onboarding) {
  if ($fields.Count -ne 11) { throw "Expected eleven onboarding edits, found $($fields.Count)" }
  $values=@('Startup verification pharmacy','Verification proprietor','Chennai','Tamil Nadu','33ABCDE1234F1Z5','TN-UI-VERIFY','Verification pharmacist','TN-UI-001','START','ui-check','local-smoke-only')
  for ($field=0; $field -lt $values.Count; $field++) { SetEdit $fields[$field] $values[$field] }
  Press 'Create pharmacy workspace'
 } else {
  SetEdit $fields[0] 'ui-check'
  SetEdit $fields[1] 'local-smoke-only'
  Press 'Sign in'
 }
 WaitName 'Catalogue *' ([math]::Min($StartupSeconds,15))
 Capture "$RunName-startup-catalogue-1280x900.png" 1280 900
 # Change screens while the import runs. No Load catalogue invocation exists here.
 Press 'Inventory'
 Capture "$RunName-inventory-1280x900.png" 1280 900
 Resize 1180 820
 Capture "$RunName-inventory-1180x820.png" 1180 820
 Press 'Home'
 WaitName 'Catalogue ready' $StartupSeconds
 $ready=CatalogSnapshot
 if ($ready.rows -ne 244579 -or $ready.version[0] -ne '1' -or $ready.masters -ne $before.masters) { throw "Unexpected ready catalogue: $($ready | ConvertTo-Json -Compress)" }
 Capture "$RunName-startup-ready-1180x820.png" 1180 820
 $proof.Add([pscustomobject]@{check='Startup catalogue';onboarding=[bool]$Onboarding;signedOut=$signedOut;ready=$ready;result='Ready on Home after screen switches; no Purchasing open or manual Load; tenant masters unchanged'})
 if (-not $StartupOnly -and -not $Onboarding) {
 Press 'Purchase'
 Resize 1280 900
 Capture 'pos-runtime-purchasing-empty-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'pos-runtime-purchasing-empty-1180x820.png' 1180 820
 Press 'Purchase orders & suppliers'
 Capture 'pos-runtime-orders-initial-1180x820.png' 1180 820
 $fields=Edits
 if ($fields.Count -ne 10) { throw "Expected ten order/payment edits, found $($fields.Count)" }
 SetEdit $fields[0] 'Runtime verification supplier'
 SetEdit $fields[1] '04412345678'
 SetEdit $fields[2] '33ABCDE1234F1Z5'
 Press 'Add supplier'
 for ($line=1; $line -le 8; $line++) {
  $fields=Edits
  SetEdit $fields[3] ([string]$line)
  SetEdit $fields[4] '5.00'
  Press 'Add line'
 }
 $fields=Edits
 SetEdit $fields[5] '2026-12-15'
 SetEdit $fields[6] 'Isolated eight-line runtime regression'
 foreach ($field in $fields) { AssertReachable $field 'Order/payment edit' }
 foreach ($name in @('Add supplier','Add line','Create order','Clear','Record payment')) {
  $button=@(Elements | Where-Object { $_.Current.Name -eq $name -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button })
  if ($button.Count -ne 1) { throw "Expected one '$name'" }
  AssertReachable $button[0] $name
 }
 Capture 'pos-runtime-orders-lines-1180x820.png' 1180 820
 # Scroll the retained line-list owner, then exercise the fixed footer action.
 if (HasName 'No lines yet.') { throw 'PO lines were not added' }
 $lineHeader=@(Elements | Where-Object { $_.Current.Name -eq 'Medicine' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text })
 if ($lineHeader.Count -ne 1) { throw 'Could not locate PO line-list header' }
 $bounds=$lineHeader[0].Current.BoundingRectangle
 $lineTop=$bounds.Bottom
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 [PosNative]::SetCursorPos([int]($bounds.Left+20),[int]($lineTop+20)) | Out-Null
 [PosNative]::mouse_event(0x0800,0,0,-720,[UIntPtr]::Zero)
 Start-Sleep -Milliseconds 300
 $lastLine=@(Elements | Where-Object { $_.Current.Name -eq '8' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text -and -not $_.Current.IsOffscreen -and $_.Current.BoundingRectangle.Top -ge $lineTop -and $_.Current.BoundingRectangle.Bottom -le ($lineTop+112) })
 if ($lastLine.Count -ne 1) { throw 'Line-list wheel did not reveal the eighth PO line' }
 Capture 'pos-runtime-orders-scrolled-1180x820.png' 1180 820
 Resize 1280 900
 Capture 'pos-runtime-orders-lines-1280x900.png' 1280 900
 Press 'Create order'
 Capture 'pos-runtime-orders-created-1280x900.png' 1280 900
 for ($switch=0; $switch -lt 3; $switch++) { Press 'Inventory'; Press 'Purchase'; Press 'Purchase bill'; Press 'Purchase orders & suppliers' }
 $after=CatalogSnapshot
 if ($after.rows -ne $ready.rows -or $after.version[0] -ne $ready.version[0] -or $after.masters -ne $ready.masters) { throw 'Screen switches changed catalogue/master state' }
 $proof.Add([pscustomobject]@{check='Purchasing regression';result='Eight PO lines, line-list scrolling, footer reachable at 1180x820, order creation and repeated mode/screen switches without crash';afterSwitches=$after})
 Press 'Reports'
 $fields=Edits
 SetEdit $fields[0] '2026-01-01'
 SetEdit $fields[1] '2026-12-31'
 Press 'Load report'
 Capture 'pos-runtime-reports-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'pos-runtime-reports-1180x820.png' 1180 820
 $tamilLabel=-join ([char[]](0x0BA4,0x0BAE,0x0BBF,0x0BB4,0x0BCD))
 Press $tamilLabel
 Capture 'pos-runtime-reports-tamil-1180x820.png' 1180 820
 Press 'EN'
 }
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot "$RunName-desktop-stderr.txt") }
 $proof | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot "$RunName-capture-proof.json")
}
$proof | ConvertTo-Json -Depth 6
