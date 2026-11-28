# Mean brightness of the game's picture in each screen picture of a trial (tools\shots\<label>-<s>.png), with the A/B
# phase the run was in at that second (from the run log's "A/B phase" lines), to see whether a switch changes the
# picture's exposure:  .\shot-light.ps1 -Label x [-Log <run log>]
param([Parameter(Mandatory)][string]$Label, [string]$Log, [string]$Dir = 'D:\LEONIDA\tools\shots')
Add-Type -AssemblyName System.Drawing
if (-not $Log) { $Log = (Get-ChildItem "$env:LOCALAPPDATA\victory\logs" -Filter 'run-*.log' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName }
$phases = foreach ($s in (Select-String -Path $Log -Pattern 'A/B phase (\d+) bits (\d+) on \[([^\]]*)\]')) {
    [pscustomobject]@{ end = [datetime]::Parse(($s.Line -split 'Z')[0], $null, 'AssumeUniversal').ToLocalTime(); on = $s.Matches[0].Groups[3].Value.Trim() }
}
foreach ($f in (Get-ChildItem $Dir -Filter "$Label-*.png" | Sort-Object { [int]($_.BaseName -replace '.*-', '') })) {
    $b = [System.Drawing.Bitmap]::FromFile($f.FullName)
    # the game's picture: right of the desktop strip, below the title bar
    $x0 = [int]($b.Width * 0.12); $x1 = [int]($b.Width * 0.98); $y0 = [int]($b.Height * 0.2); $y1 = [int]($b.Height * 0.95)
    $sum = 0.0; $n = 0
    for ($y = $y0; $y -lt $y1; $y += 6) { for ($x = $x0; $x -lt $x1; $x += 6) { $c = $b.GetPixel($x, $y); $sum += 0.2126 * $c.R + 0.7152 * $c.G + 0.0722 * $c.B; $n++ } }
    $b.Dispose()
    $at = $f.LastWriteTime
    # a phase line is written at the phase's end: the first one ending after the picture was taken
    $ph = $phases | Where-Object { $_.end -gt $at } | Select-Object -First 1
    "{0,-28} {1:HH:mm:ss}  light {2,6:N1}  on: [{3}]" -f $f.Name, $at, ($sum / [math]::Max(1, $n)), $(if ($ph) { $ph.on } else { '?' })
}
