# Starts the title with VIctory built from D:\LEONIDA\cool_fox-main (target\diag).
# Settings: the residency set of Play-VIctory.cmd (Series S), which is also the AMD fork's
# scripts\play.ps1 set plus small buffers on the card (levels-on-demand is off since 2026-11-26).
#
#   .\play.ps1                    Series S profile (fits 32 GB RAM / 16 GB card)
#   .\play.ps1 -Console series-x  Series X profile (the AMD fork measured 40-46 GB of memory with it)
#   .\play.ps1 -Fast              adds JOIN_PARTS and UPLOAD_AHEAD (ran 199 s in the world without a fault; not shown
#                                 to be faster). VICTORY_THIN is left out: with it the GPU device was lost 12-29 s into
#                                 the world in every run of 2026-11-26. It is a race between the threads that translate
#                                 lists: VICTORY_THIN_THREADS=1 ran 199 s without a fault (but slower than without
#                                 THIN), 2 threads lost the device after 101 s, 4 after 38 s.
#   .\play.ps1 -Safe              the default now; kept so the old command still works
#   .\play.ps1 -RayTracing        the title's ray-traced indirect light (lit interiors, about a third slower)
#   .\play.ps1 -WindowMax 1920x1080
#   .\play.ps1 -More @{VICTORY_PANEL='1'}     any other VICTORY_ switch
# Run it from a normal window, not as administrator (the driver keeps its shader cache elsewhere then).
param(
    [ValidateSet('series-s', 'series-x')][string]$Console = 'series-s',
    [switch]$Safe,
    [switch]$Fast,
    [switch]$RayTracing,
    [string]$WindowMax,
    # Which build. target\zen2 (the default since 2026-11-26): the current source with the local changes
    # (shadow.rs card_dirty, VICTORY_CARD_TOUCHED=0 turns it off; descriptor\host.rs slot sets, VICTORY_SLOT_SETS=0;
    # texture.rs staging table behind a reader/writer lock; the device asked about every 50 ms), whole-program
    # optimised for Zen 2. Measured from one save point: about 15.0 -> 17 frames a second in the steady stretch.
    # Measured without gain and left off: VICTORY_STAGING_SPARE=8 with VICTORY_SCRATCH_SPARE_MB=512 (fewer
    # buffers made, 0.6 GB more memory), VICTORY_INPLACE=1, VICTORY_GUARD_REST=9000, VICTORY_MAP_THREADS=8.
    # Built with: $env:RUSTFLAGS='-Ctarget-cpu=znver2'; cargo build --locked --profile zen2 -p victory --features diagnostics
    # target\diag: the fork's code as downloaded, built 2026-11-26 14:05 and not rebuilt since (rebuilding it
    # now would take the changed source).
    # upstream: avatarmanz/VIctory-7900XTX main (commit 2de9980, 2026-11-26) in D:\LEONIDA\upstream-av, built with
    # cargo build --locked --profile diag -p victory --features diagnostics. Has the VICTORY_PORT_* switches.
    # lean (2026-11-27): the zen2 code without the diagnostics feature (no counting of allocations, no timers around
    # every step, no frame account): target\lean, built with
    # $env:RUSTFLAGS='-Ctarget-cpu=znver2'; cargo build --locked --profile lean -p victory
    # pgo: the same built with a profile of a run (tools\pgo.ps1), in target\pgo.
    # target\lean is the default since 2026-11-27 (second round): 1-2 fps faster than zen2 with the same source. It has
    # no diagnostics (no copystat lines, no VICTORY_AB, VICTORY_PROFILE or VICTORY_TIMELINE): -Build zen2 for those.
    [ValidateSet('diag', 'zen2', 'upstream', 'lean', 'pgo', 'pgo-gen', 'next', 'ref')][string]$Build = 'lean',
    # Keeps VIctory's submitting thread (victory-submit) on physical core 7 (logical 14-15, mask c000), where the
    # title pins none of its threads (D:\LEONIDA\tools\pin.exe). Measured 2026-11-26: steady stretch the same, the
    # streaming stretch's worst 5 s never below 4.5 fps in 3 runs (2.2-6.1 without); not proven.
    [switch]$PinSubmit,
    # Turns off what was changed on 2026-11-27 (the copies by 32-byte moves, the reuse of rounds over the heaps'
    # records, the unwatched memory compared before it is copied, VICTORY_LAND_ECHO): the settings of 2026-11-26 with
    # the same binary. For telling whether a fault is one of those changes'.
    [switch]$Plain,
    [hashtable]$More = @{}
)
$victory = if ($Build -eq 'upstream') { Join-Path $PSScriptRoot 'upstream-av\target\diag\victory.exe' }
           else { Join-Path $PSScriptRoot "cool_fox-main\target\$Build\victory.exe" }
$gameDir = Join-Path $PSScriptRoot 'victory'
$exe = Join-Path $gameDir 'game_scarlett_master.exe'
if (-not (Test-Path $victory)) { Write-Host "No $victory. Build it: cargo build --locked --profile diag -p victory --features diagnostics"; return }
if (-not (Test-Path $exe)) { Write-Host "No $exe."; return }

$settings = @{
    VICTORY_TEXTURE_NO_WAIT = '1'; VICTORY_RELAY = '2'; VICTORY_WIDE_BACK = '1'; VICTORY_CARD_REHASH_RUNS = '1'
    VICTORY_JOIN_COPIES = '1'; VICTORY_INDIRECT_WINDOW = '1'; VICTORY_RELAY_COPY = '1'; VICTORY_CARD_STEPS = '2'
    VICTORY_INDIRECT_BATCH = '2'; VICTORY_MAP_THREADS = '1'; VICTORY_CARD_AWAKE = '1'; VICTORY_SHOW_AFTER = '1'
    VICTORY_AMBIENT = '0.8'; VICTORY_AMBIENT_AIR = '1.5'
    # VICTORY_LEVELS_ON_DEMAND was '1' until 2026-11-26 evening. '0' measured better on this PC (6900 XT 16 GB):
    # streaming stretch 7-13 fps instead of 2-9, median 12.1/12.7 instead of 9-11.7, card 11-11.8 GB instead of
    # 13.7-14.2, no passes left without room (800-1,300 before). Steady stretch the same.
    VICTORY_LEVELS_ON_DEMAND = '0'; VICTORY_CARD_BUFFERS_MIN_KB = '64'
    VICTORY_D3D12_DRED = 'light'   # on a GPU failure crashes.log names the list and command it stopped in
    VICTORY_PIPELINE_BOOK = '1'    # writes down the pipelines drawn with, for `victory warm --used`
    # Submissions prepared and sent by a thread of VIctory's, not by the title's render thread. VICTORY_THIN
    # turns this on too; alone it ran two 200 s tests on this PC without a fault (2026-11-26) and the busy
    # stretch of the test went from 10-12 to 12.8-15 frames a second. '0' in -More turns it off.
    VICTORY_ASYNC_SUBMIT = '1'
}
# VICTORY_LAND_ECHO was '0' here (the fork's -Safe set) until 2026-11-27. On (the fork's own default) it stops what a
# landing brought down from the card from going up again: measured in one run, switched every 8 s (VICTORY_AB), the
# steady stretch's frame 51.4/53.9 ms off, 49.2/52.3 ms on. With the local change to unwatched memory
# (VICTORY_WHOLE_WIDE) it also covers a 21 MB buffer of the title's heap that went up and down whole every frame.
$settings.VICTORY_UNDER_WIDE = '0'; $settings.VICTORY_LAND_ECHO = '1'
# Added 2026-11-27 (second round), each measured on this PC in the trial's scenes; -Plain turns them off:
# - VICTORY_SOFT_VIEWS=copies: the views of the title's batch page-mapping copies are kept in the layer's books and
#   mapped only when touched (ported from the fork Op-lite/victory-scarlett). The streaming stretch runs at 12-17 fps
#   instead of 7-11; its check mode (=verify) found no differing page.
# - VICTORY_PORT_CONSTANTS=1: upstream's renderer port 1, the title's 185 MB constants heap read by the card in
#   place (no uploads, no fills). Steady stretch 21-22 fps instead of 19-21; the submitting thread runs 45 ms a frame
#   instead of 50.
# - The three draw-table switches below showed no gain in in-run comparisons (within 3 % either way): off.
$settings.VICTORY_SOFT_VIEWS = 'copies'; $settings.VICTORY_PORT_CONSTANTS = '1'
$settings.VICTORY_BUFFER_VIEWS = '0'; $settings.VICTORY_RETIRE_BATCH = '0'; $settings.VICTORY_STATE_ROOM = '0'
# - VICTORY_PORT_CBV=1: upstream's renderer port 5 on top of port 1: translated shaders read constant buffers as raw
#   bytes where the title has them (7,500 tables' constant buffers a frame no longer copied). Median of three runs
#   each 17.2-17.5 against 16.4-17.1 without. The first run with it translates every shader again (half a minute at
#   2 fps once the world starts loading); those translations are kept apart from the others.
# - VICTORY_PORT_JOURNAL=1 with VICTORY_HEAP_SYNC_REUSE=0: upstream's renderer port 7 decides which round over the
#   heaps' records a submission may take (it knows of waits met later and of the layer's own writes into a heap);
#   the local reuse of 2026-11-27 morning did not, and a review found it could take a round that began too early.
$settings.VICTORY_PORT_CBV = '1'; $settings.VICTORY_PORT_JOURNAL = '1'; $settings.VICTORY_HEAP_SYNC_REUSE = '0'
# Added 2026-11-27 evening (third round):
# - VICTORY_UPSCALER=6: the title's own TAA upscaler in place of the console build of AMD FSR that the Series S
#   profile picks (a switch of upstream's, crates\victory-loader\src\resolution.rs). With FSR the picture goes dark
#   with a fine grid and ghosts of the last view for as long as the camera turns, and takes some 40 frames to settle
#   (frames captured inside the layer, so not the driver's frame generation); with TAA the frames stay sharp. On the
#   old save's route: median 16.7 against 15.7, heavy scene 16.7-17.8 against 16.3-16.6, 11 % less processor time a
#   frame. '7' in -More is FSR again. (FSR's two missing clears are implemented since, VICTORY_UAV_CLEAR; that alone
#   did not cure it.)
# - VICTORY_AMBIENT_HOLD (on in the binary, "0.8,8"; '0' in -More: off): without ray tracing a room's light is
#   estimated from what the picture shows, so turning from a window to a wall went black within a few frames; the
#   light that left the picture is now held for some seconds.
# - The card's memory: every 30 s the log has a "sizes:" line (victory_gpu::residency); when the card is full, copies
#   of textures only stale descriptor slots still hold are taken off it (VICTORY_EVICT; '0' in -More: off, textures
#   wait instead as before), and the smaller VICTORY_ORPHAN_WATCH, VICTORY_REQUEUE_SWEEP, VICTORY_ADMIT_RESIDENT,
#   VICTORY_REMAP_RESCAN, VICTORY_DUE_TURNS (each on, '0' turns it off).
# Tried the same evening without gain or worse: VICTORY_THIN=1 (survives now, median 14.5 against 15.7), -Fast,
# VICTORY_PORT_DESCRIPTORS=1, VICTORY_OUTPUT=2560x1440 on Series S (the title stops at its start); VICTORY_PORT_GUARD=1
# gave 2 % in one run's flips and is still not reviewed together with soft views.
if ($Console -eq 'series-s') { $settings.VICTORY_UPSCALER = '6' }
if ($Fast -and -not $Safe) {
    $settings.VICTORY_JOIN_PARTS = '8'; $settings.VICTORY_UPLOAD_AHEAD = '1'
}
if ($Plain) {
    $settings.VICTORY_COPY_WIDE = '0'; $settings.VICTORY_HEAP_SYNC_REUSE = '0'; $settings.VICTORY_WHOLE_WIDE = '0'
    $settings.VICTORY_LAND_ECHO = '0'
    $settings.Remove('VICTORY_SOFT_VIEWS'); $settings.Remove('VICTORY_PORT_CONSTANTS'); $settings.Remove('VICTORY_PORT_CBV'); $settings.Remove('VICTORY_PORT_JOURNAL')
    $settings.Remove('VICTORY_UPSCALER'); $settings.VICTORY_AMBIENT_HOLD = '0'; $settings.VICTORY_UAV_CLEAR = '0'; $settings.VICTORY_PIPELINE_SCRATCH = '0'
    foreach ($k in 'EVICT', 'ORPHAN_WATCH', 'REQUEUE_SWEEP', 'ADMIT_RESIDENT', 'REMAP_RESCAN', 'DUE_TURNS') { $settings["VICTORY_$k"] = '0' }
    foreach ($k in 'KEEP_QUICK', 'TWIN_LOOK', 'COPY_BATCH', 'VIEWS_SHARDED', 'BACK_NO_WAIT', 'FOUND_LOOSE') { $settings["VICTORY_$k"] = '0' }
}
if ($RayTracing) { $settings.VICTORY_BVH_BUILDER = '1' }
if ($WindowMax) { $settings.VICTORY_WINDOW_MAX = $WindowMax }
foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }

# Other VICTORY_ settings left over in this window go; cache and data folders stay if set.
$paths = 'VICTORY_CACHE_DIR', 'VICTORY_DATA_DIR'
Get-ChildItem Env:VICTORY_* | Where-Object { $_.Name -notin $paths } | ForEach-Object { Remove-Item "Env:$($_.Name)" }
foreach ($k in $settings.Keys) { Set-Item "Env:$k" $settings[$k] }
$env:VICTORY_GAME_DIR = $gameDir
# Warnings, plus the memory line every few seconds (private bytes, RAM free, commit left).
# (Since 2026-11-27 also each save the title writes: "game save written container=... bytes=...". The big one is
# the container SARC0015; "Player" is a 2 KB file rewritten at every start.)
# (Since 2026-11-27 evening also victory_gpu::residency: every 30 s one line with what is on the card and in memory
# and what was let go or evicted, in every build: what a long session's log needs to show what grows.)
if (-not $env:VICTORY_LOG -and -not $env:RUST_LOG) { $env:VICTORY_LOG = 'victory_gpu::copystat=info,victory_gpu::residency=info,victory_hle::modules::xgamesave=info,warn' }
$env:NO_COLOR = '1'

# The world takes 25-35 GB for the title alone. With less commit (RAM + page file) than that
# plus the rest of Windows, the GPU device is lost some 20 s after the world starts.
$os = Get-CimInstance Win32_OperatingSystem
$limitGb = [math]::Round($os.TotalVirtualMemorySize / 1MB, 1); $leftGb = [math]::Round($os.FreeVirtualMemory / 1MB, 1)
if ($leftGb -lt 40) {
    Write-Host "WARNING: only $leftGb GB of commit left (limit $limitGb GB). The world needs about 40 GB left:" -ForegroundColor Yellow
    Write-Host "         set a larger page file (SystemPropertiesPerformance > Advanced > Virtual memory) and close other programs." -ForegroundColor Yellow
}

# Everything the run prints is also kept in a file (the newest 10 are kept).
$logs = Join-Path $env:LOCALAPPDATA 'victory\logs'
New-Item -ItemType Directory -Force $logs | Out-Null
Get-ChildItem $logs -Filter 'run-*.log' | Sort-Object LastWriteTime -Descending | Select-Object -Skip 9 | Remove-Item -Force
$log = Join-Path $logs ("run-{0:yyyyMMdd-HHmmss}.log" -f (Get-Date))
Write-Host "log: $log"

if ($PinSubmit) {
    $pinner = Join-Path $PSScriptRoot 'tools\pin.exe'
    Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command',
        "`$t0 = Get-Date; do { Start-Sleep 2; `$p = Get-Process victory -ErrorAction SilentlyContinue | Select-Object -First 1 } until (`$p -or ((Get-Date) - `$t0).TotalSeconds -gt 120); if (`$p) { & '$pinner' `$p.Id c000 victory-submit }"
}
Push-Location $PSScriptRoot
try { cmd /c "`"$victory`" run `"$exe`" --console $Console --execute 2>&1" | Tee-Object -FilePath $log } finally { Pop-Location }
