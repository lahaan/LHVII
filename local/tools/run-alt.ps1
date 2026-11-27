# One long trial with thread affinities flipped between two layouts every 20 s (trial.ps1 -Alternate), its
# result written to a file. A = the title's console processor numbers translated to this PC's (console 0-7 = the
# eight cores, 8-15 = their second threads; Windows numbers a core's two threads 2i and 2i+1), so that the five
# recording workers (console mask 1f00) each get a core's second thread instead of sharing two and a half cores;
# B = the masks as the title sets them.
param([string]$Out = 'D:\LEONIDA\tools\alt-cores.txt', [string]$A = '1f00=2aa ff=5555 3fff=5fff 2000=800', [string]$B = '2aa=1f00 5555=ff 5fff=3fff 800=2000', [int]$Wait = 470, [string]$Label = 'alt-cores')
& 'D:\LEONIDA\tools\trial.ps1' -Label $Label -Detail -Alternate "$A|$B" -WaitSeconds $Wait | Select-Object -Last 8 | Out-File $Out -Encoding utf8
