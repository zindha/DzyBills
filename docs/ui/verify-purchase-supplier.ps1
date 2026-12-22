# Run on an isolated, signed-in fixture with Purchase entry visible and at least one supplier.
param([Parameter(Mandatory)][int]$DesktopPid)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PurchaseWindow {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref System.Drawing.Point point);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int msg, int key, int data);
}
'@ -ReferencedAssemblies System.Drawing
$process = Get-Process -Id $DesktopPid
if ($process.ProcessName -ne 'dzybills-desktop') { throw 'Expected DzyBills desktop fixture' }
$handle = $process.MainWindowHandle
$window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
$combo = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants,
    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::ComboBox))
if (!$combo -or !$combo.Current.IsEnabled) { throw 'Expected an enabled supplier selector' }
$bounds = $combo.Current.BoundingRectangle
$point = [System.Drawing.Point]::new([int]$bounds.Right - 16, [int]($bounds.Top + $bounds.Height / 2))
if (![PurchaseWindow]::ScreenToClient($handle, [ref]$point)) { throw 'Cannot locate selector' }
$shell = New-Object -ComObject WScript.Shell
if ([PurchaseWindow]::GetForegroundWindow() -ne $handle) {
    $shell.SendKeys('%')
    [void]$shell.AppActivate($DesktopPid)
}
function Send-InputMessage($message, $key, $data) {
    if ($process.HasExited) { throw 'Desktop exited during supplier selection' }
    if ([PurchaseWindow]::GetForegroundWindow() -ne $handle) { throw 'Desktop must have focus' }
    if (![PurchaseWindow]::PostMessage($handle, $message, $key, $data)) { throw 'Failed to deliver input' }
    Start-Sleep -Milliseconds 200
}
$xy = $point.X + ($point.Y -shl 16)
Send-InputMessage 512 0 $xy
Send-InputMessage 513 1 $xy
Send-InputMessage 514 0 $xy
if ($process.HasExited -or $combo.Current.BoundingRectangle.Height -le $bounds.Height) {
    throw 'Supplier options failed to open'
}
foreach ($key in 40,13) {
    Send-InputMessage 256 $key 1
    Send-InputMessage 257 $key 0xc0000001
}
if ($process.HasExited -or !$process.Responding -or !$combo.Current.IsEnabled -or
    !$combo.Current.Name -or $combo.Current.BoundingRectangle.Height -ne $bounds.Height) {
    throw 'Expected a selected supplier and a collapsed selector'
}
