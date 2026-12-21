# Saves a picture of the running app's window to the file given, without
# bringing it to the front. Used by app/integration_test/tour_test.dart.
param([string]$out)
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class Win {
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out R r);
 public struct R { public int L, T, Rr, B; } }
"@
[Win]::SetProcessDPIAware() | Out-Null
$h = (Get-Process opentimelapser | Select-Object -First 1).MainWindowHandle
$r = New-Object Win+R; [Win]::GetClientRect($h, [ref]$r) | Out-Null
$bmp = New-Object System.Drawing.Bitmap $r.Rr, $r.B
$g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
[Win]::PrintWindow($h, $dc, 3) | Out-Null; $g.ReleaseHdc($dc)
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
