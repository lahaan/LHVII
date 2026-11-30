# One unattended run of D:\LEONIDA\play.ps1 with extra settings; says whether the GPU device was lost.
# -KeysUntil: the last second a pad press is scripted for (longer for slow starts, as with the debug layer).
# -Spread: runs tools\spread.exe on the process for the whole trial: 'all' gives every thread the whole affinity mask,
#   '1f00=ff00 2000=c000' maps masks (see spread.cpp). -Detail: the log also takes the submitting thread's split
#   (tools\prep.py and at.py read it).
param([string]$Label, [string]$More = '', [int]$WaitSeconds = 210, [string]$Switches = '', [int]$KeysUntil = 120, [string]$Spread = '', [switch]$Detail,
      # -Priority High: the process's priority class, set once it runs.
      [string]$Priority = '',
      # -Alternate '<A pairs>|<B pairs>': thread affinities flipped between two states every six seconds
      # (altaff.ps1; each side is what spread.exe gets to go into that state, B undoing A), and the frame rate in
      # each afterwards (altfps.ps1). Wants the frame-rate lines: use -Detail.
      [string]$Alternate = '',
      # -Shots '120,170,225': pictures of the screen at those seconds after the start (tools\shots\<label>-<s>.png).
      [string]$Shots = '',
      # -CloseWait: seconds the process gets to end by itself after its window is closed (a build that writes a
      # profile at its end needs more), before it is stopped.
      [int]$CloseWait = 15,
      # -MoreKeys '150-158:L,170-180:W': more scripted keys after the Enter presses (VICTORY_KEYS' form; W/A/S/D is the left
      # stick, I/J/K/L the right one, also with a real pad connected since 2026-11-27 evening).
      [string]$MoreKeys = '',
      # -Mouse '-At 152 -Seconds 4 -Dx 20 -Then 168:4:-20:0': injected mouse motion (tools\mouse-inject.ps1's own
      # parameters, seconds counted from the game's start as -Shots counts them; no quotes inside).
      [string]$Mouse = '')
$t0 = Get-Date
while ((Get-Process victory -ErrorAction SilentlyContinue) -and ((Get-Date) - $t0).TotalSeconds -lt 30) { Start-Sleep 2 }
if (Get-Process victory -ErrorAction SilentlyContinue) { "victory is already running: not starting a trial"; return }
# Others (agents that compile in copies of the source) stay off the processors while tools\TRIAL_RUNNING is there;
# a compiler that is already running is waited for, ten minutes at most.
$flag = 'D:\LEONIDA\tools\TRIAL_RUNNING'
Set-Content $flag (Get-Date -Format o)
$t0 = Get-Date
while ((Get-Process rustc, cargo, link, cl -ErrorAction SilentlyContinue) -and ((Get-Date) - $t0).TotalSeconds -lt 600) { Start-Sleep 3 }
Start-Sleep 2
$keys = (20..$KeysUntil | Where-Object { $_ % 4 -eq 0 } | ForEach-Object { "$($_):Enter" }) -join ','
if ($MoreKeys) { $keys = "$keys,$MoreKeys" }
if ($Detail -and $More -notmatch 'VICTORY_LOG') { $More = "VICTORY_LOG='victory_gpu::copystat=info,victory_gpu::host=info,victory_gpu::descriptor=info,victory_gpu::queue=info,victory_gpu::ab=info,victory_gpu::residency=info,victory_hle::remap=info,victory_gpu::list=info,warn'; $More" }
# Trials are of the diagnostics build unless a build is named (the launcher's own default is the lean one).
if ($Switches -notmatch '-Build') { $Switches = "-Build zen2 $Switches" }
# Injected mouse motion comes with no click: the capture, which a click in the picture begins otherwise, is on from the start.
if ($Mouse -and $More -notmatch 'VICTORY_MOUSE_CAPTURE_AT') { $More = "VICTORY_MOUSE_CAPTURE_AT='start'; $More" }
$cmd = "& 'D:\LEONIDA\play.ps1' -NoSaved $Switches -More @{VICTORY_KEYS='$keys'; $More}"
$began = Get-Date
$p = Start-Process powershell -ArgumentList '-NoProfile', '-Command', $cmd -WindowStyle Minimized -PassThru
if ($Spread) {
    $pairs = if ($Spread -eq 'all') { '' } else { $Spread }
    Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command',
        "`$t0 = Get-Date; do { Start-Sleep 1; `$v = Get-Process victory -ErrorAction SilentlyContinue | Select-Object -First 1 } until (`$v -or ((Get-Date) - `$t0).TotalSeconds -gt 120); if (`$v) { & 'D:\LEONIDA\tools\spread.exe' `$v.Id $($WaitSeconds + 30) $pairs > 'D:\LEONIDA\tools\spread-last.txt' }"
}
if ($Shots) {
    Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile', '-File', 'D:\LEONIDA\tools\shots.ps1', '-Label', $Label, '-At', $Shots
}
if ($Mouse) {
    Start-Process powershell -WindowStyle Hidden -ArgumentList "-NoProfile -ExecutionPolicy Bypass -Command `"& 'D:\LEONIDA\tools\mouse-inject.ps1' $Mouse *> 'D:\LEONIDA\tools\mouse-inject-last.txt'`""
}
if ($Alternate) {
    $ab =$Alternate -split '\|'
    Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile', '-File', 'D:\LEONIDA\tools\altaff.ps1', '-A', "`"$($ab[0].Trim())`"", '-B', "`"$($ab[1].Trim())`""
}
if ($Priority) {
    $t1 = Get-Date
    do { Start-Sleep 1; $v = Get-Process victory -ErrorAction SilentlyContinue | Select-Object -First 1 } until ($v -or ((Get-Date) - $t1).TotalSeconds -gt 60)
    if ($v) { try { $v.PriorityClass = $Priority } catch { "  priority not set: $_" } }
}
$p | Wait-Process -Timeout ([math]::Max(1, $WaitSeconds - [int]((Get-Date) - $began).TotalSeconds)) -ErrorAction SilentlyContinue
$alive = -not $p.HasExited
if ($alive) {
    $v = Get-Process victory -ErrorAction SilentlyContinue
    if ($v) {
        $v | ForEach-Object { $null = $_.CloseMainWindow() }
        $v | Wait-Process -Timeout $CloseWait -ErrorAction SilentlyContinue; if (Get-Process victory -ErrorAction SilentlyContinue) { "  still running $CloseWait s after its window was closed: stopped" }
        Get-Process victory -ErrorAction SilentlyContinue | Stop-Process -Force
    }
}
Remove-Item $flag -ErrorAction SilentlyContinue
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
# The same from the frame-rate line every build prints once a second (log target victory_gpu::host at info), for
# builds without the diagnostics feature: the world begins at the first of three lines in a row with 600 draws a
# frame or more; five-second pieces from 30 s after that.
$rate = @(); $run = 0; $start = $null; $prevT = $null
foreach ($s in $l) {
    if ($s -match '^(\S+?)Z\s+INFO victory_gpu::host: ([\d.]+) fps, [\d.]+ ms/frame .*?, (\d+) draws/frame') {
        $t = [datetime]::Parse($Matches[1], $null, 'AssumeUniversal'); $f = [double]$Matches[2]; $d = [int]$Matches[3]
        if (-not $start) { if ($d -ge 600) { $run++ } else { $run = 0 }; if ($run -ge 3) { $start = $t.AddSeconds(-2) } }
        if ($prevT) { $dt2 = ($t - $prevT).TotalSeconds; $rate += , @($t, ($f * $dt2), $dt2) }
        $prevT = $t
    }
}
if ($start -and $rate.Count) {
    $from2 = if ($world) { (& $stamp $world).AddSeconds(30) } else { $start.AddSeconds(30) }
    $pieces = @{}
    foreach ($r in $rate) { if ($r[0] -gt $from2 -and $r[2] -lt 10) { $k = [int][math]::Floor(($r[0] - $from2).TotalSeconds / 5); if (-not $pieces[$k]) { $pieces[$k] = @(0.0, 0.0) }; $pieces[$k][0] += $r[1]; $pieces[$k][1] += $r[2] } }
    $fps2 = $pieces.Keys | Sort-Object | ForEach-Object { [math]::Round($pieces[$_][0] / [math]::Max(0.001, $pieces[$_][1]), 1) }
    if ($fps2.Count) { $s2 = $fps2 | Sort-Object; "  fps from the frame-rate lines, per 5 s: $($fps2 -join ' ')  (median $($s2[[int][math]::Floor($s2.Count / 2)]))" }
    if (-not $world) { $world = $true; $inWorld = [int]((& $stamp $(if ($lost) { $lost } else { $last })) - $start).TotalSeconds }
}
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

if ($Alternate) { & 'D:\LEONIDA\tools\altfps.ps1' $log.FullName }
