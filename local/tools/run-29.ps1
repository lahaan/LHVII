# 2026-11-30: why -FrameGen rendered 17 instead of 22 on the old route. One switch a run:
#   fg        : as it was (presents read now, interval 1)
#   fg-ahead  : VICTORY_FRAMEGEN_AHEAD=1 (presents sent ahead)
#   fg-int0   : VICTORY_FRAMEGEN_INTERVAL=0
#   fg-both   : both
param([string[]]$Runs = @('fg', 'fg-ahead', 'fg-int0', 'fg-both'), [string]$Out = 'D:\LEONIDA\tools\run-29.txt', [string]$Data = 'data-old', [int]$Wait = 385, [string]$Mouse = '')
$set = @{ 'fg' = ''; 'fg-ahead' = "VICTORY_FRAMEGEN_AHEAD='1'"; 'fg-int0' = "VICTORY_FRAMEGEN_INTERVAL='0'"; 'fg-both' = "VICTORY_FRAMEGEN_AHEAD='1'; VICTORY_FRAMEGEN_INTERVAL='0'"; 'taa' = '' }
$log = "VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,victory_gpu::host::allocators=info,victory_hle::modules::fidelityfx=info,victory_hle::remap=info,warn'"
Set-Content $Out "started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
foreach ($name in $Runs) {
    $sw = if ($name -eq 'taa') { '-Build lean' } else { '-Build lean -FrameGen' }
    $a = @{ Label = "$Data-$name"; Switches = $sw; WaitSeconds = $Wait; More = "VICTORY_DATA_DIR='D:\LEONIDA\tools\$Data'; $log; $($set[$name])" }
    if ($Mouse) { $a.Mouse = $Mouse }
    $r = & 'D:\LEONIDA\tools\trial.ps1' @a
    Add-Content $Out "`n=== $name [$($set[$name])] $(Get-Date -Format HH:mm:ss)" -Encoding utf8
    Add-Content $Out ($r | Select-Object -Last 3) -Encoding utf8
    $f = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    $rows = @(Select-String -Path $f -Pattern 'host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*?\), (\d+) draws/frame' | ForEach-Object { $g = $_.Matches[0].Groups; [pscustomobject]@{ fps = [double]$g[1].Value; prep = [double]$g[3].Value; draws = [int]$g[4].Value } })
    $tail = @($rows | Select-Object -Last 24)
    if ($tail.Count) {
        $fs = $tail.fps | Sort-Object; $ps = $tail.prep | Sort-Object; $ds = $tail.draws | Sort-Object
        Add-Content $Out ("  last 120 s: rendered fps median {0}, preparing {1} ms, draws {2}" -f $fs[[int]($fs.Count / 2)], $ps[[int]($ps.Count / 2)], $ds[[int]($ds.Count / 2)]) -Encoding utf8
    }
    Add-Content $Out (Select-String -Path $f -Pattern 'FidelityFX frame generation \(VICTORY_FIDELITYFX_FRAMEGEN\)' | Select-Object -Last 1 | ForEach-Object { '  fg: ' + $_.Line.Substring($_.Line.IndexOf('per second now')) }) -Encoding utf8
    Add-Content $Out (Select-String -Path $f -Pattern 'watchdog   ' | Select-Object -First 1 | ForEach-Object { '  ' + $_.Line.Substring(0, [math]::Min(200, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out (Select-String -Path $f -Pattern ' ERROR |unhandled exception|0x887A0005|0x887A0007|said once|is in flight|one frame a present|Alt\+Enter not' | Select-Object -First 4 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(330, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out "  log: $f" -Encoding utf8
}
Add-Content $Out "`ndone $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $Out
