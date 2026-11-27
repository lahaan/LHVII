# Reads the "A/B phase" lines of a run made with VICTORY_AB='<s>,<SWITCH>[,<SWITCH>]' (log target victory_gpu::ab):
# for each switch, the frame time with it on over the frame time with it off, cycle by cycle (a cycle = all the
# combinations once, so both sides are of the same scene), as the median of the cycles' ratios: below 1 = faster on.
# Cycles are also split by draws a frame (under 2,500: the steady stretch and streaming; from 2,500: the late one).
#   .\ab.ps1 [<run log>] [-Skip 3]     (the first cycles left out: loading in)
param([string]$Log, [int]$Skip = 2)
if (-not $Log) { $Log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName }
$ph = @(); $names = @{}
foreach ($s in (Select-String -Path $Log -Pattern 'A/B phase (\d+) bits (\d+) on \[([^\]]*)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws')) {
    $g = $s.Matches[0].Groups
    $ph += [pscustomobject]@{ at = [datetime]::Parse(($s.Line -split 'Z')[0]); n = [int]$g[1].Value; bits = [int]$g[2].Value; frames = [int]$g[4].Value; mean = [double]$g[5].Value; median = [double]$g[6].Value; draws = [int]$g[8].Value }
    $on = @($g[3].Value -split ' ' | Where-Object { $_ })
    if ($on.Count -eq 1) { $names[[int]$g[2].Value] = $on[0] }
}
if (-not $ph.Count) { "no A/B lines in $(Split-Path $Log -Leaf)"; return }
$k = [math]::Max(1, [int][math]::Ceiling([math]::Log(($ph.bits | Measure-Object -Maximum).Maximum + 1, 2)))
$size = [int][math]::Pow(2, $k)
$mid = { param($a) $a = @($a | Sort-Object); if ($a.Count) { $a[[int][math]::Floor($a.Count / 2)] } }
"  $(Split-Path $Log -Leaf): $($ph.Count) phases, $k switch(es); world phases have 600+ draws"
$world = ($ph | Where-Object { $_.draws -ge 600 } | Select-Object -First 1).at
$cycles = $ph | Where-Object { $_.draws -ge 600 -and $_.frames -ge 8 } | Group-Object { [int][math]::Floor($_.n / $size) } | Where-Object { $_.Count -eq $size } | Select-Object -Skip $Skip
for ($b = 0; $b -lt $k; $b++) {
    $mask = [int][math]::Pow(2, $b); $name = if ($names[$mask]) { $names[$mask] } else { "switch $b" }
    $rows = foreach ($c in $cycles) {
        $on = ($c.Group | Where-Object { $_.bits -band $mask } | Measure-Object mean -Average).Average
        $off = ($c.Group | Where-Object { -not ($_.bits -band $mask) } | Measure-Object mean -Average).Average
        $onM = ($c.Group | Where-Object { $_.bits -band $mask } | Measure-Object median -Average).Average
        $offM = ($c.Group | Where-Object { -not ($_.bits -band $mask) } | Measure-Object median -Average).Average
        [pscustomobject]@{ since = (($c.Group | Select-Object -First 1).at - $world).TotalSeconds; r = $on / $off; rm = $onM / $offM; draws = ($c.Group | Measure-Object draws -Average).Average; on = $on; off = $off }
    }
    $lo = @($rows | Where-Object { $_.draws -lt 2500 }); $hi = @($rows | Where-Object { $_.draws -ge 2500 })
    $fmt = { param($set) if ($set.Count) { "{0:N3} (of medians {1:N3}; {2} cycles; on {3:N1} / off {4:N1} ms)" -f (& $mid $set.r), (& $mid $set.rm), $set.Count, ($set.on | Measure-Object -Average).Average, ($set.off | Measure-Object -Average).Average } else { '-' } }
    "  {0}: on/off frame time, all {1}" -f $name, (& $fmt @($rows))
    "      under 2,500 draws {0}" -f (& $fmt $lo)
    "      by time in the world: 35-95 s {0}" -f (& $fmt @($rows | Where-Object { $_.since -ge 35 -and $_.since -lt 95 }))
    "                            95-150 s {0}" -f (& $fmt @($rows | Where-Object { $_.since -ge 95 -and $_.since -lt 150 }))
    "                            150 s on {0}" -f (& $fmt @($rows | Where-Object { $_.since -ge 150 }))
    "      2,500 draws up    {0}" -f (& $fmt $hi)
}
