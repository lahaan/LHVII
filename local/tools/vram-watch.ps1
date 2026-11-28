# Who holds the card's memory, every -Every seconds for -Seconds: the processes with 100 MB or more of dedicated memory
# (the system's own counters, "GPU Process Memory"), one line a sample, into -Out. For seeing what else takes the card
# while the game runs (the layer's budget, in its log's "sizes:" line, falls when another process takes memory).
#   .\vram-watch.ps1 -Seconds 320 -Every 20 -Out D:\LEONIDA\tools\vram.txt
param([int]$Seconds = 300, [int]$Every = 20, [string]$Out = 'D:\LEONIDA\tools\vram.txt')
Set-Content $Out "started $(Get-Date -Format HH:mm:ss)" -Encoding utf8
$until = (Get-Date).AddSeconds($Seconds)
while ((Get-Date) -lt $until) {
    $samples = (Get-Counter '\GPU Process Memory(*)\Dedicated Usage' -ErrorAction SilentlyContinue).CounterSamples | Where-Object CookedValue -ge 100MB
    $by = @{}
    foreach ($s in $samples) {
        $id = if ($s.InstanceName -match 'pid_(\d+)') { [int]$Matches[1] } else { 0 }
        $name = (Get-Process -Id $id -ErrorAction SilentlyContinue).Name
        if (-not $name) { $name = "pid$id" }
        $by[$name] = [math]::Max([double]$by[$name], $s.CookedValue / 1MB)
    }
    $line = ($by.GetEnumerator() | Where-Object { $_.Key -ne 'dwm' } | Sort-Object Value -Descending | ForEach-Object { '{0} {1:N0}' -f $_.Key, $_.Value }) -join '; '
    Add-Content $Out ("{0:HH:mm:ss}  {1}" -f (Get-Date), $line) -Encoding utf8
    Start-Sleep $Every
}
