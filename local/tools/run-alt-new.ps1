# One trial of the newer save's copy with the recording workers' affinity flipped every 20 s between two layouts
# (trial.ps1 -Alternate), the play camera held still by small injected mouse moves so that both states see one view.
#   A (default): the five recording workers (the title's mask 1f00 = logical 8-12 = two and a half cores) each on
#   the first thread of a core of their own (5540 = logical 6, 8, 10, 12, 14); B: as the title sets them.
param([string]$Out = 'D:\LEONIDA\tools\alt-new.txt', [string]$A = '1f00=5540', [string]$B = '5540=1f00', [int]$Wait = 420, [string]$Label = 'alt-new', [string]$Build = 'zen2')
$then = (0..20 | ForEach-Object { '{0}:0.3:{1}:0' -f (164 + 12 * $_), $(if ($_ % 2) { -3 } else { 3 }) }) -join '+'
& 'D:\LEONIDA\tools\trial.ps1' -Label $Label -Detail -Switches "-Build $Build" -Alternate "$A|$B" -WaitSeconds $Wait `
    -More "VICTORY_DATA_DIR='D:\LEONIDA\tools\data-new'" -Mouse "-At 150 -Seconds 2 -Dx 20 -Then $then" | Select-Object -Last 9 | Out-File $Out -Encoding utf8
Get-Content $Out
