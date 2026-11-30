# 2026-11-29 night: VICTORY_MESH_LAUNCH (over-limit records now run empty) switched every 8 s, one switch a run:
# twice on the newer save's copy with the play camera held by mouse nudges, once on the old route.
$out = 'D:\LEONIDA\tools\run-25.txt'
$then = (0..20 | ForEach-Object { '{0}:0.3:{1}:0' -f (164 + 12 * $_), $(if ($_ % 2) { -3 } else { 3 }) }) -join '+'
$mouse = "-At 150 -Seconds 2 -Dx 20 -Then $then"
$grep = 'mesh launch \(VICTORY_MESH_LAUNCH|refused with the launch stage|no free dynamic descriptor|not the build that was tested|largest group count'
Set-Content $out "started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
foreach ($run in @(@('new-ab-ml-1', 'data-new', 420, $true), @('new-ab-ml-2', 'data-new', 420, $true), @('old-ab-ml', 'data-old', 385, $false))) {
    $args2 = @{ Label = $run[0]; Detail = $true; WaitSeconds = $run[2]; More = "VICTORY_DATA_DIR='D:\LEONIDA\tools\$($run[1])'; VICTORY_AB='8,VICTORY_MESH_LAUNCH'" }
    if ($run[3]) { $args2.Mouse = $mouse }
    $r = & 'D:\LEONIDA\tools\trial.ps1' @args2 | Select-Object -Last 4
    Add-Content $out "`n=== $($run[0]) $(Get-Date -Format HH:mm:ss)" -Encoding utf8
    Add-Content $out $r -Encoding utf8
    $log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    Add-Content $out (& 'D:\LEONIDA\tools\ab.ps1' $log | Select-Object -First 8) -Encoding utf8
    Add-Content $out (Select-String -Path $log -Pattern $grep | Select-Object -Last 2 | ForEach-Object { '  > ' + $_.Line.Substring(0, [math]::Min(600, $_.Line.Length)) }) -Encoding utf8
    Add-Content $out (Select-String -Path $log -Pattern ' ERROR |unhandled exception' | Select-Object -First 2 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(300, $_.Line.Length)) }) -Encoding utf8
}
Add-Content $out "`ndone $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $out
