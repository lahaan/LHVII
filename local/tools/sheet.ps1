# A contact sheet of captured frames (VICTORY_CAPTURE's frame-<n>.png): -From/-To frame numbers, every -Step'th,
# -Columns across, each -Width wide, with its number written on it.
#   .\sheet.ps1 -Folder D:\LEONIDA\tools\cap\new1 -From 3180 -To 3460 -Step 8 -Out D:\LEONIDA\tools\cap\sheet.png
param([string]$Folder, [int]$From, [int]$To, [int]$Step = 8, [int]$Columns = 5, [int]$Width = 512, [string]$Out)
Add-Type -AssemblyName System.Drawing
$files = @(); for ($n = $From; $n -le $To; $n += $Step) { $p = Join-Path $Folder "frame-$n.png"; if (Test-Path $p) { $files += , @($n, $p) } }
if (-not $files.Count) { 'no frames'; return }
$first = [System.Drawing.Image]::FromFile($files[0][1]); $h = [int]($Width * $first.Height / $first.Width); $first.Dispose()
$rows = [math]::Ceiling($files.Count / $Columns)
$sheet = New-Object System.Drawing.Bitmap ($Columns * $Width), ($rows * $h)
$g = [System.Drawing.Graphics]::FromImage($sheet); $g.InterpolationMode = 'HighQualityBilinear'
$font = New-Object System.Drawing.Font 'Consolas', 14
for ($i = 0; $i -lt $files.Count; $i++) {
    $img = [System.Drawing.Image]::FromFile($files[$i][1])
    $x = ($i % $Columns) * $Width; $y = [math]::Floor($i / $Columns) * $h
    $g.DrawImage($img, $x, $y, $Width, $h); $img.Dispose()
    $g.FillRectangle([System.Drawing.Brushes]::Black, $x, $y, 70, 22); $g.DrawString("$($files[$i][0])", $font, [System.Drawing.Brushes]::Yellow, $x + 2, $y)
}
$g.Dispose(); $sheet.Save($Out, [System.Drawing.Imaging.ImageFormat]::Jpeg); $sheet.Dispose()
"$($files.Count) frames -> $Out"
