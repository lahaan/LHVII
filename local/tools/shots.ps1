# Pictures of the screen at given seconds after it is started, for looking at a trial's picture afterwards:
#   .\shots.ps1 -Label x -At 120,170,225      -> D:\LEONIDA\tools\shots\x-120.png ...  (halved in size)
# Started by trial.ps1 -Shots '120,170,225'. Stops early if victory is gone.
param([string]$Label = 'shot', [string]$At = '120', [string]$Dir = 'D:\LEONIDA\tools\shots')
$times = @($At -split ',' | ForEach-Object { [int]$_ })
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Dir | Out-Null
$t0 = Get-Date
foreach ($s in ($times | Sort-Object)) {
    $wait = $s - ((Get-Date) - $t0).TotalSeconds
    if ($wait -gt 0) { Start-Sleep -Milliseconds ([int]($wait * 1000)) }
    if ($s -gt 30 -and -not (Get-Process victory -ErrorAction SilentlyContinue)) { break }
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $g.Dispose()
    $small = New-Object System.Drawing.Bitmap $bmp, ([int]($b.Width / 2)), ([int]($b.Height / 2))
    $small.Save((Join-Path $Dir "$Label-$s.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $small.Dispose(); $bmp.Dispose()
}
