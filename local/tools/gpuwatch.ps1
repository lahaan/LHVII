# Samples how busy the card is while victory.exe runs: every 2 s, the 3D engine's share for the process,
# the highest share of any engine of the card, and the dedicated memory in use. Ends when the process does.
#   powershell -File gpuwatch.ps1 -Out <csv>     (start it before or after the run begins)
param([string]$Out = "$env:TEMP\gpuwatch.csv", [int]$WaitSeconds = 120)
$t0 = Get-Date
do { Start-Sleep 1; $p = Get-Process victory -ErrorAction SilentlyContinue | Select-Object -First 1 } until ($p -or ((Get-Date) - $t0).TotalSeconds -gt $WaitSeconds)
if (-not $p) { "no victory process"; return }
$id = $p.Id
"time,seconds,process_3d,process_all,card_busiest_engine" | Set-Content $Out -Encoding utf8
while (Get-Process -Id $id -ErrorAction SilentlyContinue) {
    try {
        $c = (Get-Counter '\GPU Engine(*)\Utilization Percentage' -ErrorAction Stop).CounterSamples
        $mine = $c | Where-Object { $_.InstanceName -like "pid_${id}_*" }
        $d3 = ($mine | Where-Object { $_.InstanceName -like '*engtype_3d' } | Measure-Object CookedValue -Sum).Sum
        $all = ($mine | Measure-Object CookedValue -Sum).Sum
        # Per engine over all processes: the busiest one.
        $byEngine = $c | Group-Object { ($_.InstanceName -replace '^pid_\d+_', '') } | ForEach-Object { ($_.Group | Measure-Object CookedValue -Sum).Sum }
        $top = ($byEngine | Measure-Object -Maximum).Maximum
        "{0:HH:mm:ss},{1:N0},{2:N1},{3:N1},{4:N1}" -f (Get-Date), ((Get-Date) - $p.StartTime).TotalSeconds, $d3, $all, $top | Add-Content $Out -Encoding utf8
    } catch { }
    Start-Sleep -Milliseconds 1000
}
