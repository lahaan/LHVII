# A burst of pictures of one band of the screen, at full size, as fast as asked: for things that pop in and out.
#   .\burst.ps1 -Label pop -At 318 -Seconds 20 -Rate 4 -X 170 -Y 520 -W 1878 -H 240
# -> D:\LEONIDA\tools\shots\burst\<label>-<ms since -At, 5 digits>.png. Start it together with the trial: -At counts
# from this script's start, as trial.ps1 -Shots counts.
param([string]$Label = 'burst', [double]$At = 300, [double]$Seconds = 20, [double]$Rate = 4, [int]$X = 170, [int]$Y = 520, [int]$W = 1878, [int]$H = 240,
      [string]$Dir = 'D:\LEONIDA\tools\shots\burst')
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Dir | Out-Null
Get-ChildItem $Dir -Filter "$Label-*.png" | Remove-Item -Force
$t0 = Get-Date
Start-Sleep -Milliseconds ([int]($At * 1000))
if (-not (Get-Process victory -ErrorAction SilentlyContinue)) { return }
$begin = Get-Date; $n = 0
$size = New-Object System.Drawing.Size $W, $H
while (((Get-Date) - $begin).TotalSeconds -lt $Seconds) {
    $due = $n / $Rate - ((Get-Date) - $begin).TotalSeconds
    if ($due -gt 0) { Start-Sleep -Milliseconds ([int]($due * 1000)) }
    $ms = [int]((Get-Date) - $begin).TotalMilliseconds
    $bmp = New-Object System.Drawing.Bitmap $W, $H
    $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($X, $Y, 0, 0, $size); $g.Dispose()
    $bmp.Save((Join-Path $Dir ('{0}-{1:00000}.png' -f $Label, $ms)), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    $n++
}
