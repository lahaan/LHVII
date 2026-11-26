# One unattended run of D:\LEONIDA\play.ps1 with extra settings; says whether the GPU device was lost.
# -KeysUntil: the last second a pad press is scripted for (longer for slow starts, as with the debug layer).
param([string]$Label, [string]$More = '', [int]$WaitSeconds = 210, [string]$Switches = '', [int]$KeysUntil = 120)
if (Get-Process victory -ErrorAction SilentlyContinue) { "victory is already running: not starting a trial"; return }
$keys = (20..$KeysUntil | Where-Object { $_ % 4 -eq 0 } | ForEach-Object { "$($_):Enter" }) -join ','
$cmd = "& 'D:\LEONIDA\play.ps1' $Switches -More @{VICTORY_KEYS='$keys'; $More}"
$began = Get-Date
$p = Start-Process powershell -ArgumentList '-NoProfile', '-Command', $cmd -WindowStyle Minimized -PassThru
$p | Wait-Process -Timeout $WaitSeconds -ErrorAction SilentlyContinue
$alive = -not $p.HasExited
if ($alive) {
    $v = Get-Process victory -ErrorAction SilentlyContinue
    if ($v) {
        $v | ForEach-Object { $null = $_.CloseMainWindow() }
        $v | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
        Get-Process victory -ErrorAction SilentlyContinue | Stop-Process -Force
    }
}
$log = Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Where-Object LastWriteTime -ge $began | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $log) { "${Label}: no log written"; return }
$l = Get-Content $log.FullName
$stamp = { param($s) if ($s -match '^(\S+?)Z ') { [datetime]::Parse($Matches[1], $null, 'AssumeUniversal') } }
$world = $l | Where-Object { $_ -match 'copystat: memory: (\d+) MB private' -and [int]$Matches[1] -gt 15000 } | Select-Object -First 1
$lost = $l | Where-Object { $_ -match ' ERROR .*(device removed|when the host device went)' } | Select-Object -First 1
$last = $l | Where-Object { $_ -match '^\d{4}-' } | Select-Object -Last 1
$inWorld = if ($world) { [int](((& $stamp $(if ($lost) { $lost } else { $last })) - (& $stamp $world)).TotalSeconds) } else { $null }
$verdict = if ($lost) { 'DEVICE LOST' } elseif ($alive) { 'survived (closed by the trial)' } else { 'exited by itself without a device loss' }
# Frames a second over each log interval once in the world (the first 30 s of it left out: loading in).
$fps = @(); $prev = $null
if ($world) {
    $from = (& $stamp $world).AddSeconds(30)
    foreach ($s in $l) {
        if ($s -match 'recording per frame \((\d+) frames\)') {
            $n = [int]$Matches[1]; $t = & $stamp $s
            if ($prev -and $t -gt $from) { $dt = ($t - $prev).TotalSeconds; if ($dt -gt 1 -and $dt -lt 30) { $fps += [math]::Round($n / $dt, 1) } }
            $prev = $t
        }
    }
}
if ($fps.Count) { $sorted = $fps | Sort-Object; "  fps after 30 s in the world, per interval: $($fps -join ' ')  (median $($sorted[[int][math]::Floor($sorted.Count / 2)]))" }
# Processor time: what the submitting thread runs per frame, and the whole process, over the same stretch.
$sub = @(); $all = @(); $calls = @(); $in = $false
if ($world) {
    foreach ($s in $l) {
        if ($s -match '^\d{4}-') { $t = & $stamp $s; if ($t) { $in = $t -gt $from } }
        if (-not $in) { continue }
        if ($s -match 'thread \d+ submitted (\d+\.\d)x/frame: between its submissions [\d.]+ ms \(running ([\d.]+) ms user \+ ([\d.]+) ms kernel.*?in them running ([\d.]+) ms user \+ ([\d.]+) ms kernel' -and [double]$Matches[1] -ge 5) {
            $sub += [double]$Matches[2] + [double]$Matches[3] + [double]$Matches[4] + [double]$Matches[5]
        }
        if ($s -match 'the process ran (\d+) ms user \+ (\d+) ms kernel') { $all += [int]$Matches[1] + [int]$Matches[2] }
        if ($s -match 'recording per frame \(\d+ frames\): (\d+) list calls ([\d.]+) ms') { $calls += [double]$Matches[2] / [math]::Max(1, [int]$Matches[1]) * 1000 }
    }
}
$mid = { param($a) if ($a.Count) { ($a | Sort-Object)[[int][math]::Floor($a.Count / 2)] } }
if ($sub.Count) { "  medians per frame: submitting thread runs {0:N1} ms; whole process {1:N0} ms; a list call costs {2:N1} us ({3} intervals)" -f (& $mid $sub), (& $mid $all), (& $mid $calls), $sub.Count }
$card = $l | Where-Object { $_ -match 'the card: (\d+) MB in use of a budget of (\d+) MB' } | Select-Object -Last 1
if ($card -match 'passes that made none for lack of room: (\d+); the card: (\d+) MB in use of a budget of (\d+) MB') { "  card at the end: $($Matches[2]) of $($Matches[3]) MB; passes without room: $($Matches[1])" }
"${Label}: $verdict; world reached: $([bool]$world); seconds in the world: $inWorld; log $($log.Name)"
