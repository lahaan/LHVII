# A long unattended run of the newer save's copy with the launcher's own settings (the lean build) and the camera
# turned by injected mouse moves every 25 s, to see that nothing gives way with time: the device kept, the count of
# live command allocators, memory and the tables the size line names. Result in -Out.
#   .\run-soak-new.ps1 [-Minutes 30]
#   .\run-soak-new.ps1 -Minutes 30 -Switches '-FrameGen' -Label soak-fg -Out D:\LEONIDA\tools\soak-fg.txt
[CmdletBinding()]
param([int]$Minutes = 30, [string]$Out = 'D:\LEONIDA\tools\soak-new.txt', [string]$Switches = '', [string]$Label = 'soak-new')
Set-Content $Out "soak started $(Get-Date -Format HH:mm:ss), $Minutes minutes, launcher switches [$Switches]" -Encoding utf8
$n = [int](($Minutes * 60 - 200) / 25)
$then = (0..$n | ForEach-Object { '{0}:2:{1}:{2}' -f (175 + 25 * $_), $(if ($_ % 2) { -15 } else { 15 }), $(if ($_ % 6 -eq 2) { 6 } elseif ($_ % 6 -eq 5) { -6 } else { 0 }) }) -join '+'
$r = & 'D:\LEONIDA\tools\trial.ps1' -Label $Label -Switches "-Build lean $Switches" -WaitSeconds ($Minutes * 60) -KeysUntil 120 `
    -More "VICTORY_DATA_DIR='D:\LEONIDA\tools\data-new'; VICTORY_LOG='victory_gpu::host=info,victory_gpu::residency=info,victory_gpu::host::allocators=info,victory_hle::modules::fidelityfx=info,warn'" `
    -Mouse "-At 150 -Seconds 2 -Dx 20 -Then $then" -Shots "300,900,$($Minutes * 60 - 30)"
Add-Content $Out ($r | Select-Object -Last 3) -Encoding utf8
$log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
Add-Content $Out "log: $log" -Encoding utf8
Add-Content $Out (Select-String -Path $log -Pattern 'command allocators alive' | Select-Object -Last 2 | ForEach-Object { '  > ' + ($_.Line -replace '^\S+\s+', '') }) -Encoding utf8
$sizes = @(Select-String -Path $log -Pattern 'sizes:')
foreach ($i in 2, [int]($sizes.Count / 3), [int]($sizes.Count * 2 / 3), ($sizes.Count - 1)) {
    if ($i -ge 0 -and $i -lt $sizes.Count) {
        $s = $sizes[$i].Line
        $pick = foreach ($p in 'used=\d+', 'weighed=\d+', 'physical_free=\d+', 'commit_left=\d+', 'host textures alive=\d+ \d+ MB', 'views=\d+', 'shapes=\d+', 'ownerless=\d+', 'freed by the cap total=\d+', 'evict picked total=\d+ \d+ MB', 'passes without room since=\d+ total=\d+') { [regex]::Match($s, $p).Value }
        Add-Content $Out ("  sizes {0}: {1}" -f $s.Substring(11, 8), ($pick -join '; ')) -Encoding utf8
    }
}
$fps = @(Select-String -Path $log -Pattern 'host: ([\d.]+) fps, ' | ForEach-Object { [double]$_.Matches[0].Groups[1].Value })
if ($fps.Count -gt 40) {
    $third = [int]($fps.Count / 3); $mid = { param($a) ($a | Sort-Object)[[int]($a.Count / 2)] }
    Add-Content $Out ("  fps median by third of the run: {0:N1} / {1:N1} / {2:N1}" -f (& $mid $fps[20..($third - 1)]), (& $mid $fps[$third..(2 * $third - 1)]), (& $mid $fps[(2 * $third)..($fps.Count - 1)])) -Encoding utf8
}
Add-Content $Out (Select-String -Path $log -Pattern ' ERROR ' | Select-Object -First 3 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(400, $_.Line.Length)) }) -Encoding utf8
Add-Content $Out (Select-String -Path $log -Pattern ' WARN ' | ForEach-Object { ($_.Line -replace '^\S+\s+', '') -replace '\d+', 'N' } | ForEach-Object { $_.Substring(0, [math]::Min(120, $_.Length)) } | Group-Object | Sort-Object Count -Descending | Select-Object -First 8 | ForEach-Object { "  {0,5}  {1}" -f $_.Count, $_.Name }) -Encoding utf8
$fg = Select-String -Path $log -Pattern 'FidelityFX frame generation \(VICTORY_FIDELITYFX_FRAMEGEN\)' | Select-Object -Last 1
if ($fg) { Add-Content $Out ('  frame generation: ' + $fg.Line.Substring($fg.Line.IndexOf('since the start'))) -Encoding utf8 }
Add-Content $Out "soak done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
Get-Content $Out
