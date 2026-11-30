# Stacks one strip of every screenshot of a run (tools\shots\<label>-<s>.png) into one picture, oldest on top, to
# see what changes in a still scene (e.g. the tree line on the horizon).
#   .\shot-strip.ps1 -Label old-pop -From 336 -X 85 -Y 296 -W 939 -H 50 -Out C:\lh\pop-sheet.png [-Zoom 2]
param([Parameter(Mandatory)][string]$Label, [int]$From = 0, [int]$To = 99999, [int]$X = 0, [int]$Y = 0, [int]$W = 1024, [int]$H = 50, [int]$Zoom = 1,
      [string]$Out = 'C:\lh\strip.png', [string]$Dir = 'D:\LEONIDA\tools\shots')
Add-Type -AssemblyName System.Drawing
$files = @(Get-ChildItem $Dir -Filter "$Label-*.png" | Where-Object { $_.BaseName -match '-(\d+)$' -and [int]$Matches[1] -ge $From -and [int]$Matches[1] -le $To } | Sort-Object { [int]($_.BaseName -replace '.*-', '') })
if (-not $files.Count) { 'no pictures'; return }
[int]$sw = $W * $Zoom; [int]$sh = $H * $Zoom; [int]$total = ($sh + 2) * $files.Count
$sheet = New-Object -TypeName System.Drawing.Bitmap -ArgumentList $sw, $total
$g = [System.Drawing.Graphics]::FromImage($sheet)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
$i = 0
foreach ($f in $files) {
    $b = New-Object -TypeName System.Drawing.Bitmap -ArgumentList $f.FullName
    $dst = New-Object -TypeName System.Drawing.Rectangle -ArgumentList 0, ($i * ($sh + 2)), $sw, $sh
    $src = New-Object -TypeName System.Drawing.Rectangle -ArgumentList $X, $Y, $W, $H
    $g.DrawImage($b, $dst, $src, [System.Drawing.GraphicsUnit]::Pixel)
    $b.Dispose(); $i++
}
$g.Dispose(); $sheet.Save($Out); $sheet.Dispose()
"$($files.Count) strips of ${W}x$H at $X,$Y (x$Zoom) -> $Out"
