# A build optimised with the profile of a run (profile-guided optimisation), in three steps:
#   .\pgo.ps1 -Step instrument   builds target\pgo-gen\victory.exe, which counts as it runs (slower)
#   .\pgo.ps1 -Step run          one trial with that build; its counts land in D:\LEONIDA\pgo-data\*.profraw when the
#                                process ends by itself (the trial closes the window; a killed process writes nothing)
#   .\pgo.ps1 -Step use          merges the counts and builds target\pgo\victory.exe with them (play.ps1 -Build pgo)
# Not to be run while a trial runs (trial.ps1 waits for compilers; this script waits for the trial's flag).
param([ValidateSet('instrument', 'run', 'use')][string]$Step, [switch]$Diagnostics)
$src = 'D:\LEONIDA\cool_fox-main'; $data = 'D:\LEONIDA\pgo-data'
$flag = 'D:\LEONIDA\tools\TRIAL_RUNNING'
$features = if ($Diagnostics) { @('--features', 'diagnostics') } else { @() }
function Wait-Trial { while (Test-Path $flag) { Start-Sleep 5 } }
Push-Location $src
try {
    switch ($Step) {
        'instrument' {
            Wait-Trial
            Remove-Item "$data\*" -ErrorAction SilentlyContinue; New-Item -ItemType Directory -Force $data | Out-Null
            $env:RUSTFLAGS = "-Ctarget-cpu=znver2 -Cprofile-generate=$data"
            $env:CARGO_TARGET_DIR = "$src\target\pgo-gen-dir"
            cargo build --locked --profile pgo -p victory --features pgo-dump @features 2>&1 | Select-Object -Last 3
            Remove-Item Env:RUSTFLAGS, Env:CARGO_TARGET_DIR
            New-Item -ItemType Directory -Force "$src\target\pgo-gen" | Out-Null
            Copy-Item "$src\target\pgo-gen-dir\pgo\victory.exe", "$src\target\pgo-gen-dir\pgo\victory.pdb" "$src\target\pgo-gen\" -Force
        }
        'run' {
            & 'D:\LEONIDA\tools\trial.ps1' -Label 'pgo-gen' -Switches '-Build pgo-gen' -More "VICTORY_LOG='victory_gpu::host=info,warn'" -WaitSeconds 270
            Get-ChildItem $data -Filter '*.profraw' | Format-Table Name, Length
        }
        'use' {
            Wait-Trial
            $tool = Get-ChildItem "$(rustc --print sysroot)\lib\rustlib" -Recurse -Filter 'llvm-profdata.exe' | Select-Object -First 1
            & $tool.FullName merge -o "$data\merged.profdata" (Get-ChildItem $data -Filter '*.profraw').FullName
            $env:RUSTFLAGS = "-Ctarget-cpu=znver2 -Cprofile-use=$data\merged.profdata -Cllvm-args=-pgo-warn-missing-function"
            cargo build --locked --profile pgo -p victory @features 2>&1 | Select-String 'Finished|^error' | Select-Object -Last 3
            Remove-Item Env:RUSTFLAGS
        }
    }
} finally { Pop-Location }
