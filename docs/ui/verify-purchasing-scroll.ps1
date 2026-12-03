param([string]$Fixture = 'D:\DzyBills-temp\purchasing-scroll-fixture')
$ErrorActionPreference = 'Stop'
$env:TMP = 'D:\DzyBills-temp'
$env:TEMP = 'D:\DzyBills-temp'
$CaptureRoot = $PSScriptRoot
$source = Get-Content -Raw (Join-Path $PSScriptRoot 'capture-pos-pass-a.ps1')
$bootstrap = (($source -split '(?m)^try \{', 2)[0] -replace '^param\([^\r\n]*\)\r?\n', '').Replace('$PSScriptRoot', '$CaptureRoot')
. ([scriptblock]::Create($bootstrap))

$binary = 'D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
$database = Join-Path $Fixture 'DzyBills\dzybills.sqlite'
if (Test-Path $database) { throw 'Use a fresh isolated Purchasing fixture; existing databases are never overwritten.' }
$ui = Get-Content -Raw (Join-Path (Split-Path $PSScriptRoot -Parent) '..\apps\desktop\ui\main.slint')
$screenStart = $ui.IndexOf('if screen == 6 && can-purchase:')
$screenEnd = $ui.IndexOf('if screen == 7:', $screenStart)
if ($screenStart -lt 0 -or $screenEnd -le $screenStart) { throw 'Could not locate the Purchasing screen boundaries.' }
if ($ui.Substring($screenStart, $screenEnd - $screenStart).Contains('ScrollView')) {
    throw 'Purchasing must use the shell content-scroll as its only scroll owner.'
}
& 'D:\DzyBills-catalog-target\debug\examples\ui_smoke_seed.exe' $database
if ($LASTEXITCODE -ne 0) { throw "Fixture seed exited $LASTEXITCODE" }
$catalog = @'
import json, sqlite3, sys
with sqlite3.connect('file:' + sys.argv[1] + '?mode=ro', uri=True) as c:
    total = c.execute('SELECT COUNT(*) FROM medicine_catalog').fetchone()[0]
    version = c.execute("SELECT value FROM app_settings WHERE setting_key='medicine_catalog_version'").fetchone()
    print(json.dumps({'rows': total, 'version': version[0] if version else None}))
'@ | & python - $database
if ($LASTEXITCODE -ne 0) { throw 'Could not verify the fresh catalogue fixture' }
$catalogState = $catalog | ConvertFrom-Json
if ($catalogState.rows -ne 0 -or $catalogState.version) { throw "Fixture catalogue is not empty: $($catalogState | ConvertTo-Json -Compress)" }

function HasName([string]$name) { return @(Elements | Where-Object { $_.Current.Name -like $name }).Count -gt 0 }
function WaitName([string]$name, [int]$seconds = 30) {
    $until = (Get-Date).AddSeconds($seconds)
    while (-not (HasName $name)) {
        $app.Refresh()
        if ($app.HasExited) { throw "Desktop exited waiting for '$name': $($stderr.GetAwaiter().GetResult())" }
        if ((Get-Date) -gt $until) { throw "Timed out waiting for '$name'" }
        Start-Sleep -Milliseconds 150
    }
}
function InvokeButtonNow([string]$name) {
    $buttons = @(Elements | Where-Object {
        $_.Current.Name -eq $name -and
        $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and
        $_.Current.IsEnabled
    })
    if ($buttons.Count -ne 1) { throw "Expected one enabled '$name' button, found $($buttons.Count)" }
    $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function AssertControlHeight([string]$name, [System.Windows.Automation.ControlType]$type, [double]$maximum) {
    $controls = @(Elements | Where-Object {
        $_.Current.Name -like $name -and $_.Current.ControlType -eq $type
    } | Sort-Object { $_.Current.BoundingRectangle.Top })
    if ($controls.Count -eq 0) { throw "No UI Automation control '$name'" }
    $height = $controls[0].Current.BoundingRectangle.Height
    if ($height -gt $maximum) { throw "Control '$name' stretched to $height px; expected no more than $maximum px" }
}
function AssertRunning([string]$step) {
    $app.Refresh()
    if ($app.HasExited) { throw "Desktop exited during $step`: $($stderr.GetAwaiter().GetResult())" }
}
function AssertHorizontalFit([int]$width, [string]$state, [string[]]$actions = @('Add supplier', 'Add line', 'Create order', 'Record payment', 'Mark received', 'Cancel order')) {
    $origin = New-Object PosNative+Point
    [PosNative]::ClientToScreen($app.MainWindowHandle, [ref]$origin) | Out-Null
    $controls = @(Elements | Where-Object {
        $bounds = $_.Current.BoundingRectangle
        $bounds.Width -gt 0 -and $bounds.Height -gt 0 -and
        $bounds.Left -ge ($origin.X + 220) -and $bounds.Top -ge ($origin.Y + 80)
    })
    if ($controls.Count -eq 0) { throw "No Purchasing controls to inspect in $state" }
    $maximumRight = ($controls | ForEach-Object { $_.Current.BoundingRectangle.Right } | Measure-Object -Maximum).Maximum
    if ($maximumRight -gt ($origin.X + $width - 16)) { throw "Purchasing horizontal overflow in $state`: right=$maximumRight, client right=$($origin.X + $width)" }
    foreach ($name in $actions) {
        if (-not (HasName $name)) { throw "Missing horizontally reachable '$name' in $state" }
    }
    $proof.Add([pscustomobject]@{ check = 'Horizontal fit'; state = $state; width = $width; controls = $controls.Count; rightmost = $maximumRight - $origin.X; clientRight = $width; actions = $actions; result = 'All exposed Purchasing controls fit inside the client with a 16px right inset; required actions present' })
}

try {
    $proof.Add([pscustomobject]@{
        binary = $binary
        sha256 = (Get-FileHash $binary -Algorithm SHA256).Hash
        fixture = $Fixture
        data = "Fresh synthetic database; empty reference catalogue verified read-only ($($catalogState.rows) rows; no completion version); no LAN or firewall changes"
    })
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $binary
    $info.UseShellExecute = $false
    $info.RedirectStandardError = $true
    $info.EnvironmentVariables['LOCALAPPDATA'] = $Fixture
    $app = [System.Diagnostics.Process]::Start($info)
    $stderr = $app.StandardError.ReadToEndAsync()
    Start-Sleep -Seconds 3
    AssertRunning 'startup'
    Resize 1280 900
    $fields = Edits
    if ($fields.Count -lt 2) { throw "Expected sign-in edits, found $($fields.Count)" }
    SetEdit $fields[0] 'ui-check'
    SetEdit $fields[1] 'local-smoke-only'
    Press 'Sign in'
    WaitName 'Inventory'

    # Login starts the first catalogue status/seed job. Switch mode immediately
    # on the fresh, unseeded fixture while that work is still in flight.
    Resize 1180 820
    Press 'Purchasing'
    WaitName 'Purchase orders & suppliers'
    if (-not (HasName 'Catalogue loading*')) { throw 'The empty-fixture catalogue loading state was not visible before the mode switch.' }
    InvokeButtonNow 'Purchase orders & suppliers'
    Start-Sleep -Milliseconds 200
    AssertRunning 'the loading-time Purchasing mode switch'
    AssertHorizontalFit 1180 'Loading 1180x820'
    Capture 'expiry-purchasing-loading-1180x820.png' 1180 820
    Resize 1280 900
    AssertHorizontalFit 1280 'Loading 1280x900'
    Capture 'expiry-purchasing-loading-1280x900.png' 1280 900
    $proof.Add([pscustomobject]@{ check = 'Catalogue loading'; loadingVisible = $true; result = 'Switched to Purchase orders & suppliers while the fresh empty-catalogue fixture was loading; desktop remained alive at 1180x820 and 1280x900' })

    WaitName 'Catalogue ready*' 300
    AssertRunning 'catalogue completion'
    AssertHorizontalFit 1280 'Ready 1280x900'
    Capture 'expiry-purchasing-ready-1280x900.png' 1280 900
    AssertControlHeight 'Catalogue ready*' ([System.Windows.Automation.ControlType]::Text) 72
    AssertControlHeight 'Add line' ([System.Windows.Automation.ControlType]::Button) 72
    AssertControlHeight 'Create order' ([System.Windows.Automation.ControlType]::Button) 72
    Resize 1180 820
    AssertHorizontalFit 1180 'Ready 1180x820'
    Capture 'expiry-purchasing-ready-1180x820.png' 1180 820
    AssertControlHeight 'Catalogue ready*' ([System.Windows.Automation.ControlType]::Text) 72
    AssertControlHeight 'Add line' ([System.Windows.Automation.ControlType]::Button) 72
    AssertControlHeight 'Create order' ([System.Windows.Automation.ControlType]::Button) 72
    $proof.Add([pscustomobject]@{ check = 'Catalogue ready'; result = 'Ready state rendered at both target sizes; status, PO Add line and Create order controls each stayed at or below 72px high' })

    # Exercise the other transition with a focused search request in flight.
    Resize 1280 900
    InvokeButtonNow 'Purchase bill'
    Start-Sleep -Milliseconds 250
    AssertHorizontalFit 1280 'Purchase bill 1280x900' @('Clear form', 'Post purchase bill', 'Refresh')
    Capture 'expiry-purchasing-bill-1280x900.png' 1280 900
    Resize 1180 820
    AssertHorizontalFit 1180 'Purchase bill 1180x820' @('Clear form', 'Post purchase bill', 'Refresh')
    Capture 'expiry-purchasing-bill-1180x820.png' 1180 820
    Resize 1280 900
    $fields = Edits
    if ($fields.Count -lt 4) { throw "Expected invoice, date, notes and catalogue edits; found $($fields.Count)" }
    ClickEdit $fields[3]
    SetEdit $fields[3] 'Paracetamol'
    $searchLoading = $false
    try { WaitName '*searching catalogue*' 3; $searchLoading = $true } catch { }
    InvokeButtonNow 'Purchase orders & suppliers'
    Start-Sleep -Milliseconds 200
    AssertRunning 'the focused-search mode switch'
    InvokeButtonNow 'Purchase bill'
    Start-Sleep -Milliseconds 200
    AssertRunning 'returning to Purchase bill'
    $proof.Add([pscustomobject]@{
        check = 'Focused search mode switch'
        searchLoadingObserved = $searchLoading
        result = 'Switched away from the focused search and back without a crash'
    })
} catch {
    $proof.Add([pscustomobject]@{ error = $_.Exception.Message; stack = $_.ScriptStackTrace })
    throw
} finally {
    if ($app -and -not $app.HasExited) {
        $app.CloseMainWindow() | Out-Null
        if (-not $app.WaitForExit(30000)) {
            $app.Kill()
            $app.WaitForExit()
            $proof.Add([pscustomobject]@{ closure = 'Forced after 30-second graceful-close timeout' })
        }
    }
    if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot 'expiry-purchasing-scroll-desktop-stderr.txt') }
    $proof | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 (Join-Path $CaptureRoot 'expiry-purchasing-scroll-proof.json')
}
$proof | ConvertTo-Json -Depth 6
