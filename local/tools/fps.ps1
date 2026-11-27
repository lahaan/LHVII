# The frame rate of a run from the line every build prints once a second (log target victory_gpu::host at info):
# five-second pieces from 30 s after the world begins (the first of three lines in a row with 600 draws a frame or
# more), and their median; the steady stretch (pieces 2-10) and the late stretch (pieces 22 on) apart.
#   .\fps.ps1 [<run log>]      (the newest log if none is given)
param([string]$Log)
if (-not $Log) { $Log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName }
$rate = @(); $run = 0; $start = $null; $prevT = $null
foreach ($s in (Get-Content $Log)) {
    if ($s -match '^(\S+?)Z\s+INFO victory_gpu::host: ([\d.]+) fps, [\d.]+ ms/frame .*?, (\d+) draws/frame') {
        $t = [datetime]::Parse($Matches[1], $null, 'AssumeUniversal'); $f = [double]$Matches[2]; $d = [int]$Matches[3]
        if (-not $start) { if ($d -ge 600) { $run++ } else { $run = 0 }; if ($run -ge 3) { $start = $t.AddSeconds(-2) } }
        if ($prevT) { $dt = ($t - $prevT).TotalSeconds; $rate += , @($t, ($f * $dt), $dt) }
        $prevT = $t
    }
}
if (-not $start) { "no world in $(Split-Path $Log -Leaf) (or no frame-rate lines: VICTORY_LOG needs victory_gpu::host=info)"; return }
$from = $start.AddSeconds(30); $pieces = @{}
foreach ($r in $rate) { if ($r[0] -gt $from -and $r[2] -lt 10) { $k = [int][math]::Floor(($r[0] - $from).TotalSeconds / 5); if (-not $pieces[$k]) { $pieces[$k] = @(0.0, 0.0) }; $pieces[$k][0] += $r[1]; $pieces[$k][1] += $r[2] } }
$fps = @($pieces.Keys | Sort-Object | ForEach-Object { [math]::Round($pieces[$_][0] / [math]::Max(0.001, $pieces[$_][1]), 1) })
$mid = { param($a) if ($a.Count) { ($a | Sort-Object)[[int][math]::Floor($a.Count / 2)] } }
"  {0}: per 5 s: {1}" -f (Split-Path $Log -Leaf), ($fps -join ' ')
"  median {0}; steady (pieces 2-10) {1}; late (pieces 22 on) {2}; {3} pieces" -f (& $mid $fps), (& $mid @($fps | Select-Object -Skip 2 -First 9)), (& $mid @($fps | Select-Object -Skip 22)), $fps.Count
