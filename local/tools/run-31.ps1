# 2026-11-30: texture eviction under a lowered budget, the new rule (only copies that table slots alone show are taken,
# grey for what waits) against the old one (VICTORY_EVICT=all: every slot, black). Lean build, the newer save's copy,
# the camera turned every 15 s so that new textures are asked for; pictures in tools\shots\evict-<run>-<s>.png.
param([int]$BudgetMb = 3000, [string[]]$Runs = @('rule', 'all'), [string]$Out = 'D:\LEONIDA\tools\run-31.txt', [string]$Data = 'data-new', [int]$Wait = 330)
$then = (0..9 | ForEach-Object { '{0}:2:{1}:0' -f (175 + 15 * $_), $(if ($_ % 2) { -18 } else { 18 }) }) -join '+'
$log = "VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,warn'"
Set-Content $Out "started $(Get-Date -Format HH:mm:ss), budget $BudgetMb MB" -Encoding utf8
foreach ($name in $Runs) {
    $more = "VICTORY_DATA_DIR='D:\LEONIDA\tools\$Data'; $log; VICTORY_TEXTURE_BUDGET_MB='$BudgetMb'; VICTORY_SIZE_LINE_S='10'"
    if ($name -eq 'all') { $more += "; VICTORY_EVICT='all'" }
    if ($name -eq 'off') { $more += "; VICTORY_EVICT='0'" }
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label "evict-$name" -Switches '-Build lean' -WaitSeconds $Wait -Mouse "-At 150 -Seconds 2 -Dx 20 -Then $then" -Shots '170,200,230,260,290,320' -More $more
    Add-Content $Out "`n=== $name $(Get-Date -Format HH:mm:ss)" -Encoding utf8
    Add-Content $Out ($r | Select-Object -Last 3) -Encoding utf8
    $f = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    $s = @(Select-String -Path $f -Pattern 'sizes:')
    foreach ($i in [int]($s.Count / 3), [int]($s.Count * 2 / 3), ($s.Count - 1)) {
        if ($i -ge 0 -and $i -lt $s.Count) {
            $l = $s[$i].Line
            $pick = foreach ($p in '\bused=\d+', 'weighed=\d+', '\bline=\d+', 'full_for_eviction=\w+', 'held for room=\d+', 'passes without room since=\d+ total=\d+', 'evict picked total=\d+ \d+ MB', 'let go since=\d+ \d+ MB total=\d+ \d+ MB', 'came back since=\d+ \d+ MB total=\d+ \d+ MB', 'slots nulled total=\d+', 'given up total=\d+[^;|]*') { [regex]::Match($l, $p).Value }
            Add-Content $Out ("  sizes {0}: {1}" -f $l.Substring(11, 8), ($pick -join '; ')) -Encoding utf8
        }
    }
    Add-Content $Out (Select-String -Path $f -Pattern ' ERROR |unhandled exception|0x887A0005|0x887A0007' | Select-Object -First 3 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(300, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out "  log: $f" -Encoding utf8
}
Add-Content $Out "`ndone $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $Out
