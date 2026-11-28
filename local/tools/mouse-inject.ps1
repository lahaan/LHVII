# Injects relative mouse motion (SendInput), for testing the mouse look without a hand on the mouse.
#   .\mouse-inject.ps1 -At 150 -Seconds 5 -Dx 25 [-Dy 0] [-EveryMs 10] [-Then '170:6:-25:0']
# Waits -At seconds from its own start, then for -Seconds sends (Dx, Dy) counts every -EveryMs milliseconds.
# -Then: more bursts, each 'at:seconds:dx:dy', separated by + (a comma works only when the value is quoted).
param([int]$At = 5, [double]$Seconds = 3, [int]$Dx = 20, [int]$Dy = 0, [int]$EveryMs = 10, [string]$Then = '')
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class MouseInject {
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit, Size = 40)] struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MOUSEINPUT mi; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    public static uint Move(int dx, int dy) {
        var i = new INPUT[1]; i[0].type = 0; i[0].mi.dx = dx; i[0].mi.dy = dy; i[0].mi.dwFlags = 0x0001;
        return SendInput(1, i, Marshal.SizeOf(typeof(INPUT)));
    }
}
'@
$began = Get-Date
$bursts = @(, @($At, $Seconds, $Dx, $Dy))
if ($Then) { foreach ($b in $Then -split '[,+]') { $p = $b.Trim() -split ':'; $bursts += , @([int]$p[0], [double]$p[1], [int]$p[2], [int]$p[3]) } }
foreach ($b in $bursts) {
    $wait = $b[0] - ((Get-Date) - $began).TotalSeconds
    if ($wait -gt 0) { Start-Sleep -Milliseconds ([int]($wait * 1000)) }
    $until = (Get-Date).AddSeconds($b[1]); $sent = 0
    while ((Get-Date) -lt $until) { $sent += [MouseInject]::Move($b[2], $b[3]); Start-Sleep -Milliseconds $EveryMs }
    "{0:HH:mm:ss} burst at {1} s: {2} moves of ({3},{4}) sent" -f (Get-Date), $b[0], $sent, $b[2], $b[3]
}
