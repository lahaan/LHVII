# Brings an agent's copy of the source (D:\LEONIDA\wt\<name>) into D:\LEONIDA\cool_fox-main: every file that differs
# from D:\LEONIDA\wt\base is merged three ways (git merge-file: ours = main's file, base = wt\base's, theirs = the
# agent's); files new in the copy are copied. Conflicts are left marked in main's file and listed.
#   .\merge-agent.ps1 a1 [-DryRun] [-Only 'draw.rs','descriptor.rs']
# A backup of every file it changes goes to D:\LEONIDA\wt\backup-<name>-<time>\.
param([Parameter(Mandatory)][string]$Name, [switch]$DryRun, [string[]]$Only = @(), [string]$From = 'base')
$base = "D:\LEONIDA\wt\$From";$theirs = "D:\LEONIDA\wt\$Name"; $main = 'D:\LEONIDA\cool_fox-main'
$backup = "D:\LEONIDA\wt\backup-$Name-$(Get-Date -Format HHmmss)"
$files = Get-ChildItem $theirs -Recurse -File | Where-Object { $_.FullName -notmatch '\\(target|\.git)\\' }
$changed = 0; $conflicts = @()
foreach ($f in $files) {
    $rel = $f.FullName.Substring($theirs.Length + 1)
    if ($Only.Count -and -not ($Only | Where-Object { $rel -like "*$_" })) { continue }
    $b = Join-Path $base $rel; $m = Join-Path $main $rel
    if (-not (Test-Path $b)) {
        "new      $rel"
        if (-not $DryRun) { New-Item -ItemType Directory -Force (Split-Path $m) | Out-Null; Copy-Item $f.FullName $m -Force }
        $changed++; continue
    }
    if ((Get-FileHash $b).Hash -eq (Get-FileHash $f.FullName).Hash) { continue }
    $changed++
    if (-not (Test-Path $m)) { "MISSING in main: $rel"; continue }
    if ($DryRun) {
        $tmp = Join-Path $env:TEMP "merge-dry-$([guid]::NewGuid().ToString('N'))"; Copy-Item $m $tmp
        git merge-file -q $tmp $b $f.FullName 2>$null; $n = $LASTEXITCODE; Remove-Item $tmp
    } else {
        $to = Join-Path $backup $rel; New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null; Copy-Item $m $to
        git merge-file -L main -L base -L $Name $m $b $f.FullName 2>$null; $n = $LASTEXITCODE
    }
    $lines = (git diff --no-index --numstat $b $f.FullName) -split "`t"
    "{0,-8} {1}  (+{2} -{3})" -f $(if ($n -eq 0) { 'merged' } else { "CONFLICT" }), $rel, $lines[0], $lines[1]
    if ($n -ne 0) { $conflicts += "$rel ($n)" }
}
# Files the agent deleted are not followed (none expected).
"$changed files; conflicts: $(if ($conflicts) { $conflicts -join ', ' } else { 'none' })$(if (-not $DryRun -and $changed) { "; backup in $backup" })"
