# After a run that altaff.ps1 flipped between two states: the frame rate in each state, from the frame-rate line
# every build prints once a second (victory_gpu::host at info), the first two seconds after each flip left out;
# for the steady stretch (40-90 s after the world begins), the late stretch (140 s on) and all of it from 30 s.
#   .\altfps.ps1 [<run log>] [-Phases <file written by altaff.ps1>]
param([string]$Log, [string]$Phases = 'D:\LEONIDA\tools\altaff-last.txt')
if (-not $Log) { $Log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName }
$flips = @(Get-Content $Phases | Where-Object { $_ -notmatch '^#' -and $_ } | ForEach-Object { $x = $_ -split ' '; , @([datetime]::Parse($x[0], $null, 'RoundtripKind').ToUniversalTime(), $x[1]) })
$lines = @(); $run = 0; $start = $null
foreach ($s in (Get-Content $Log)) {
    if ($s -match '^(\S+?)Z\s+INFO victory_gpu::host: ([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame') {
        $t = [datetime]::Parse($Matches[1] + 'Z', $null, 'RoundtripKind').ToUniversalTime(); $d = [int]$Matches[4]
        if (-not $start) { if ($d -ge 600) { $run++ } else { $run = 0 }; if ($run -ge 3) { $start = $t.AddSeconds(-2) } }
        $lines += , @($t, [double]$Matches[2])
    }
}
if (-not $start) { "no world in the log"; return }
$sum = @{}
foreach ($ln in $lines) {
    $t = $ln[0]; $since = ($t - $start).TotalSeconds
    if ($since -lt 30) { continue }
    $flip = $null; foreach ($f in $flips) { if ($f[0] -le $t) { $flip = $f } else { break } }
    if (-not $flip -or ($t - $flip[0]).TotalSeconds -lt 2.2) { continue }
    foreach ($part in @('all'; if ($since -ge 40 -and $since -lt 90) { 'steady' }; if ($since -ge 140 -and $since -lt 250) { 'late' }; if ($since -ge 250) { 'tail' })) {
        $k = "$part $($flip[1])"; if (-not $sum[$k]) { $sum[$k] = New-Object System.Collections.Generic.List[double] }; $sum[$k].Add($ln[1])
    }
}
"  $(Get-Content $Phases -TotalCount 1)"
foreach ($part in 'steady', 'late', 'tail', 'all') {
    $a = $sum["$part A"]; $b = $sum["$part B"]
    if ($a -and $b) { "  {0,-6}: A {1:N2} fps ({2} s)   B {3:N2} fps ({4} s)   A/B {5:N3}" -f $part, ($a | Measure-Object -Average).Average, $a.Count, ($b | Measure-Object -Average).Average, $b.Count, (($a | Measure-Object -Average).Average / ($b | Measure-Object -Average).Average) }
}
