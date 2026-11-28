# Pictures for judging the violet/rainbow light on foliage in the evening (2026-11-28): three runs of the newer save's
# copy on the lean build, the same injected camera moves in each, pictures at the same seconds:
#   a: as before (VICTORY_AMBIENT_VIOLET=0, the probes' ray activation left out)
#   b: the violet leftovers of the probes dropped (the default from now on)
#   c: b and the probes' ray activation run (VICTORY_ACTIVATE_RAYS=1)
# Pictures: tools\shots\violet-<a|b|c>-<second>.png
param([string]$Data = 'D:\LEONIDA\tools\data-new', [string]$Prefix = 'violet')
$out = "D:\LEONIDA\tools\$Prefix.txt"
$mouse = '-At 150 -Seconds 3 -Dx 20 -Then 162:3:-20:0+174:3:-20:0+186:3:20:-6+198:2:20:6'
$shots = '146,158,170,182,194,204,230,260'
Set-Content $out "started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
foreach ($run in @(@('a', "VICTORY_AMBIENT_VIOLET='0'"), @('b', "VICTORY_AMBIENT_VIOLET='1'"), @('c', "VICTORY_AMBIENT_VIOLET='1'; VICTORY_ACTIVATE_RAYS='1'"))) {
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label "$Prefix-$($run[0])" -Switches '-Build lean' -WaitSeconds 270 -Shots $shots -Mouse $mouse `
        -More "VICTORY_DATA_DIR='$Data'; $($run[1]); VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,warn'"
    Add-Content $out "`n=== $($run[0]): $($run[1])" -Encoding utf8
    Add-Content $out ($r | Select-Object -Last 2) -Encoding utf8
}
Add-Content $out "done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $out
