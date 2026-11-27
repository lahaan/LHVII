# Runs a list of trials one after the other, unattended, and writes what each printed to a file.
#   .\queue.ps1 -Out D:\LEONIDA\tools\queue-1.txt -Trials @( @{Label='x'; More="VICTORY_AB='5,VICTORY_X'"; AB=$true}, ... )
# Each entry: Label, More (settings for trial.ps1 -More), Switches (for play.ps1), AB (print ab.ps1 afterwards),
# Grep (a pattern whose last three matching log lines are printed), Wait (seconds; 240).
# Started detached (Start-Process powershell -File ...) with the list in -Json, as -File takes no hashtables.
param([string]$Out = 'D:\LEONIDA\tools\queue-out.txt', [string]$Json)
$trials = Get-Content $Json -Raw | ConvertFrom-Json
Set-Content $Out "queue started $(Get-Date -Format HH:mm:ss): $($trials.Count) trials" -Encoding utf8
foreach ($t in $trials) {
    $wait = if ($t.Wait) { [int]$t.Wait } else { 240 }
    $sw = if ($t.Switches) { [string]$t.Switches } else { '' }
    $more = if ($t.More) { [string]$t.More } else { '' }
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label $t.Label -Detail -More $more -Switches $sw -WaitSeconds $wait -Shots $(if ($t.Shots) { [string]$t.Shots } else { '' }) -Priority $(if ($t.Priority) { [string]$t.Priority } else { '' }) -MoreKeys $(if ($t.MoreKeys) { [string]$t.MoreKeys } else { '' }) | Select-Object -Last 5
    Add-Content $Out ("`n=== {0}  [{1}]  {2}" -f $t.Label, $more, (Get-Date -Format HH:mm:ss)) -Encoding utf8
    Add-Content $Out $r -Encoding utf8
    $log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    if ($t.AB) { Add-Content $Out (& 'D:\LEONIDA\tools\ab.ps1' $log) -Encoding utf8 }
    if ($t.Grep) { Add-Content $Out (Select-String -Path $log -Pattern $t.Grep | Select-Object -Last 3 | ForEach-Object { '  > ' + $_.Line.Substring(0, [math]::Min(420, $_.Line.Length)) }) -Encoding utf8 }
    $crash = Select-String -Path $log -Pattern ' ERROR ' | Select-Object -First 2 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(300, $_.Line.Length)) }
    if ($crash) { Add-Content $Out $crash -Encoding utf8 }
}
Add-Content $Out "`nqueue done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
