# The standard check: the lean build with the launcher's settings on the old route (385 s) and on the newer save's
# copy (300 s), then on a fresh copy of the save as it is now (300 s, tools\data-user, made here), each to be read
# against the figures of 2026-11-28: old route median 21.6-22.0 (steady 29-30, tail 21-22.4); newer save's copy
# 16.2 (15.8-17.1 at 5,600 draws, 11.1-12.0 at 11,600).
param([string]$Out = 'D:\LEONIDA\tools\check.txt', [switch]$NoUser)
$log = "VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,warn'"
function Views($label) {
    $f = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    $rows = Select-String -Path $f -Pattern 'fps, ' | Select-Object -Last 44 | ForEach-Object {
        $m = [regex]::Match($_.Line, '([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*?\), (\d+) draws/frame')
        if ($m.Success) { [pscustomobject]@{ fps = [double]$m.Groups[1].Value; prep = [double]$m.Groups[3].Value; k = [int]([int]$m.Groups[4].Value / 1000) } }
    }
    $rows | Group-Object k | Sort-Object { [int]$_.Name } | ForEach-Object {
        "  {0}: draws ~{1}k: {2} lines; fps {3}-{4} (median {5}); preparing median {6} ms" -f $label, $_.Name, $_.Count, ($_.Group.fps | Measure-Object -Minimum).Minimum, ($_.Group.fps | Measure-Object -Maximum).Maximum, ($_.Group.fps | Sort-Object)[[int]($_.Count / 2)], ($_.Group.prep | Sort-Object)[[int]($_.Count / 2)]
    }
    $s = (Select-String -Path $f -Pattern 'sizes:' | Select-Object -Last 1).Line
    if ($s) {
        $picks = foreach ($p in 'budget=\d+', 'used=\d+', 'weighed=\d+', 'line=\d+', 'physical_free=\d+', 'commit_left=\d+') { [regex]::Match($s, $p).Value }
        "  {0}: {1}" -f $label, ($picks -join '; ')
    }
    Select-String -Path $f -Pattern ' ERROR ' | Select-Object -First 2 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(260, $_.Line.Length)) }
}
Set-Content $Out "check started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
$r = & 'D:\LEONIDA\tools\trial.ps1' -Label check-old -Switches '-Build lean' -More "VICTORY_DATA_DIR='D:\LEONIDA\tools\data-old'; $log" -WaitSeconds 385
Add-Content $Out ($r | Select-Object -Last 2) -Encoding utf8; Add-Content $Out (Views 'old route') -Encoding utf8
$r = & 'D:\LEONIDA\tools\trial.ps1' -Label check-new -Switches '-Build lean' -More "VICTORY_DATA_DIR='D:\LEONIDA\tools\data-new'; $log" -WaitSeconds 300
Add-Content $Out ($r | Select-Object -Last 2) -Encoding utf8; Add-Content $Out (Views 'newer save (copy of the morning)') -Encoding utf8
if (-not $NoUser) {
    # the save as it is now, copied so that the run cannot change it
    $copy = 'D:\LEONIDA\tools\data-user'
    if (Test-Path $copy) { Rename-Item $copy ("data-user-{0:HHmmss}" -f (Get-Date)) }
    Copy-Item "$env:LOCALAPPDATA\victory\data" $copy -Recurse
    $r = & 'D:\LEONIDA\tools\trial.ps1' -Label check-user -Switches '-Build lean' -More "VICTORY_DATA_DIR='$copy'; $log" -WaitSeconds 300 -Shots '150,220,290'
    Add-Content $Out ($r | Select-Object -Last 2) -Encoding utf8; Add-Content $Out (Views 'the save as it is now (copy)') -Encoding utf8
}
Add-Content $Out "check done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $Out
