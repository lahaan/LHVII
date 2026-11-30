# 2026-11-29 night: the PC FidelityFX upscaler serving the title's FSR calls (VICTORY_FSR_PC) and FSR 3 frame generation
# on top (VICTORY_FIDELITYFX_FRAMEGEN), on the lean build, the newer save's copy with the same camera moves and pictures
# in each run, against the title's TAA (the launcher's default):
#   taa   : as the launcher plays now
#   fsr4  : VICTORY_UPSCALER=7, VICTORY_FSR_PC=1 (the SDK offers 4.1.2 to this card)
#   fsr4fg: and frame generation
#   fsr3fg: the same with the 3.1.6 upscaler
# Pictures: tools\shots\fg-<run>-<second>.png
param([string]$Out = 'D:\LEONIDA\tools\run-fg.txt', [string]$Data = 'D:\LEONIDA\tools\data-new', [int]$Wait = 300, [string[]]$Runs = @('taa', 'fsr4', 'fsr4fg', 'fsr3fg'))
$fsr = "VICTORY_UPSCALER='7'; VICTORY_FSR_PC='1'; VICTORY_FIDELITYFX_DIR='D:\LEONIDA\fidelityfx'"
$set = @{
    taa = ''
    fsr4 = $fsr
    fsr4fg = "$fsr; VICTORY_FIDELITYFX_FRAMEGEN='1'; VICTORY_TEXTURE_ROOM_PERCENT='86'"
    fsr3fg = "$fsr; VICTORY_FSR_PC_VERSION='3.1'; VICTORY_FIDELITYFX_FRAMEGEN='1'; VICTORY_TEXTURE_ROOM_PERCENT='86'"
}
# turns of the camera: right, back left, then small nudges, then a fast sweep
$mouse = '-At 150 -Seconds 3 -Dx 20 -Then 162:3:-20:0+176:0.3:3:0+188:0.3:-3:0+200:0.3:3:0+212:3:30:0+224:0.3:-3:0+236:0.3:3:0+248:0.3:-3:0+260:0.3:3:0+272:0.3:-3:0+284:0.3:3:0'
$shots = '148,154,160,166,180,200,213,214,215,230,260,290'
$log = "VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,victory_hle::modules::fidelityfx=info,warn'"
Set-Content $Out "started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
foreach ($name in $Runs) {
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label "fg-$name" -Switches '-Build lean' -WaitSeconds $Wait -Mouse $mouse -Shots $shots `
        -More "VICTORY_DATA_DIR='$Data'; $log; $($set[$name])"
    Add-Content $Out "`n=== $name [$($set[$name])] $(Get-Date -Format HH:mm:ss)" -Encoding utf8
    Add-Content $Out ($r | Select-Object -Last 3) -Encoding utf8
    $f = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    $rows = Select-String -Path $f -Pattern 'host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*?\), (\d+) draws/frame' | Select-Object -Last 40 | ForEach-Object { $g = $_.Matches[0].Groups; [pscustomobject]@{ fps = [double]$g[1].Value; prep = [double]$g[3].Value; draws = [int]$g[4].Value } }
    if ($rows) {
        $fs = $rows.fps | Sort-Object; $ps = $rows.prep | Sort-Object; $ds = $rows.draws | Sort-Object
        Add-Content $Out ("  last 200 s: rendered fps median {0} (10th {1}, 90th {2}); preparing median {3} ms; draws median {4}" -f $fs[[int]($fs.Count / 2)], $fs[[int]($fs.Count / 10)], $fs[[int]($fs.Count * 9 / 10)], $ps[[int]($ps.Count / 2)], $ds[[int]($ds.Count / 2)]) -Encoding utf8
    }
    Add-Content $Out (Select-String -Path $f -Pattern 'FidelityFX|fidelityfx|proxy|frame generation' | Where-Object { $_.Line -notmatch 'fps, ' } | Select-Object -First 8 | ForEach-Object { '  > ' + $_.Line.Substring(0, [math]::Min(330, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out (Select-String -Path $f -Pattern 'FidelityFX frame generation \(VICTORY_FIDELITYFX_FRAMEGEN\)|FidelityFX \(VICTORY_FSR_PC\)' | Select-Object -Last 2 | ForEach-Object { '  >> ' + $_.Line.Substring(0, [math]::Min(400, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out (Select-String -Path $f -Pattern ' ERROR |unhandled exception|0x887A|said once' | Select-Object -First 4 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(330, $_.Line.Length)) }) -Encoding utf8
    Add-Content $Out ("  log: " + $f) -Encoding utf8
}
Add-Content $Out "`ndone $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $Out
