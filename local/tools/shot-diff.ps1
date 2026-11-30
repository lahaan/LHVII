# How much the picture changes between consecutive screenshots of a run (tools\shots\<label>-<s>.png), for a scene
# where the camera stands still: things that pop in and out show as large changed areas.
#   .\shot-diff.ps1 -Label old-pop [-From 300] [-Threshold 48]
# Per pair: the share of pixels whose brightness changed by more than the threshold, and the box they lie in.
param([Parameter(Mandatory)][string]$Label, [int]$From = 0, [int]$Threshold = 48, [string]$Dir = 'D:\LEONIDA\tools\shots')
Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices;
public static class ShotDiff {
    static byte[] Luma(string path, out int w, out int h) {
        using (var b = new Bitmap(path)) {
            w = b.Width; h = b.Height;
            var d = b.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.ReadOnly, PixelFormat.Format24bppRgb);
            var raw = new byte[d.Stride * h]; Marshal.Copy(d.Scan0, raw, 0, raw.Length); b.UnlockBits(d);
            var l = new byte[w * h];
            for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) { int i = y * d.Stride + x * 3; l[y * w + x] = (byte)((raw[i] * 29 + raw[i + 1] * 150 + raw[i + 2] * 77) >> 8); }
            return l;
        }
    }
    // share changed (per mille), box x0 y0 x1 y1, and the changed share per cell of an 8x6 grid
    public static string Compare(string a, string b, int threshold) {
        int w, h, w2, h2; var la = Luma(a, out w, out h); var lb = Luma(b, out w2, out h2);
        if (w != w2 || h != h2) return "sizes differ";
        long n = 0; int x0 = w, y0 = h, x1 = -1, y1 = -1; var cells = new int[48];
        for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) {
            if (Math.Abs(la[y * w + x] - lb[y * w + x]) > threshold) { n++; if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; cells[(y * 6 / h) * 8 + (x * 8 / w)]++; }
        }
        int cw = w / 8, ch = h / 6; string grid = "";
        for (int r = 0; r < 6; r++) { for (int c = 0; c < 8; c++) { int p = cells[r * 8 + c] * 100 / (cw * ch); grid += p >= 30 ? "#" : p >= 10 ? "+" : p >= 2 ? "." : " "; } grid += "|"; }
        return string.Format("{0,5:0.0} % changed, box {1},{2}-{3},{4} of {5}x{6}  [{7}]", n * 100.0 / (w * h), x0, y0, x1, y1, w, h, grid);
    }
}
'@
$files = Get-ChildItem $Dir -Filter "$Label-*.png" | Where-Object { $_.BaseName -match '-(\d+)$' -and [int]$Matches[1] -ge $From } | Sort-Object { [int]($_.BaseName -replace '.*-', '') }
for ($i = 1; $i -lt $files.Count; $i++) {
    '{0,-22} -> {1,-6} {2}' -f $files[$i - 1].BaseName, ($files[$i].BaseName -replace '.*-', ''), [ShotDiff]::Compare($files[$i - 1].FullName, $files[$i].FullName, $Threshold)
}
