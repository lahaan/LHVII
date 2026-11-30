# One switch a run, flipped every 8 s (diagnostics build), on a save's copy with the play camera held by mouse nudges.
#   .\run-30.ps1 -Switches VICTORY_UPLOAD_POOL,VICTORY_COMING_AT_SUBMIT [-Data data-new] [-Wait 420] [-Out file]
# The old route (data-old) runs on its scripted keys, without the mouse.
param([string[]]$Switches, [string]$Data = 'data-new', [int]$Wait = 0, [string]$Out = 'D:\LEONIDA\tools\run-30.txt', [string]$Grep = 'lists'' copy sources|waited for by submissions|dynamic slots:|page mappings|remap', [switch]$Append)
if (-not $Wait) { $Wait = if ($Data -eq 'data-old') { 385 } else { 420 } }
$then = (0..20 | ForEach-Object { '{0}:0.3:{1}:0' -f (164 + 12 * $_), $(if ($_ % 2) { -3 } else { 3 }) }) -join '+'
$mouse = "-At 150 -Seconds 2 -Dx 20 -Then $then"
if (-not $Append) { Set-Content $Out "started $(Get-Date -Format HH:mm:ss) on $Data" -Encoding utf8 }
foreach ($sw in $Switches) {
    $label = ($Data -replace 'data-', '') + '-ab-' + ($sw -replace 'VICTORY_', '').ToLower()
    $a = @{ Label = $label; Detail = $true; WaitSeconds = $Wait; More = "VICTORY_DATA_DIR='D:\LEONIDA\tools\$Data'; VICTORY_AB='8,$sw'" }
    if ($Data -ne 'data-old') { $a.Mouse = $mouse }
    $r = & 'D:\LEONIDA\tools\trial.ps1' @a | Select-Object -Last 4
    Add-Content $Out "`n=== $sw on $Data $(Get-Date -Format HH:mm:ss)" -Encoding utf8
    Add-Content $Out $r -Encoding utf8
    $log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    Add-Content $Out (& 'D:\LEONIDA\tools\ab.ps1' $log | Select-Object -First 8) -Encoding utf8
    Add-Content $Out (Select-String -Path $log -Pattern $Grep | Select-Object -Last 2 | ForEach-Object { '  > ' + $_.Line.Substring(0, [math]::Min(700, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out (Select-String -Path $log -Pattern ' ERROR |unhandled exception|0x887A0005|0x887A0007|no free dynamic descriptor|ran again after its descriptor tables' | Select-Object -First 3 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(300, $_.Line.Length)) }) -Encoding utf8
}
Add-Content $Out "`ndone $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $Out
