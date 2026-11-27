# A long unattended run of the launcher's own settings (the lean build), to see that nothing gives way with time:
# the device kept, the count of live command allocators, memory. Result in -Out.
#   .\run-soak.ps1 [-Minutes 30] [-After <file of a queue to wait for>]
param([int]$Minutes = 30, [string]$Out = 'D:\LEONIDA\tools\soak.txt', [string]$After = '')
if ($After) { while (-not (Select-String -Path $After -Pattern '^queue done' -Quiet -ErrorAction SilentlyContinue)) { Start-Sleep 5 }; Start-Sleep 5 }
Set-Content $Out "soak started $(Get-Date -Format HH:mm:ss), $Minutes minutes" -Encoding utf8
$r = & 'D:\LEONIDA\tools\trial.ps1' -Label 'soak' -Switches '-Build lean' -More "VICTORY_LOG='victory_gpu::host=info,victory_gpu::port=info,warn'" -WaitSeconds ($Minutes * 60) -KeysUntil 120
Add-Content $Out ($r | Select-Object -Last 4) -Encoding utf8
$log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
Add-Content $Out "log: $log" -Encoding utf8
Add-Content $Out (Select-String -Path $log -Pattern 'command allocators alive' | Select-Object -Last 3 | ForEach-Object { '  > ' + ($_.Line -replace '^\S+\s+', '') }) -Encoding utf8
Add-Content $Out (Select-String -Path $log -Pattern ' ERROR ' | Select-Object -First 3 | ForEach-Object { '  ! ' + $_.Line.Substring(0, [math]::Min(400, $_.Line.Length)) }) -Encoding utf8
Add-Content $Out (Select-String -Path $log -Pattern ' WARN ' | ForEach-Object { ($_.Line -replace '^\S+\s+', '') -replace '\d+', 'N' } | ForEach-Object { $_.Substring(0, [math]::Min(120, $_.Length)) } | Group-Object | Sort-Object Count -Descending | Select-Object -First 12 | ForEach-Object { "{0,6}  {1}" -f $_.Count, $_.Name }) -Encoding utf8
Add-Content $Out "soak done $(Get-Date -Format HH:mm:ss)" -Encoding utf8
