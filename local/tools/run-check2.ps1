# Second part of the check of 2026-11-28 afternoon, on a copy of the save as it is now (tools\data-user: the house's
# interior): 1. the lean build in borderless full screen (what the owner played with), with who holds the card's
# memory sampled; 2. and 3. the diagnostics build with one of the day's settings switched every 8 s, the play camera
# held still by mouse nudges and the picture's brightness read per phase (does the setting change the picture?).
$out = 'D:\LEONIDA\tools\check2.txt'
$data = "VICTORY_DATA_DIR='D:\LEONIDA\tools\data-user'"
Set-Content $out "check2 started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'D:\LEONIDA\tools\vram-watch.ps1', '-Seconds', '330', '-Every', '30', '-Out', 'D:\LEONIDA\tools\vram-check2.txt'
$r = & 'D:\LEONIDA\tools\trial.ps1' -Label check-user-full -Switches '-Build lean -Fullscreen' -More "$data; VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,warn'" -WaitSeconds 300 -Shots '200,290'
Add-Content $out "`n=== borderless full screen, lean" -Encoding utf8; Add-Content $out ($r | Select-Object -Last 2) -Encoding utf8
$f = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
$rows = Select-String -Path $f -Pattern 'fps, ' | Select-Object -Last 44 | ForEach-Object {
    $m = [regex]::Match($_.Line, '([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*?\), (\d+) draws/frame')
    if ($m.Success) { [pscustomobject]@{ fps = [double]$m.Groups[1].Value; k = [int]([int]$m.Groups[4].Value / 1000) } }
}
Add-Content $out ($rows | Group-Object k | Sort-Object { [int]$_.Name } | ForEach-Object { "  draws ~{0}k: {1} lines; fps {2}-{3} (median {4})" -f $_.Name, $_.Count, ($_.Group.fps | Measure-Object -Minimum).Minimum, ($_.Group.fps | Measure-Object -Maximum).Maximum, ($_.Group.fps | Sort-Object)[[int]($_.Count / 2)] }) -Encoding utf8
$s = (Select-String -Path $f -Pattern 'sizes:' | Select-Object -Last 1).Line
$picks = foreach ($p in 'budget=\d+', 'used=\d+', 'weighed=\d+', 'line=\d+', 'physical_free=\d+') { [regex]::Match($s, $p).Value }
Add-Content $out ("  " + ($picks -join '; ')) -Encoding utf8
Add-Content $out (Get-Content 'D:\LEONIDA\tools\vram-check2.txt' | Select-Object -Last 4) -Encoding utf8

$log = 'victory_gpu::copystat=info,victory_gpu::host=info,victory_gpu::ab=info,victory_gpu::residency=info,victory_gpu::draw=info,warn'
$then = (0..9 | ForEach-Object { '{0}:0.3:{1}:0' -f (164 + 12 * $_), $(if ($_ % 2) { -3 } else { 3 }) }) -join '+'
$shots = (166..278 | Where-Object { $_ % 4 -eq 2 }) -join ','
foreach ($sw in 'VICTORY_WC_NO_BACK', 'VICTORY_TABLE_NAMED_ONLY') {
    $label = 'user-ab-' + ($sw -replace 'VICTORY_', '').ToLower()
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label $label -More "$data; VICTORY_AB='8,$sw'; VICTORY_LOG='$log'" -WaitSeconds 290 -Shots $shots -Mouse "-At 150 -Seconds 2 -Dx 20 -Then $then"
    Add-Content $out "`n=== $sw switched every 8 s, the house's interior, camera held" -Encoding utf8
    Add-Content $out ($r | Select-Object -Last 1) -Encoding utf8
    Add-Content $out (& 'D:\LEONIDA\tools\ab.ps1' | Select-Object -First 2) -Encoding utf8
    $light = & 'D:\LEONIDA\tools\shot-light.ps1' -Label $label
    $on = @($light | Where-Object { $_ -match "light\s+([\d,.]+)\s+on: \[$sw\]" } | ForEach-Object { [double](([regex]::Match($_, 'light\s+([\d,.]+)').Groups[1].Value) -replace ',', '.') })
    $off = @($light | Where-Object { $_ -match 'light\s+([\d,.]+)\s+on: \[\]' } | ForEach-Object { [double](([regex]::Match($_, 'light\s+([\d,.]+)').Groups[1].Value) -replace ',', '.') })
    if ($on.Count -and $off.Count) {
        Add-Content $out ("  picture brightness: on {0:N1} (min {1:N1}, max {2:N1}, {3} pictures); off {4:N1} (min {5:N1}, max {6:N1}, {7} pictures)" -f ($on | Measure-Object -Average).Average, ($on | Measure-Object -Minimum).Minimum, ($on | Measure-Object -Maximum).Maximum, $on.Count, ($off | Measure-Object -Average).Average, ($off | Measure-Object -Minimum).Minimum, ($off | Measure-Object -Maximum).Maximum, $off.Count) -Encoding utf8
    }
}
Add-Content $out "`ncheck2 done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $out
