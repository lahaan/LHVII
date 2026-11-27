# Flips the title process between two sets of thread affinities while it runs, so that one run measures both in the
# same scenes (as VICTORY_AB does for switches). Started by trial.ps1 -Alternate '<A pairs>|<B pairs>' and read by
# altfps.ps1 afterwards.
#   -A / -B: what spread.exe is given to go INTO that state, e.g. A 'ffff=c0ff' and B 'c0ff=ffff' (B undoes A).
#   Every -Period seconds the other state; each flip is written to -Out as "<UTC time> <A|B>".
param([string]$A, [string]$B, [int]$Period = 20, [string]$Out = 'D:\LEONIDA\tools\altaff-last.txt', [int]$WaitSeconds = 120)
$t0 = Get-Date
do { Start-Sleep 1; $p = Get-Process victory -ErrorAction SilentlyContinue | Select-Object -First 1 } until ($p -or ((Get-Date) - $t0).TotalSeconds -gt $WaitSeconds)
if (-not $p) { return }
Set-Content $Out "# A: $A | B: $B | period $Period s" -Encoding utf8
# (Threads appear while the title starts: the state is applied again at every flip.)
$state = 'B'
while (Get-Process -Id $p.Id -ErrorAction SilentlyContinue) {
    $state = if ($state -eq 'A') { 'B' } else { 'A' }
    $pairs = if ($state -eq 'A') { $A } else { $B }
    $null = & 'D:\LEONIDA\tools\spread.exe' $p.Id 1 $pairs.Split(' ', [StringSplitOptions]::RemoveEmptyEntries)
    Add-Content $Out ("{0:o} {1}" -f (Get-Date).ToUniversalTime(), $state) -Encoding utf8
    Start-Sleep -Milliseconds ([math]::Max(100, $Period * 1000 - 1050))
}
