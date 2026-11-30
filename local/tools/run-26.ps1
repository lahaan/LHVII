# 2026-11-29 night: two switches of the tree never measured here, one switch a run, flipped every 8 s on the newer save's
# copy with the play camera held by mouse nudges: VICTORY_STORE_BESIDE (a title store that faults on a guarded block is
# done through our own view, the block stays guarded) and VICTORY_COPY_BESIDE (the title's memcpy/memmove/memset put
# bytes beside the guards).
$out = 'D:\LEONIDA\tools\run-26.txt'
$then = (0..20 | ForEach-Object { '{0}:0.3:{1}:0' -f (164 + 12 * $_), $(if ($_ % 2) { -3 } else { 3 }) }) -join '+'
$mouse = "-At 150 -Seconds 2 -Dx 20 -Then $then"
Set-Content $out "started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
foreach ($sw in 'VICTORY_STORE_BESIDE', 'VICTORY_COPY_BESIDE') {
    $label = 'new-ab-' + ($sw -replace 'VICTORY_', '').ToLower()
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label $label -Detail -WaitSeconds 420 -Mouse $mouse -More "VICTORY_DATA_DIR='D:\LEONIDA\tools\data-new'; VICTORY_AB='8,$sw'" | Select-Object -Last 4
    Add-Content $out "`n=== $sw $(Get-Date -Format HH:mm:ss)" -Encoding utf8
    Add-Content $out $r -Encoding utf8
    $log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    Add-Content $out (& 'D:\LEONIDA\tools\ab.ps1' $log | Select-Object -First 8) -Encoding utf8
    Add-Content $out (Select-String -Path $log -Pattern 'beside|write faults|guard faults' | Select-Object -Last 2 | ForEach-Object { '  > ' + $_.Line.Substring(0, [math]::Min(500, $_.Line.Length)) }) -Encoding utf8
    Add-Content $out (Select-String -Path $log -Pattern ' ERROR |unhandled exception' | Select-Object -First 2 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(300, $_.Line.Length)) }) -Encoding utf8
}
Add-Content $out "`ndone $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $out
