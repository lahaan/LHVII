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
    # The game's window made borderless and the size of its monitor once it is there (tools\fullscreen.ps1): what
    # the AMD driver's frame generation (AFMF) wants; a framed window is not full screen to it. The process to add in
    # the driver's software is victory.exe (cool_fox-main\target\lean), not the title's exe.
    [switch]$Fullscreen,
    # The title's FSR calls served by AMD's PC FidelityFX upscaler (FSR 4.1.2 on this card) instead of its TAA: no dark
    # grid in motion, unlike the console FSR build, and no slower than TAA here. Needs AMD's DLLs in
    # D:\LEONIDA\fidelityfx (from AMD's GitHub, FidelityFX SDK v2.4.0 signedbin; loaded only with AMD's signature).
    [switch]$FsrPc,
    # And FSR 3 frame generation on its frames (implies -FsrPc): about twice the frames shown. Turn the driver's AFMF off.
    [switch]$FrameGen,
    # Frames begin at most this many times a second (VICTORY_FPS_CAP; 0: the title's own 30). For a frame generator
    # outside the game (Lossless Scaling, the driver's), which needs an even rate: a cap a little under what a place gives.
    [double]$FpsCap = 0,
    # Leaves out the choices saved by settings.ps1 (victory-settings.json): tools\trial.ps1 passes it, so a
    # measurement never takes them.
    [switch]$NoSaved,
    [hashtable]$More = @{}
)
# The choices saved by settings.ps1 (Settings.cmd): victory-settings.json next to this file ($env:LEONIDA_SETTINGS_FILE
# names another one). Its console, rayTracing, windowMax, build, pinSubmit and plain count as if given here, unless the
# command line gives that parameter itself; its switches (VICTORY_ name = value, '' takes one away) go over the
# defaults below, and -More goes over them.
$savedSwitches = [ordered]@{}
if (-not $NoSaved) {
    $savedFile = if ($env:LEONIDA_SETTINGS_FILE) { $env:LEONIDA_SETTINGS_FILE } else { Join-Path $PSScriptRoot 'victory-settings.json' }
    if (Test-Path $savedFile) {
        $saved = $null
        try { $saved = Get-Content -Raw $savedFile | ConvertFrom-Json } catch { Write-Host "Saved choices not read ($savedFile): $("$_".Trim())" -ForegroundColor Yellow }
        if ($saved) {
            $taken = @(); $kept = @()
            # parameter = its name in the file, and its value when not given (a choice at it is not named in the line)
            $choices = [ordered]@{ Console = 'console', 'series-s'; WindowMax = 'windowMax', ''; Build = 'build', 'lean'
                                   RayTracing = 'rayTracing', $false; PinSubmit = 'pinSubmit', $false; Plain = 'plain', $false
                                   Fullscreen = 'fullscreen', $false; FpsCap = 'fpsCap', 0
                                   FsrPc = 'fsrPc', $false; FrameGen = 'frameGen', $false }
            foreach ($p in $choices.Keys) {
                $v = $saved.($choices[$p][0])
                if ($null -eq $v) { continue }
                if ($PSBoundParameters.ContainsKey($p)) { $kept += "-$p"; continue }
                try {
                    # (the parameters' ValidateSet still holds: a name it does not know is not taken)
                    if ($choices[$p][1] -is [bool]) { Set-Variable $p ([switch][bool]$v); if ($v) { $taken += "-$p" } }
                    else { Set-Variable $p "$v"; if ("$v" -ne $choices[$p][1]) { $taken += "-$p $v" } }
                } catch { Write-Host "Saved choice $($choices[$p][0])='$v' not taken: $($_.Exception.Message)" -ForegroundColor Yellow }
            }
            if ($saved.switches) {
                foreach ($s in $saved.switches.PSObject.Properties) {
                    if ($s.Name -cmatch '^VICTORY_[A-Z0-9_]+$') { $savedSwitches[$s.Name] = "$($s.Value)"; $taken += "$($s.Name)='$($s.Value)'" }
                    else { Write-Host "Saved switch $($s.Name) left out: not a VICTORY_ name." -ForegroundColor Yellow }
                }
            }
            $line = if ($taken) { $taken -join ' ' } else { 'none differ from the defaults' }
            if ($kept) { $line += " (the command line's $($kept -join ', ') kept)" }
            Write-Host "saved choices ($savedFile): $line"
        }
    }
}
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
# -FsrPc / -FrameGen (2026-11-29): the title's FSR path, its calls served by AMD's PC SDK (after
# crossducking/RAZDA4A-XEN). Measured on the newer save: rendered rate the same as TAA with the upscaler alone (13.6 against
# 13.4), and with frame generation twice the frames shown (12-13 rendered, 24-26 shown).
$fidelityfx = Join-Path $PSScriptRoot 'fidelityfx'
if ($FsrPc -or $FrameGen) {
    if (Test-Path (Join-Path $fidelityfx 'amd_fidelityfx_upscaler_dx12.dll')) {
        $settings.VICTORY_UPSCALER = '7'; $settings.VICTORY_FSR_PC = '1'; $settings.VICTORY_FIDELITYFX_DIR = $fidelityfx
        # (Not VICTORY_TEXTURE_ROOM_PERCENT=86 any more, 2026-11-29: in the owner's first session with it the system's
        # budget fell to 14.3 GB, the line at 86 % came 7 MB under what the card held, and taking textures off the card
        # then blacked out textures in use. At the usual 90 % that session stays under the line.)
        # VICTORY_FRAMEGEN_AHEAD=1 (2026-11-30): its presents are sent ahead like plain ones. Waited for, each cost 4.7 ms
        # on the old route: rendered median 19.8 with the wait, 21.4 sent ahead (22.4 without frame generation).
        if ($FrameGen) { $settings.VICTORY_FIDELITYFX_FRAMEGEN = '1'; $settings.VICTORY_FRAMEGEN_AHEAD = '1' }
    } else {
        Write-Host "No AMD FidelityFX DLLs in ${fidelityfx}: -FsrPc and -FrameGen left out (the title's TAA instead)." -ForegroundColor Yellow
    }
}
# Added 2026-11-28 (fourth round; ports from trustno1-coder/VIctory-NVIDIA and Op-lite, each measured on this PC by
# flipping it every 8 s inside one run; -Plain turns them off):
# - VICTORY_TABLE_NAMED_ONLY=1: a draw's descriptor table gets only the slots its shaders can read (31-46 % of the
#   slots a frame are no longer made; its check mode, =verify, found no slot read that was not made). Heavy scenes
#   about 5 % faster. For the first minutes of a run a background thread works out what each program reads.
# - VICTORY_WC_NO_BACK=1 with VICTORY_WC_NO_BACK_MIN_KB=1024: what shaders write into card copies of write-combined
#   title memory of 1 MB and more is not fetched back (the title's processor does not read such memory). Frames
#   3-4 % shorter, "copying back" 8 MB -> 0.6 MB a frame in the newer save; the picture's brightness did not change
#   between the on and off phases. If a scene ever goes dark or flickers: -More @{VICTORY_WC_NO_BACK='0'}.
# - VICTORY_TEXTURE_HASH_8=0: textures in guarded view memory are hashed whole every 64th frame, not every 8th
#   (30-45 MB a frame on the submitting thread; no change the guard had not seen in any run). Frames 2.5-4 % shorter.
# - VICTORY_BACK_POOL=1 (a switch of 2026-11-27, off until now): the read-back buffers of textures copied back are kept
#   and used again, not made by each list and destroyed at its reset (in a profile of the newer save: 110 ms of every
#   second in the driver making them and 70 ms making and freeing their allocations). Frames 2.6 % shorter in every
#   stretch of a run (22 cycles).
# In the binary and on without a setting: the placed-view table kept small (it filled in half an hour and then grew
# without end: VICTORY_PLACED_NORMAL, VICTORY_OWNERLESS_VIEWS), page numbers given again (VICTORY_PAGE_REUSE), raw
# views kept inside their buffers (VICTORY_RAW_VIEW_CLAMP), new host lists left open (VICTORY_FRESH_OPEN), helper
# threads woken one per job (VICTORY_WIDE_WAKE), exact texture refreshes without waiting (VICTORY_EXACT_NO_WAIT),
# pipelines with static samplers kept out of the pipeline library; and the mouse (VICTORY_MOUSE=stick: it is the
# pad's right stick, buttons on the triggers, F8 frees the cursor; VICTORY_MOUSE_SENS, VICTORY_MOUSE_INVERT_Y).
$settings.VICTORY_TABLE_NAMED_ONLY = '1'; $settings.VICTORY_WC_NO_BACK = '1'; $settings.VICTORY_WC_NO_BACK_MIN_KB = '1024'
$settings.VICTORY_TEXTURE_HASH_8 = '0'; $settings.VICTORY_BACK_POOL = '1'
# - VICTORY_ACTIVATE_RAYS=1 (2026-11-28 evening; VIctory-NVIDIA runs it by default since its 64d4931): the pass that
#   refreshes the light probes runs although the title's ray tracing is off. Left out, the probes kept stale values:
#   at night palms and trees were magenta and the far shore had a violet band (pictures of the same view with and
#   without, tools\shots\violet-a/b/c-260.png). No change of frame rate. With it the binary also drops the probes'
#   violet leftovers before they light anything (VICTORY_AMBIENT_VIOLET=0: keeps them).
$settings.VICTORY_ACTIVATE_RAYS = '1'
# - VICTORY_MESH_LAUNCH=1 (2026-11-29): a mesh draw's indirect record read by an amplification stage on the card,
#   not clamped by a pass of ours first (after stellarr-studio/kelvaroq). Switched every 8 s, one switch a run: frames
#   1.4-3.5 % shorter in five runs (0.965, 0.972, 0.986 newer save; 0.986, 0.998 old route). Its compiled stage is a
#   file outside the checkout (the repository takes no compiled bytes), so it is on only when that file is there.
#   The first run with it translates every shader again.
# - VICTORY_UPLOAD_POOL=1 (2026-11-30, after VIctory-NVIDIA 924911fb): a list's copy sources are taken from a pool, not
#   made one per copy (9,000 buffers made in 6 minutes became 134). Switched every 8 s: frames 2.5 % shorter on the
#   newer save (0.975, 21 cycles), 4 % in the old route's heavy scene (0.959, 13 cycles).
$settings.VICTORY_UPLOAD_POOL = '1'
$launchCode = Join-Path $PSScriptRoot 'tools\launch.dxil'
if (Test-Path $launchCode) { $settings.VICTORY_MESH_LAUNCH_CODE = $launchCode; $settings.VICTORY_MESH_LAUNCH = '1' }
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
    # (the fourth round's)
    foreach ($k in 'TABLE_NAMED_ONLY', 'WC_NO_BACK', 'WC_NO_BACK_MIN_KB', 'TEXTURE_HASH_8', 'BACK_POOL', 'ACTIVATE_RAYS', 'MESH_LAUNCH', 'UPLOAD_POOL') { $settings.Remove("VICTORY_$k") }
    $settings.VICTORY_AMBIENT_VIOLET = '0'
    foreach ($k in 'PLACED_NORMAL', 'OWNERLESS_VIEWS', 'PAGE_REUSE', 'RAW_VIEW_CLAMP', 'FRESH_OPEN', 'EXACT_NO_WAIT') { $settings["VICTORY_$k"] = '0' }
    $settings.VICTORY_WIDE_WAKE = 'all'; $settings.VICTORY_LIBRARY_STATIC_SAMPLERS = '1'
}
if ($RayTracing) { $settings.VICTORY_BVH_BUILDER = '1' }
if ($WindowMax) { $settings.VICTORY_WINDOW_MAX = $WindowMax }
if ($FpsCap -gt 0) { $settings.VICTORY_FPS_CAP = $FpsCap.ToString([System.Globalization.CultureInfo]::InvariantCulture) }
# The saved switches (read at the top): after the defaults (a saved VICTORY_UPSCALER goes over the Series S line's), before -More.
foreach ($k in $savedSwitches.Keys) { if ($savedSwitches[$k] -eq '') { $settings.Remove($k) } else { $settings[$k] = $savedSwitches[$k] } }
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
if (-not $env:VICTORY_LOG -and -not $env:RUST_LOG) { $env:VICTORY_LOG = 'victory_gpu::copystat=info,victory_gpu::host=info,victory_gpu::residency=info,victory_hle::modules::xgamesave=info,victory_hle::remap=info,warn' }
# (Since 2026-11-28 afternoon also victory_gpu::host: the frame rate line, so that a play session's log says how fast
# it ran and when it slowed; tools\fps.ps1 <log> reads it. Some 35 MB of log an hour.)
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
if ($Fullscreen) {
    Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'tools\fullscreen.ps1')
}
Push-Location $PSScriptRoot
try { cmd /c "`"$victory`" run `"$exe`" --console $Console --execute 2>&1" | Tee-Object -FilePath $log } finally { Pop-Location }
