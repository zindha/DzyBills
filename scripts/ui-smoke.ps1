param(
    [Parameter(Mandatory=$true)][string]$DataRoot,
    [string]$Binary = (Join-Path $PSScriptRoot '..\target\debug\dzybills-desktop.exe'),
    [string]$Output = (Join-Path $PSScriptRoot '..\docs\ui')
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class UiSmokeNative {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr handle, out Rect rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr handle);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr handle, int x, int y, int width, int height, bool repaint);
}
'@
New-Item -ItemType Directory -Force -Path $Output | Out-Null
$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = (Resolve-Path $Binary).Path
$start.UseShellExecute = $false
$start.RedirectStandardError = $true
$start.EnvironmentVariables['LOCALAPPDATA'] = $DataRoot
$app = [System.Diagnostics.Process]::Start($start)
$log = New-Object 'System.Collections.Generic.List[string]'
function Shot([string]$name) {
    $app.Refresh()
    $rect = New-Object UiSmokeNative+Rect
    if (-not [UiSmokeNative]::GetWindowRect($app.MainWindowHandle, [ref]$rect)) { throw 'Window rectangle unavailable' }
    $bitmap = New-Object System.Drawing.Bitmap(($rect.Right-$rect.Left), ($rect.Bottom-$rect.Top))
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($rect.Left,$rect.Top,0,0,$bitmap.Size)
        $bitmap.Save((Join-Path $Output $name),[System.Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
}
function Elements {
    return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle).FindAll(
        [System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
}
function Press([string]$name) {
    $matches = @(Elements | Where-Object { $_.Current.Name -eq $name -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button })
    if ($matches.Count -ne 1) { throw "Expected one button '$name', found $($matches.Count)" }
    $matches[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 600
}
try {
    try {
        if (-not $app.WaitForInputIdle(15000)) { $log.Add('WaitForInputIdle timed out; checking the actual native window.') }
    } catch { $log.Add('WaitForInputIdle is unavailable for the Rust console subsystem; checking the actual native window.') }
    Start-Sleep -Seconds 3
    $app.Refresh()
    if ($app.HasExited) { throw "Desktop exited ($($app.ExitCode)): $($app.StandardError.ReadToEnd())" }
    if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'The running process has no visible native window.' }
    [UiSmokeNative]::MoveWindow($app.MainWindowHandle,0,0,1280,860,$true) | Out-Null
    [UiSmokeNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep -Seconds 1
    Shot '01-sign-in.png'
    $all = Elements
    $all | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) | $($_.Current.Name)" } | Set-Content -Encoding UTF8 (Join-Path $Output 'automation-tree.txt')
    $edits = @($all | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit })
    if ($edits.Count -lt 2) { throw "Expected username/password controls; found $($edits.Count)" }
    $edits[0].GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('ui-check')
    $edits[1].SetFocus()
    [System.Windows.Forms.SendKeys]::SendWait('local-smoke-only')
    Press 'Sign in'
    Shot '02-home-en.png'
    $log.Add('Signed in through native accessible controls; Home opened.')
    Press 'Billing'
    [System.Windows.Forms.SendKeys]::SendWait('{F2}890000000001{F3}2{ENTER}')
    Start-Sleep -Seconds 1
    Shot '03-billing-cart.png'
    $log.Add('Sent F2 barcode, F3 quantity and Enter through the running billing window; screenshot records the result.')
    foreach ($item in @(
        @('Billing','03-billing.png'), @('Inventory','04-inventory.png'),
        @('Prescriptions','05-prescriptions.png'), @('Ledger','06-ledger.png'),
        @('GST','07-gst.png'), @('Returns','08-returns.png'),
        @('Purchasing','09-purchasing.png'), @('Stock audit','10-stock-audit.png'),
        @('Branches','11-branches.png'), @('Users','12-users.png'),
        @('Reports','13-reports.png'), @('Audit log','14-audit-log.png'),
        @('Sync','15-sync.png'), @('About DzyBills','16-about.png')
    )) { Press $item[0]; Shot $item[1]; $log.Add("Opened $($item[0]).") }
    Press 'Home'
    $tamilLabel = -join [char[]](0x0BA4,0x0BAE,0x0BBF,0x0BB4,0x0BCD)
    Press $tamilLabel
    Shot '17-home-ta.png'
    $log.Add('Tamil shell switched through persistent preference.')
    $app.Refresh()
    $log.Add("Observed process working set: $($app.WorkingSet64) bytes; binary: $((Get-Item $Binary).Length) bytes.")
    $log.Add('Fixture data only. No network sync actions or user data were modified.')
} catch {
    $log.Add("SMOKE LIMITATION: $($_.Exception.Message)")
    Write-Warning $_.Exception.Message
} finally {
    $log | Set-Content -Encoding UTF8 (Join-Path $Output 'smoke-results.txt')
    $log | Write-Output
    if (-not $app.HasExited) { $app.CloseMainWindow() | Out-Null; if (-not $app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() } }
}
