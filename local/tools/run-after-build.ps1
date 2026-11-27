# Waits until both binaries are newer than -Since and no compiler runs, then runs one trial; its lines go to -Out.
# Started detached (Start-Process powershell -File ...), so that it outlives the shell that asked for it.
#   .\run-after-build.ps1 -Since '2026-11-27 17:20' -Out D:\LEONIDA\tools\x.txt -Label x [-Detail] [-More "..."] [-MoreKeys '...'] [-WaitSeconds 385] [-Switches '...'] [-Shots '...']
param([string]$Since, [string]$Out, [string]$Label, [switch]$Detail, [string]$More = '', [string]$MoreKeys = '', [int]$WaitSeconds = 385,
      [string]$Switches = '', [string]$Shots = '', [string[]]$Binaries = @('lean', 'zen2'))
$from = Get-Date $Since; $t0 = Get-Date
while ($true) {
    $fresh = -not ($Binaries | Where-Object { (Get-Item "D:\LEONIDA\cool_fox-main\target\$_\victory.exe").LastWriteTime -le $from })
    if ($fresh -and -not (Get-Process rustc, cargo, link -ErrorAction SilentlyContinue)) { break }
    if (((Get-Date) - $t0).TotalMinutes -gt 30) { Set-Content $Out 'the build did not finish in 30 minutes' -Encoding utf8; return }
    Start-Sleep 5
}
Start-Sleep 5
$a = @{ Label = $Label; WaitSeconds = $WaitSeconds }
if ($Detail) { $a.Detail = $true }
if ($More) { $a.More = $More }
if ($MoreKeys) { $a.MoreKeys = $MoreKeys }
if ($Switches) { $a.Switches = $Switches }
if ($Shots) { $a.Shots = $Shots }
$r = & 'D:\LEONIDA\tools\trial.ps1' @a
Set-Content $Out $r -Encoding utf8
Add-Content $Out "done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
