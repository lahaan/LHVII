# Makes the running game's window borderless and the size of the monitor it is on (borderless full screen), which is
# what the AMD driver's frame generation (AFMF) wants; -Windowed gives it its frame and old place back. Waits up to
# 3 minutes for the window. The picture is stretched to the window by the swap chain, as it is in the window.
# (After scripts\fullscreen.ps1 of trustno1-coder/VIctory-NVIDIA.)
#   .\fullscreen.ps1            borderless full screen
#   .\fullscreen.ps1 -Windowed  a framed window again (1280x720 client, centred)
param([switch]$Windowed)
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FullWin {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO { public int cbSize; public RECT rcMonitor, rcWork; public uint dwFlags; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr h, uint flags);
    [DllImport("user32.dll")] public static extern bool GetMonitorInfo(IntPtr m, ref MONITORINFO i);
    [DllImport("user32.dll", EntryPoint = "SetWindowLongPtrW")] public static extern IntPtr SetWindowLongPtr(IntPtr h, int i, IntPtr v);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool AdjustWindowRect(ref RECT r, uint style, bool menu);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
}
'@
[void][FullWin]::SetProcessDPIAware()
$p = $null
for ($i = 0; $i -lt 180 -and -not $p; $i++) {
    $p = Get-Process victory -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
    if (-not $p) { Start-Sleep 1 }
}
if (-not $p) { 'no game window'; return }
if ($i -gt 0) { Start-Sleep 3 }   # a window that has just appeared: let the title finish with it
$h = $p.MainWindowHandle
$m = [FullWin]::MonitorFromWindow($h, 2)
$info = New-Object FullWin+MONITORINFO
$info.cbSize = [Runtime.InteropServices.Marshal]::SizeOf($info)
[void][FullWin]::GetMonitorInfo($m, [ref]$info)
$r = $info.rcMonitor
if ($Windowed) {
    # WS_OVERLAPPEDWINDOW | WS_VISIBLE; a 1280x720 client area in the middle of the monitor's work area
    $style = 0x10CF0000L
    $w = New-Object FullWin+RECT; $w.Right = 1280; $w.Bottom = 720
    [void][FullWin]::AdjustWindowRect([ref]$w, [uint32]$style, $false)
    $cx = $w.Right - $w.Left; $cy = $w.Bottom - $w.Top; $a = $info.rcWork
    [void][FullWin]::SetWindowLongPtr($h, -16, [IntPtr]$style)
    [void][FullWin]::SetWindowPos($h, [IntPtr]::Zero, $a.Left + (($a.Right - $a.Left - $cx) / 2), $a.Top + (($a.Bottom - $a.Top - $cy) / 2), $cx, $cy, 0x0060)
    "game window framed again: ${cx}x$cy"
    return
}
# WS_POPUP | WS_VISIBLE; SWP_FRAMECHANGED | SWP_SHOWWINDOW
[void][FullWin]::SetWindowLongPtr($h, -16, [IntPtr]0x90000000L)
[void][FullWin]::SetWindowPos($h, [IntPtr]::Zero, $r.Left, $r.Top, $r.Right - $r.Left, $r.Bottom - $r.Top, 0x0060)
[void][FullWin]::SetForegroundWindow($h)
"game window made borderless full screen: $($r.Right - $r.Left)x$($r.Bottom - $r.Top) at $($r.Left),$($r.Top)"
