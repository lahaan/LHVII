# 2026-11-30: every measurement still owed for the ports of that night, one after the other (about 1 h 50 min;
# the screen is taken, the game must not be running). Results: tools\run-29.txt, run-31.txt, run-30.txt, soak-30.txt.
#   powershell -ExecutionPolicy Bypass -File D:\LEONIDA\tools\run-all-30.ps1 [-Swap] [-Only fg,evict,ab,soak]
# -Swap first copies the fully merged build (C:\lh\next-target) over the launcher's binaries, keeping the old ones
# as victory.exe.before-30.
param([switch]$Swap, [string[]]$Only = @('fg', 'evict', 'ab', 'soak'))
if (Get-Process victory -ErrorAction SilentlyContinue) { Write-Host 'The game is running: close it first.' -ForegroundColor Yellow; exit 1 }
$t = 'D:\LEONIDA\cool_fox-main\target'
if ($Swap) {
    foreach ($b in 'lean', 'zen2') {
        $new = "C:\lh\next-target\$b\victory.exe"
        if (-not (Test-Path $new)) { Write-Host "No $new" -ForegroundColor Yellow; exit 1 }
        Copy-Item "$t\$b\victory.exe" "$t\$b\victory.exe.before-30" -Force
        Copy-Item $new "$t\$b\victory.exe" -Force
        if (Test-Path "C:\lh\next-target\$b\victory.pdb") { Copy-Item "C:\lh\next-target\$b\victory.pdb" "$t\$b\victory.pdb" -Force }
        Write-Host "swapped in $b ($((Get-Item $new).LastWriteTime.ToString('dd.MM HH:mm')))"
    }
}
$tools = 'D:\LEONIDA\tools'
if ($Only -contains 'fg') { & "$tools\run-29.ps1" -Runs 'fg-ahead', 'fg-int0', 'fg-both' -Out "$tools\run-29b.txt" | Out-Null }
if ($Only -contains 'evict') { & "$tools\run-31.ps1" | Out-Null }
if ($Only -contains 'ab') { & "$tools\run-30.ps1" -Switches 'VICTORY_UPLOAD_POOL', 'VICTORY_COMING_AT_SUBMIT', 'VICTORY_DYNAMIC_BITS', 'VICTORY_DRAW_LEAN', 'VICTORY_WATCH_LEAN', 'VICTORY_REMAP_SAME' | Out-Null }
if ($Only -contains 'soak') { & "$tools\run-soak-new.ps1" -Minutes 30 -Label 'soak-30' -Out "$tools\soak-30.txt" | Out-Null }
Write-Host "done $(Get-Date -Format HH:mm:ss): see run-29b.txt, run-31.txt, run-30.txt, soak-30.txt in $tools"
