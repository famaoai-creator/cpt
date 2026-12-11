# cpt's `app-window` backend for Windows: a picture of one window of an app, chosen by its
# process name (as Get-Process gives it, without .exe) and a part of its title, whether it
# is in front or not (PrintWindow with PW_RENDERFULLCONTENT: the window's own picture,
# nothing that covers it).
#
#   powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File windows-app-window.ps1 <process-name> <title-part or ""> <absolute-output.png>
#
# Writes the PNG and prints the window it took: `process<TAB>title<TAB>window-handle` (in
# decimal), in UTF-8. Of the app's visible top-level windows whose title holds the part, it
# takes the largest (a meeting's window over its chat list). Exit 3: no such window. A
# minimized window has no picture: it is passed over. Not tested in CI (no screen there):
# see projects/playground/README.md for the manual check.
param(
    [Parameter(Mandatory = $true)][string]$App,
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Part,
    [Parameter(Mandatory = $true)][string]$Out
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
if (-not $App -or -not [IO.Path]::IsPathRooted($Out)) {
    [Console]::Error.WriteLine('usage: windows-app-window.ps1 <process-name> <title-part or ""> <absolute-output.png>')
    exit 2
}
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class CptAppWindow {
    public delegate bool EnumProc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    public struct Rect { public int L, T, R, B; }
    public static List<IntPtr> Visible() {
        var all = new List<IntPtr>();
        EnumWindows((h, p) => { if (IsWindowVisible(h) && !IsIconic(h)) all.Add(h); return true; }, IntPtr.Zero);
        return all;
    }
}
'@
[void][CptAppWindow]::SetProcessDPIAware()
$best = $null; $bestArea = 0; $bestTitle = ''
foreach ($h in [CptAppWindow]::Visible()) {
    $pid_ = [uint32]0
    [void][CptAppWindow]::GetWindowThreadProcessId($h, [ref]$pid_)
    $process = Get-Process -Id $pid_ -ErrorAction SilentlyContinue
    if (-not $process -or $process.ProcessName -ne $App) { continue }
    $text = New-Object System.Text.StringBuilder 1024
    [void][CptAppWindow]::GetWindowText($h, $text, 1024)
    $title = $text.ToString()
    # A tab or another control character in the title would break the one-line answer.
    if (-not $title -or ($Part -and -not $title.Contains($Part)) -or $title -match '\p{Cc}') { continue }
    $r = New-Object CptAppWindow+Rect
    [void][CptAppWindow]::GetWindowRect($h, [ref]$r)
    $area = [int64]($r.R - $r.L) * ($r.B - $r.T)
    if ($area -gt $bestArea) { $best = $h; $bestArea = $area; $bestTitle = $title; $rect = $r }
}
if (-not $best) {
    [Console]::Error.WriteLine("no window of $App on screen with that title")
    exit 3
}
$bitmap = New-Object System.Drawing.Bitmap ($rect.R - $rect.L), ($rect.B - $rect.T)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$dc = $graphics.GetHdc()
# 2: PW_RENDERFULLCONTENT (Windows 8.1 and later), the picture of windows drawn by the GPU too.
$ok = [CptAppWindow]::PrintWindow($best, $dc, 2)
$graphics.ReleaseHdc($dc)
if (-not $ok) {
    [Console]::Error.WriteLine("PrintWindow could not take the window of $App")
    exit 1
}
$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
[Console]::Out.Write("$App`t$bestTitle`t$([int64]$best)`n")
