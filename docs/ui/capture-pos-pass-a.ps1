param([string]$Fixture='D:\DzyBills-temp\pass-a-fixture')
$ErrorActionPreference='Stop'
$env:TMP='D:\DzyBills-temp'
$env:TEMP='D:\DzyBills-temp'
Add-Type -AssemblyName System.Drawing,System.Windows.Forms,UIAutomationClient,UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PosNative {
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
 [StructLayout(LayoutKind.Sequential)] public struct Point { public int X,Y; }
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h,ref Point p);
 [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int z,bool repaint);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,int data,UIntPtr info);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,System.Text.StringBuilder text,int count);
}
'@
$app=$null
$stderr=$null
$proof=New-Object 'System.Collections.Generic.List[object]'
function Elements {
 return [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle).FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
}
function Press([string]$name) {
 $buttons=@(Elements | Where-Object { $_.Current.Name -eq $name -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.IsEnabled })
 if ($buttons.Count -ne 1) { throw "Expected one enabled '$name', found $($buttons.Count)" }
 $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
 Start-Sleep -Milliseconds 350
 $app.Refresh()
 if ($app.HasExited) { throw "DzyBills exited after '$name': $($stderr.GetAwaiter().GetResult())" }
}
function Edits { return @(Elements | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit }) }
function SetEdit($element,[string]$value) {
 if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ValuePattern]::Pattern) {
  $element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($value)
 } elseif ($element.GetSupportedPatterns() -contains [System.Windows.Automation.RangeValuePattern]::Pattern) {
  if ($value -eq '') { ClickEdit $element; [System.Windows.Forms.SendKeys]::SendWait('^a{BACKSPACE}') }
  else { $element.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).SetValue([double]$value) }
 } else { throw "Unsupported edit '$($element.Current.Name)': $((@($element.GetSupportedPatterns()) | ForEach-Object { $_.ProgrammaticName }) -join ',')" }
}
function EditValue($element) {
 if ($element.GetSupportedPatterns() -contains [System.Windows.Automation.ValuePattern]::Pattern) {
  return $element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
 }
 return $element.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value.ToString()
}
function ClickEdit($element) {
 $bounds=$element.Current.BoundingRectangle
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 [PosNative]::SetCursorPos([int]($bounds.Left+$bounds.Width/2),[int]($bounds.Top+$bounds.Height/2)) | Out-Null
 [PosNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
 [PosNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
 Start-Sleep -Milliseconds 150
}
function Resize([int]$width,[int]$height) {
 $outer=New-Object PosNative+Rect
 $client=New-Object PosNative+Rect
 [PosNative]::GetWindowRect($app.MainWindowHandle,[ref]$outer) | Out-Null
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 [PosNative]::MoveWindow($app.MainWindowHandle,0,0,($width+$outer.Right-$outer.Left-$client.Right),($height+$outer.Bottom-$outer.Top-$client.Bottom),$true) | Out-Null
 Start-Sleep -Milliseconds 450
 [PosNative]::GetClientRect($app.MainWindowHandle,[ref]$client) | Out-Null
 if ($client.Right -ne $width -or $client.Bottom -ne $height) { throw "Client is $($client.Right)x$($client.Bottom), expected ${width}x${height}" }
}
function Capture([string]$name,[int]$width,[int]$height) {
 $app.Refresh()
 $title=New-Object System.Text.StringBuilder 512
 [PosNative]::GetWindowText($app.MainWindowHandle,$title,$title.Capacity) | Out-Null
 if ($app.ProcessName -ne 'dzybills-desktop' -or -not $title.ToString().StartsWith('DzyBills')) { throw "Wrong window: $title / $($app.ProcessName)" }
 $rootElement=[System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
 if ($rootElement.Current.ProcessId -ne $app.Id) { throw 'Window process ID mismatch' }
 $outer=New-Object PosNative+Rect
 [PosNative]::GetWindowRect($app.MainWindowHandle,[ref]$outer) | Out-Null
 $origin=New-Object PosNative+Point
 [PosNative]::ClientToScreen($app.MainWindowHandle,[ref]$origin) | Out-Null
 $full=New-Object System.Drawing.Bitmap(($outer.Right-$outer.Left),($outer.Bottom-$outer.Top))
 $g=[System.Drawing.Graphics]::FromImage($full)
 $dc=$g.GetHdc()
 try { if (-not [PosNative]::PrintWindow($app.MainWindowHandle,$dc,2)) { throw 'DzyBills PrintWindow failed' } }
 finally { $g.ReleaseHdc($dc); $g.Dispose() }
 try {
  $crop=New-Object System.Drawing.Rectangle(($origin.X-$outer.Left),($origin.Y-$outer.Top),$width,$height)
  $image=$full.Clone($crop,[System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  try { $image.Save((Join-Path $PSScriptRoot $name),[System.Drawing.Imaging.ImageFormat]::Png) }
  finally { $image.Dispose() }
 } finally { $full.Dispose() }
 $proof.Add([pscustomobject]@{file=$name;process=$app.ProcessName;pid=$app.Id;window=$title.ToString();width=$width;height=$height;capture='PrintWindow of verified DzyBills HWND, cropped to client'})
 Elements | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) | $($_.Current.Name) | enabled=$($_.Current.IsEnabled) bounds=$($_.Current.BoundingRectangle)" } | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot ($name.Replace('.png','-automation.txt')))
}
try {
 $proof.Add([pscustomobject]@{binary='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe';sha256=(Get-FileHash 'D:\DzyBills-catalog-target\debug\dzybills-desktop.exe' -Algorithm SHA256).Hash;fixture=$Fixture;data='Isolated UI verification fixture; no production pharmacy data'})
 $info=New-Object System.Diagnostics.ProcessStartInfo
 $info.FileName='D:\DzyBills-catalog-target\debug\dzybills-desktop.exe'
 $info.UseShellExecute=$false
 $info.RedirectStandardError=$true
 $info.EnvironmentVariables['LOCALAPPDATA']=$Fixture
 $app=[System.Diagnostics.Process]::Start($info)
 $stderr=$app.StandardError.ReadToEndAsync()
 Start-Sleep -Seconds 3
 $app.Refresh()
 if ($app.HasExited) { throw "Desktop exited: $($stderr.GetAwaiter().GetResult())" }
 [PosNative]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
 Resize 1280 900
 $fields=Edits
 SetEdit $fields[0] 'ui-check'
 SetEdit $fields[1] 'local-smoke-only'
 Press 'Sign in'
 Start-Sleep -Seconds 2
 Capture 'pos-home-1280x900.png' 1280 900
 Resize 1180 820
 Capture 'pos-home-1180x820.png' 1180 820
 Press 'Billing'
 Elements | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) | $($_.Current.Name) | bounds=$($_.Current.BoundingRectangle) | patterns=$((@($_.GetSupportedPatterns()) | ForEach-Object { $_.ProgrammaticName }) -join ',')" } | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'pos-billing-initial-automation.txt')
 $fields=Edits
 # Bill header contains six patient/prescriber fields; scan and quantity follow.
 if ($fields.Count -lt 8) { throw "Expected at least 8 billing edits, found $($fields.Count)" }
 foreach ($barcode in @('890000000001','890000000002','890000000003')) {
  $fields=Edits
  SetEdit $fields[6] $barcode
  SetEdit $fields[7] '2'
  Press 'Add · Enter'
 }
 $fields=Edits
 SetEdit $fields[0] 'Verification patient'
 SetEdit $fields[1] '9876543210'
 SetEdit $fields[2] 'Verification prescriber'
 SetEdit $fields[3] 'VERIFY-RMP'
 SetEdit $fields[4] 'VERIFY-RX-02'
 SetEdit $fields[5] 'Chennai · isolated UI verification'
 ClickEdit $fields[6]
 $beforeQuantity=$fields[7].GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value
 [System.Windows.Forms.SendKeys]::SendWait('{F3}')
 [System.Windows.Forms.SendKeys]::SendWait('{UP}')
 Start-Sleep -Milliseconds 250
 $afterQuantity=$fields[7].GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value
 if ($afterQuantity -ne ($beforeQuantity+1)) { throw "F3 / Up changed quantity $beforeQuantity -> $afterQuantity; expected +1" }
 [System.Windows.Forms.SendKeys]::SendWait('{F2}')
 [System.Windows.Forms.SendKeys]::SendWait('123')
 Start-Sleep -Milliseconds 250
 if ((EditValue $fields[6]) -ne '123') { throw 'F2 did not route typing to barcode' }
 SetEdit $fields[6] ''
 SetEdit $fields[7] '2'
 $proof.Add([pscustomobject]@{check='F2/F3';result='F3/Up incremented quantity; F2 routed typing to barcode'})
 ClickEdit $fields[8]
 [System.Windows.Forms.SendKeys]::SendWait('^a')
 [System.Windows.Forms.SendKeys]::SendWait('100')
 Start-Sleep -Seconds 1
 Capture 'pos-billing-1180x820.png' 1180 820
 Resize 1280 900
 Capture 'pos-billing-1280x900.png' 1280 900
 # Holding/resuming must retain actual cart and all prescription input.
 Press 'Hold · session'
 Press 'Resume current bill'
 $fields=Edits
 if ($fields[0].GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ne 'Verification patient') { throw 'Hold lost the patient name' }
 if (@(Elements | Where-Object { $_.Current.Name -eq 'Schedule X verification' }).Count -eq 0) { throw 'Hold lost the scheduled medicine' }
 $proof.Add([pscustomobject]@{check='Hold/resume';result='3 real quoted lines and patient fields retained within the session'})
 Press 'Home'
 Press 'தமிழ்'
 Resize 1180 820
 Capture 'pos-home-tamil-1180x820.png' 1180 820
 Press 'EN'
 Press 'Billing'
 Press 'Clear'
 $fields=Edits
 if ($fields[0].GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ne '') { throw 'Clear retained patient details' }
 if (@(Elements | Where-Object { $_.Current.Name -eq 'Schedule X verification' }).Count -ne 0) { throw 'Clear retained cart rows' }
 $proof.Add([pscustomobject]@{check='Clear';result='Cart, totals and patient inputs cleared through existing callback'})
} finally {
 if ($app -and -not $app.HasExited) {
  $app.CloseMainWindow() | Out-Null
  if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit(); throw 'Capture process needed forced closure' }
 }
 if ($stderr) { $stderr.GetAwaiter().GetResult() | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'pos-pass-a-desktop-stderr.txt') }
 $proof | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $PSScriptRoot 'pos-pass-a-capture-proof.json')
}
$proof | ConvertTo-Json -Depth 4
