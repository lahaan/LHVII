# Local notes: one PC (RX 6900 XT 16 GB, Ryzen 7 3700X, 32 GB)

This branch is codec-d/cool_fox at f4b48ad plus changes made while tuning it
for one machine: Windows 11, Ryzen 7 3700X, 32 GB RAM, Radeon RX 6900 XT
16 GB (driver 32.0.21045.29003), Series S profile, ray tracing off. Nothing
here was tested on any other PC. No game files are in the repository; the
tools refuse to write game-derived output under the checkout.

## How it is run and measured

- `local/play.ps1` is the launcher (it expects the layout `D:\LEONIDA`:
  this checkout as `cool_fox-main`, the dump as `victory`, the tools as
  `tools`). It runs `target\lean\victory.exe`, built with
  `$env:RUSTFLAGS='-Ctarget-cpu=znver2'; cargo build --locked --profile lean -p victory`;
  measuring (`trial.ps1`, `-Build zen2`) uses `target\zen2\victory.exe`, the
  same with `--profile zen2 ... --features diagnostics`.
- `local/tools/trial.ps1 -Label <text> [-More "VICTORY_X='1'"]` starts a run
  with scripted pad presses from one save point, closes it, and prints frames
  a second per 5-second log interval, the submitting thread's time a frame and
  whether the device was lost.
- Not in the repository (the asset policy's allowlist has no `.py` or `.cpp`):
  the readers kept beside the checkout in `D:\LEONIDA\tools`. `intervals.py
  <run log>` gives a table per interval; `prep.py <run log>` the submitting
  thread's stages per interval and `at.py <run log> <second>` one interval's
  lines (both want `trial.ps1 -Detail`); `analyze.py`, `whole.py`,
  `callers.py` and `callees.py` read a `VICTORY_PROFILE` file; `tlwaits.py`,
  `tlbusy.py` and `tlwake.py` a `VICTORY_TIMELINE` trace (who waits for whom);
  `pin.cpp`, `threads.cpp` and `spread.cpp` list and set thread affinity;
  `copybench.cpp` measures the ways to copy.
- `VICTORY_AB=<seconds>,<switch>[,<switch>]` (diagnostics builds) turns
  switches on and off while the title runs and logs each phase's frame times
  (log target `victory_gpu::ab`): two settings in the same scene of one run,
  which comparing runs cannot give.
- A run has the same shape each time: loading in, a steady stretch of about
  nine intervals, a streaming stretch, a mixed stretch, and from about 250 s
  in the world a heavy scene that stays the same for minutes (a plane over a
  bridge, 3,550 draws and 38 submissions a frame: "the tail"). `trial.ps1
  -WaitSeconds 385` reaches it; its frame rate repeats to about half a frame a
  second between runs, the stretches before it to one or two.
- `trial.ps1 -Shots '110,230,330'` keeps pictures of the screen
  (`tools\shots`), `-Alternate '<pairs>|<pairs back>'` flips thread affinities
  every 20 s (`altaff.ps1`, `altfps.ps1`). `tools\queue.ps1` runs a list of
  trials unattended; `tools\ab.ps1 <log>` reads `VICTORY_AB` phases cycle by
  cycle; `tools\fps.ps1 <log>` gives a run's frame rate from the line every
  build prints (`victory_gpu::host=info`), which builds without the
  diagnostics feature need. `tools\merge-agent.ps1` merges a copy of the
  source three ways into the checkout.

## Where it stands (2026-11-27, evening of the second round)

With the launcher's settings and the build without diagnostics (`play.ps1
-Build lean`): steady stretch 22-24 fps (it was 16.5-18.7 two days before,
19-21 in the morning), streaming stretch 9-19, the tail 17-18.3. The median
of a 385 s test run is 17.2-17.8 (12.0-12.2 in the morning with the same
test). The diagnostics build (`zen2`) is 1-2 fps slower throughout. The goal
of 20 is met in the steady stretch only.

A run of 30 minutes with these settings (`tools\run-soak.ps1`: the test's
route, then the title left to itself in the tail's scene) kept the device,
17.4 fps median, never under 12.7 after the first five minutes, 1,200
command allocators alive at most, no warning that the short runs do not
have. It did not go through the open world.

What sets the frame now (`tools\prep.py`, `VICTORY_PROFILE`,
`VICTORY_TIMELINE`, the other fork's notes on the title's own gates):

- The title lets two frames be in flight and starts recording frame N+2 only
  when frame N has run on the card and landed. So a frame takes about
  max(R + 4, (R + L) / 2, the submitting thread's work) ms, with R the time
  its five recording workers need (our list calls) and L the time from the
  end of recording to the landing. Returning from the present earlier
  (`VICTORY_SUBMIT_FRAMES=2`) does nothing for that reason.
- Steady: the submitting thread, 33-35 ms of a 45 ms frame.
- The tail: with renderer port 1 the submitting thread idles 15 ms a frame
  (38-42 of 60 ms). The five recording threads are each inside our list
  calls 56 % of the time (`draw::State::tables` 1.5-1.7 thread-seconds a
  second, with no callee above 5 % of it: view making, look-ups, holding
  what a slot shows). Their processors are 2.5 cores: the title pins them
  to logical processors 8-12.
- Streaming: soft views took the page-mapping copies away. What is left is
  a dip of 10-15 s at 7-11 fps (115 ms a frame in a timeline of it): the
  submitting thread idles 26-49 ms a frame there, the sixteen DirectStorage
  workers run five cores' worth of decompression, 105 MB of textures a frame
  go up, the heaps' records take 40-64 ms a frame of their thread (the
  submitting thread waits 13 ms a frame for them), one title thread sits in
  `XMemMapPhysicalPages` 38 % of the time, and ready threads wait 7 ms a
  frame for a processor. The console decompresses in hardware; this PC has
  no processor left for it.
- The card's 3D engine is a third busy throughout.

## Third round (2026-11-27, evening): the picture in motion, the card's memory

A 39-minute play session on the second round's settings kept the device (the
bounded allocators held) and reached a new save, in a house. Three things were
reported from it: 9-11 frames a second there, a picture that got worse with
play time (textures popping in and out) until a restart, and black things
that move along when the camera turns, with the driver's frame generation on.

**How this round was measured.** Runs from the new save cannot be compared
with one another: the character starts in another place each time (kitchen,
bathroom, deck, sofa) and an idle camera cuts between views (5,400 draws a
frame at about 12.4 frames a second, 11,000 at about 8.5). Speed is compared
on the old save's route again (`trial.ps1 -More "VICTORY_DATA_DIR='<copy of
the old data folder>'"`) or by flipping a switch inside one run
(`VICTORY_AB`); the new save serves for the picture. Pictures are the frames
the layer itself shows, every 8th (`VICTORY_CAPTURE=<folder>` with
`VICTORY_CAPTURE_WORLD=1`, diagnostics build), with the camera turned by
scripted keys (`trial.ps1 -MoreKeys '200-212:L'`; `gameinput.rs` now gives
scripted W/A/S/D and I/J/K/L to a connected pad's sticks too).

**Where it ends.** With the evening's settings (TAA, the memory changes, the
hold of indoor light) the old route gives, on the lean build: median 18.5
frames a second (17.2-17.9 at the end of the second round), steady stretch
24-26 (22.4-23.5), heavy scene 18.1-18.9 (17-18.3); one run. The diagnostics
build: 16.5, 22-24 and 16.2-17.1. FSR's upscaler also owned the 21 MB buffer
that was fetched back whole every frame; with TAA it is not there.

**The black things are the layer's, not the driver's frame generation.** Two
causes, both in frames captured before presentation:

1. On the Series S profile the title upscales with the console build of AMD
   FSR (`amd_fidelityfx_upscaler_xbox.dll`, mapped as a title DLL, its calls
   translated like the title's). While the camera turns the frame is dark with
   a fine grid and shows ghosts of the last view; it settles some 40 frames
   after the turn ends. With the title's own TAA the frames stay sharp
   (`-Console series-x` showed it; `VICTORY_UPSCALER=6`, upstream's
   `victory-loader/src/resolution.rs` brought over, gives it on Series S).
   The launcher now sets `VICTORY_UPSCALER=6`. On the old route: median 16.7
   against 15.7 and 16.2, heavy scene 16.7-17.8 against 16.1-16.6, 492 ms of
   processor time a frame against 534-554.
   FSR called two things no fork had: `ClearUnorderedAccessViewUint`/`Float`
   (list slots 53 and 54) and a pipeline-state query (slot 0x58, the scratch a
   pipeline needs). Both are implemented (`list/uav_clear.rs`,
   `draw/uav_slot.rs`, `VICTORY_UAV_CLEAR`, `VICTORY_PIPELINE_SCRATCH`; two
   tests on the device). FSR's ghosts are still there with them: not found
   yet (its motion vectors or depth inputs are the next suspects).
2. Without ray tracing a room's indirect light is a stand-in estimated from
   the light the picture itself shows (`ambient.rs`). Turning from a window
   to a wall, each frame's estimate came from a darker frame: black within a
   few frames, back when the window was. `VICTORY_AMBIENT_HOLD=<share>,<s>`
   (on, `0.8,8`; `0`: off) lets the slow mean of the light fall by the clock
   and adds the part of it that has left the picture. A view that holds still
   gets nothing added. After a cut from a bright place to a dark one the dark
   one is too bright for those seconds. Not yet seen in an indoor turn (the
   test runs started outdoors): judge it in play.

**Ray tracing** (`play.ps1 -RayTracing`) in the house: 10.2 frames a second
against 12.0, the room darker and properly shadowed. The draws "dropped
without a host pipeline" there (1,300-1,700 a frame) are all ray-tracing
passes left out on purpose (the structure builder's stages, the lighting
resolve); no shader is refused. The fork github.com/DexNom/VIctory, said to
render properly, runs with ray tracing on at about 1 frame a second on a
7900 XTX at 4K by its own README; its tree is another fork's import and
shares only the first day of history with this one. Read for ideas, not
merged.

**Why the picture got worse with play time.** The card fills and nothing
could free a texture that a descriptor slot still names:

- A host copy is freed only when no slot and no list holds it
  (`resource::let_go_idle`), and only from 88 % of the budget on. The title
  leaves descriptors of textures it has dropped in its heap; each pins its
  copy. From the "no room" line on (about 13 GB weighed) new textures waited.
- Every 30 s the log now has one line, `victory_gpu::residency: sizes: ...`,
  in every build: the card's use and the line, host textures by kind, pool
  blocks against bytes held, what only slots hold, what was let go and
  evicted (`VICTORY_SIZE_LINE_S`). The launcher's log filter shows it.
- On the old route the weighed use reaches the line in three minutes and
  stays there: 70,000-75,000 host textures, 7.2 GB, of them 1.1 GB copies
  "sharing an address" (the same memory under another description, a copy
  each), 0.4-0.8 GB held by slots alone, with the sweep letting go of 0.4-0.9
  GB every 30 s. One texture per stretch of memory with a view per
  description would give that 1.1 GB back; not done.
- `VICTORY_EVICT` (on): after 2 s without room, with slots waiting, the
  copies used longest ago that only slots hold are taken off the card, their
  slots made null and due again. What our side sees of "used" is weak for
  textures shaders pick by index, so one that comes back is spared for 30
  minutes (`VICTORY_EVICT_SPARE_S`) and nothing is picked while earlier picks
  are still going. With a budget far under need
  (`VICTORY_TEXTURE_BUDGET_MB=3000`) it ran without a fault and 84 % of what
  it took came back. On the old route with a budget just under what the route
  needs (6000): 0.9 GB taken, 0.6 GB of it came back and is spared since, no
  slot left waiting at the end, frame rate and picture as without (median
  16.4). Not seen yet in a long session at the real line.
- Smaller, each on with `=0` for the old way: `VICTORY_ORPHAN_WATCH` (copies
  a slot outlives are counted), `VICTORY_REQUEUE_SWEEP` (slots of unmapped
  memory made due again), `VICTORY_ADMIT_RESIDENT` (a new record of a texture
  already on the card needs no room), `VICTORY_REMAP_RESCAN` (a full notice
  queue rescans instead of dropping), `VICTORY_DUE_TURNS` (retries take turns
  with first looks). `VICTORY_RELEASE_NULL=full|1` is off: a review found it
  costs tens of thousands of descriptor writes a frame on a full card.

**The house, by its profile** (12 frames a second, 75-90 ms a frame, 670-770
ms of processor time a frame over all threads: the whole 3700X): the title's
own code 27 %, spread thin; binding draws' tables on the five recording
threads 31 %; the driver 8 %; audio 7.5 % (Opus and XMA decoding); threads
wait 0.4 thread-seconds a second at the guards' lock. `VICTORY_PORT_GUARD=1`
flipped in one run: 2 % shorter frames. Nothing cheap is left there.

**Tried this round, no gain or worse:** `VICTORY_THIN=1` (old route: median
14.5 against 15.7-16.2; it reaches the allocator cap of 1,500 in three
minutes), `-Fast`, `VICTORY_PORT_DESCRIPTORS=1` (the heap-sync thread 30 -> 12
ms a frame, frame rate the same), `VICTORY_OUTPUT=2560x1440` on Series S (the
title stops in its back-buffer setup). Decided against: GPU decompression (the
title's DirectStorage requests are zlib and BCPack, the console's hardware
formats; a PC card's DirectStorage decodes GDeflate only) and mimalloc (the
heap cost in the profile was the diagnostics build's counting allocator).

**Frame generation.** The driver's (AFMF) works on finished frames without
motion vectors; at 10-17 real frames a second its guesses are poor whatever
the layer shows. Building FSR 3 frame generation in is possible: the title's
upscale call has depth, motion vectors, jitter and the camera, and the Series
S profile presents the picture and the HUD as two planes. It needs the
title's FidelityFX calls intercepted and served by a PC provider (upstream
has that for the upscaler), the swap chain replaced by the provider's, and
both present paths made to work with it: weeks, and at this frame rate its
artifacts and the added frame of delay would show.

## Fourth round (2026-11-28): ports from VIctory-NVIDIA, the mouse, a settings window

The owner's asks: 20-30 fps still, above all in the newer save; a look at
trustno1-coder/VIctory-NVIDIA ("nv" below; cloned to `D:\LEONIDA\nv`, read
only); a simple settings window; a mouse that works.

**How nv relates to this tree.** nv stands on foxhound, and foxhound's base
commit (545f890 in nv's history) has the tree of our base f4b48ad, byte for
byte. So `git diff 545f890 HEAD -- <file>` in the clone is everything nv
added, and its 615 later commits could be read one by one (420 of them are
already in our base by patch id). Building the clone whole was refused by the
session's permission check, as Op-lite's was: nothing of nv was built or run.
Ports were made by agents in git worktrees (`D:\LEONIDA\wt\<name>`), each
against the commits named below, compiled and tested there, and merged with
`git apply --3way`. Two research reports list everything nv has that this
tree lacks: `tools\nv-cpu-report.md`, `tools\nv-memory-gpu-report.md`.
avatarmanz/VIctory-7900XTX is gone from GitHub since (404).

**Measuring.** As before, by flipping a switch every 8 s inside one run
(`VICTORY_AB`, `tools\ab.ps1`). New: one switch a run, not two. Two switches
give four phases a cycle and 8 cycles a run, and a switch that did nothing in
its "on" phases still read 0.96 that way; one switch gives 14-18 cycles and
ratios that agree to about a hundredth between the stretches of a run.

**The newer save** spawns outside the house this time (a deck at dusk, the
idle camera cutting between a view of 5,600 draws a frame and one of 11,600).
A copy of the save data is used for every test (`tools\data-new`), never the
real one: the title saves on its own during runs.

### What was taken, and what each measured

| What (source) | Switch, default | Measured here |
|---|---|---|
| Descriptor tables made only where the program can read them (Op-lite bc264a4; here the analysis runs beside the translator, on a thread of its own, so no shader is translated again for it) | `VICTORY_TABLE_NAMED_ONLY` 0 / 1 / `verify`; launcher: 1 | old route 38-46 % of a new table's slots left unmade, newer save 31-35 % (20,900 new tables and 137,000 slots a frame in its wide view); "slots read that were not made" 0 in every run; frame 5 % shorter in the heavy scene (in a run of two switches) |
| What shaders write into card copies of write-combined title memory is not fetched back (foxhound 50c15a1, 2f81d0c), only for memory the write watch or the guards cover (not in nv: unwatched memory is sent up whole at every refresh, which would undo it) | `VICTORY_WC_NO_BACK` (off), `VICTORY_WC_NO_BACK_MIN_KB`; launcher: 1 and 1024 | newer save, one switch: 0.970 in all three stretches (14 cycles); "copying back" 8.4 -> 0.6 MB a frame, 14.7 -> 8.5 ms; old route 21 -> 1 MB; the picture's mean brightness the same in on and off phases (`tools\shot-light.ps1`, 23 pictures, 49-52 throughout) |
| Guarded textures in view memory hashed whole every 64th frame, not every 8th (local) | `VICTORY_TEXTURE_HASH_8` (on = 8); launcher: 0 | old route, one switch: 1.025 with the eighth-frame hash (18 cycles), 1.04 in the steady stretch; 17-45 MB a frame were hashed, "changes the guard did not see" 0 in every log of the 27th and 28th |
| Read-back buffers of textures copied back kept and used again (local, 2026-11-27, off until now) | `VICTORY_BACK_POOL`; launcher: 1 | newer save, one switch, the play camera held still: 0.974 in every stretch (22 cycles). The profile below had 110 ms of every second in the driver making them at the lists' close and some 70 ms making and freeing their allocations |
| New host lists left open for the title's reset (foxhound a7b8667; here with a call count so that a reset really is skipped, and closed on the direct execute paths too) | `VICTORY_FRESH_OPEN`, on | 208 lists a frame left open, 207 resets found them so; 0.977 in the heavy scene (two switches a run) |
| Helper threads woken one a job (8c1fa5d) | `VICTORY_WIDE_WAKE=all` for the old way | not measured alone |
| Exact texture refreshes read through the kernel before waiting (3cb7b8f) | `VICTORY_EXACT_NO_WAIT`, on | not measured alone |
| Pipelines with static samplers kept out of the pipeline library (7fa0e95) | `VICTORY_LIBRARY_STATIC_SAMPLERS=1` for the old way | correctness; nv proved the fault on NVIDIA only |
| Placed views: padding words cleared, view words their kind does not use left out, at most 2^20 entries no resource frees (nv 4eead67, 144aca0, 89fd936, 64d4931), the filler-twin count in diagnostics builds only (5b36758) | `VICTORY_PLACED_NORMAL`, `VICTORY_OWNERLESS_VIEWS`, on | the size line's new fields after 5 minutes: `shapes=50343 views=8461 ownerless=1 freed by the cap total=0`; nv's figures without it: 34.9 million entries and 16.7 GB after 70 minutes |
| Page numbers given again once the title's 21 bits are reached (108a897; here next-fit, so a freed number is not handed out at once) | `VICTORY_PAGE_REUSE`, on | a long session's matter; not reached in the trials |
| Raw views kept inside their buffers (aec85ef), dynamic slots back only to their own heap (47747d6), a split submission's table slots (1d3b414), fence waits that see a removed device (e205498), an aliased texture kept while a copy uses it (74d6f24) | `VICTORY_RAW_VIEW_CLAMP`, on; the rest without a switch | no new warnings in any run |
| Smaller fixes: BC7 rotation (6726920), formats 189-191 (0dd34bd), the minimum level of tiled views (d8b258a), a panic in a pipeline build caught (4f5ae57), the unspill table (a12e0ae), `pending_with` (4902d45), cda2be6, 879558a, 17c07bd, 5ed66db, the upload fallback of e69e39c | none | |
| The first cut of a parallel compare saturating (foxhound 78e99b9): our own bug, the first part of a 32 MB+ range was never compared | none | |
| Division fixup: zero operands first (feb90ad) | none | its GPU test fails with the old code (+Inf where 0 is right); the translator's hash changes, so every shader is translated again once |
| The console's early depth test for pixel programs (41b4a05) | `VICTORY_EARLY_DEPTH=1`, off; its translations are cached apart | not looked at in the game |
| Mouse and keyboard (nv's GameInput mouse device and scan-code keys; the right-stick emulation is local) | `VICTORY_MOUSE=stick` (default) / `device` / `both` / `off`, `VICTORY_MOUSE_SENS`, `VICTORY_MOUSE_INVERT_Y`, `VICTORY_MOUSE_DEADZONE` (0.24), `VICTORY_MOUSE_CAPTURE`, `VICTORY_PAD_KEYS`, `VICTORY_KEYS_FILE` | injected motion (`tools\mouse-inject.ps1`, `trial.ps1 -Mouse`): the log has "raw mouse input arrives" and "the mouse moves the right stick"; in the newer save the idle camera gave way to the play camera, which turned right and then left with the bursts. nv's history has no run in which the title turned its camera from the mouse device itself, which is why the stick is the default |

Measured and left off (one switch a run, newer save, 13-14 cycles each):
`VICTORY_HELPERS_RAISED=1` 1.008, `VICTORY_TEXSPK_PASS_MS=8` 1.001,
`VICTORY_TEXTURE_PASS_TRIMS=1` 0.993, `VICTORY_ALLOW_TEARING=1` 0.999 (the
system offers tearing here; nothing changes at 12-15 fps); and the opt-in
switches of the 27th again, which the two-switch runs of that day could not
have told from nothing: `VICTORY_QUEUE_MARKS` 1.000, `VICTORY_RETIRE_BATCH`
1.012, `VICTORY_TABLE_MEMO` 0.990, `VICTORY_BUFFER_VIEWS` 0.999,
`VICTORY_LIST_HOLD` 0.997. The recording workers each on a core of their own
(`tools\run-alt-new.ps1`, masks `1f00=5540`, flipped every 20 s): 1.013, the
fourth time a layout of threads over cores gave nothing. `VICTORY_THIN=1`
with `VICTORY_ALLOCATORS_MOST=1800` (lean, one run): the 5,600-draw view the
same (15.4-16.7 fps), the 11,600-draw view 10.6-13.2 against 10.6-11.2; a
list call costs 7.1 us with it against 4.4; left off. Not measured:
`VICTORY_BUFFERS_AHEAD` (off). `VICTORY_TEXTURE_STAGE_MS=16` with
`VICTORY_TEXTURE_CATCHUP=0`, nv's launcher values, were not run in the end.

### The numbers

Old route, lean build, launcher settings: median 18.2 in the morning (steady
24-27, tail 18-19.7); 19.3 with the merged fixes and the hash switch; 21.6
and 22.0 in two runs with the launcher's three new settings (steady
28.5-30.8, which is the title's own limit; tail 21-22.4; the submitting thread prepares 23 ms a frame in the
steady stretch where it prepared 31, and 32 where it prepared 43). Draws a
frame and draws dropped are the same at the same points of both runs.

Newer save: median 12.3 in the morning; 14.9-15.4 with the three settings
(15.6-15.9 fps at 5,600 draws, 10.6-11.8 at 11,000-11,600; preparing 52-68 ->
37-43 ms a frame); 16.2 with the read-back buffers pooled as well (15.8-17.1
and 11.1-12.0 fps in the two views).
There the whole processor is busy (600-680 ms of processor time a frame) and
the title's recording threads are the limit again.

A run of 30 minutes of the newer save with the launcher's settings (lean, the
camera turned by injected mouse moves every 25 s; `tools\run-soak-new.ps1`,
log run-20261128-115859.log): the device kept; median 16.9 fps, and 17.0 /
16.9 / 16.8 by thirds of the run; 1,100 command allocators alive at most;
memory free 8.1 GB at the start and at the end, commit left 41.5-43 GB; host
textures 35,000-51,000 (2.9-3.9 GB), 8.1 GB of the card throughout, nothing
evicted; the placed views' table `views=8054` from the tenth minute on,
`shapes` 13,600 -> 25,700 (of 4.2 million), `ownerless=1`, nothing freed by
the cap. The character stays on the deck in it: a session that moves through
the world streams far more, and only such a session shows the rest.

The merged tree's tests: `victory-hle` 178 passed; `victory-gpu` 386 passed
and the 3 that fail on the tree as it was (two indirect budget tests, one
descriptor test); `victory-shader` 288 passed and the 3 DXIL-validator tests
that fail as before.

### What the newer save's frame is made of now

A profile of the deck scene (`tools\profile-deck.txt`, read with
`tools\whole.py` into `tools\whole-deck.txt`; binary in `tools\s11`). The
profiler had died at its first round in three runs of the day: its stack walk
handed `RtlVirtualUnwind` a function-table entry registered without an image
base (reads at 0x46f), and then a frame register that did not point into the
stack (a read at 0x16). `victory-loader\src\crash.rs` `unwind_into` ends the
walk in both cases now.

Of 6.5 s of processor time a second: the title's own code 26 %, the driver
9 %, the rest ours. The five recording workers each run 73 % of the time, wait
16 % for work and 8 % at our locks; half of their time is `State::bind`, nearly
all of it reached from `execute_indirect`. Making the slots of new tables
(`build_slots`) is 1.1 s a second: 20,900 new tables and 95,000 slots a frame
after named-only, about a microsecond a slot, because the title gives every
draw a table of its own with its constant buffer in it. The heap's mirror is
0.74 s a second (the pass over picked buffer views 0.23, tables 0.1, the
heaps' rounds 0.07), the write guards' lock 0.4 s of waiting. Nothing single
is left on those threads: the next step there is structural (a draw's constant
buffers bound as root views, so that its table holds what its material holds
and can be kept from draw to draw), not another switch.

### Would tables without their constant buffers repeat? (measured: less than half)

The structural step named above was measured before anything of it was built.
`VICTORY_TABLE_SHAPES=1` (diagnostics builds, `draw/shapes.rs`; lines under
`victory_gpu::draw`) counts, for every new table, whether its records without
the constant-buffer slots were seen before. Newer save, 15,800-21,300 new
tables a frame:

- Every new table holds a constant buffer (one 80 %, two 15 %); 94 % of those
  lie in renderer port 1's memory; all 1,584 pipelines with table constant
  buffers have room for them as root views (25 root dwords left at the least).
- Without their constant buffers, 35-37 % of the tables repeat one made
  earlier in the same list, 38-42 % one of the last 60 frames; counting only
  the slots the program names, 40-41 % and 45 %. Nearly all repeats are within
  a list.
- The rest differ in other per-draw records: 11,000-17,000 structured-buffer
  and 20,000-28,000 raw-buffer slots a frame, about half of them the same view
  at another address. A table's own slots at the title's address hold the same
  records as the last time there in 13-17 % of the cases.

By the design's formula (`tools\root-cbv-design.md`, written with the counter;
stages, risks and sizes are in it) a hit rate of 0.4 saves about 0.3 s of the
recording threads' 3.65 s a second: the widest view from 11.5 to about 12.5
fps, for some 1,000-1,300 lines that change the translator (every shader
translated and every pipeline made again) and bind root views that the AMD
driver reads without a bound. Not built. Converting the per-draw buffer views
at moving addresses as well would raise the rate; nothing here says by how
much.

### The afternoon and evening of the 28th: what the owner met in play

**The window could not be dragged.** The mouse capture took the cursor at
every activation, so a click on the title bar shut it into the picture at
once. It begins with a click in the picture now and ends when the window
leaves the front or with F8 (`VICTORY_MOUSE_CAPTURE_AT=start`: the old way,
which `trial.ps1 -Mouse` asks for).

**The driver's frame generation (AFMF) did not find the game.** The process is
`victory.exe`, not the title's exe; and a framed window is not full screen.
`tools\fullscreen.ps1` makes the running game's window borderless and the
size of its monitor (`-Windowed`: back), `play.ps1 -Fullscreen` and the
settings window do it at every start. Borderless costs nothing (15.1 fps
median against 15.0 framed, the owner's save). Whether AFMF then engages was
not seen from here.

**"Running worse after some dozens of minutes."** The standard runs were as
in the morning (`tools\run-check.ps1`: old route 22.2, the newer save's copy
15.2), so nothing lasting had changed. The owner's save loads inside the
house now (7,000-9,000 draws, 12.5-16 fps from a fresh start; it was 10-13 on
the 27th). In the hour's session itself: memory free 18 GB -> 3-5 GB with a
"host memory pressure" warning; the card's budget lowered by the system from
15.6 to about 12.7 GB as the card filled (other programs hold about 2.7 GB,
the driver's own service 1.5 of them: `tools\vram-watch.ps1`), the layer near
its line but only 6 texture passes turned away; the placed views' table flat
at 8,543-8,666 entries for the whole hour, which is the long-session fix seen
working in real play. The launcher's log now has the frame-rate line, so the
next such session says when it slowed.

**Magenta palms and a violet shore at night.** Two changes of
VIctory-NVIDIA's: the pass that refreshes the light probes runs although ray
tracing is off (`VICTORY_ACTIVATE_RAYS=1`, the launcher's default now; its
64d4931), and the probes' violet leftovers are dropped before they light
anything (`ambient.rs`, its 826ba15; `VICTORY_AMBIENT_VIOLET=0` keeps them).
Three runs with the same camera moves, pictures at the same second
(`tools\shots\violet-a|b|c-260.png`): as before, the palms' fronds are
magenta, a violet band lies on the far shore and the door's curtain is
purple; with the filter the palms are dark and a few coloured dots are left
on the shore; with both the view is clean. Frame rate the same (15.3 / 15.9 /
15.9).

**Kelvaroq** (stellarr-studio/kelvaroq, read in `D:\LEONIDA\kelvaroq`; report
`tools\kelvaroq-report.md`). Its README's "unified memory" layer is not in its
public patches (0063 reads read-only title memory in place, less than our
renderer port 1 does; 0062 is our soft views; nothing public removes a table
a draw). Taken from it:

- `VICTORY_MESH_LAUNCH=1` (its 0041; off): an amplification stage in front of
  a translated mesh pipeline reads the draw's indirect record on the card, so
  such a record needs no clamp pass (we clamped about 2,000 in-place records
  a frame, each alone). Tests on the RX 6900 XT: the groups launched are the
  record's, a zero record launches none, a record over 65,535 runs 65,535
  (our clamp runs it empty: to be changed before this could be a default).
  One switch a run: newer save 0.965 (13 cycles), old route 0.998. The first
  run with it translates every shader again; in that run the title stopped in
  its own code (a write to address 0) while frames took half a second. Its
  stage is 4 KB of compiled shader (`launch.hlsl` through dxc), which the asset
  policy takes in no form inside the repository: it is read from a file,
  `VICTORY_MESH_LAUNCH_CODE` or `launch.dxil` beside the program (here
  `D:\LEONIDA\tools\launch.dxil`, which the launcher names), and without it
  the switch stays off.
- `VICTORY_NO_DRAWS=1` (its 0061): nothing is drawn while the title and the
  layer's services run. The newer save then holds the title's 30 frames a
  second with 22 ms of every 33 idle: on this processor the title itself is
  not the limit, the whole of 16 -> 30 is the layer's work for draws and
  memory.
- A region copied to another place of the same subresource was dropped
  (`list.rs`); it goes through a texture of the list's own now.

The card's memory read and written by the processor itself (the owner's
question: could the title's memory live there?), measured with
`tools\vramprobe.cpp` on a 256 MB buffer in a GPU upload heap: writes 21 GB/s
(ordinary memory 18-19), but reads 0.025 GB/s (ordinary 19) and a single
8-byte read 850 ns (ordinary 10 ns), the same every time for the same place:
nothing caches it. Memory the title's code reads cannot live there; memory
it only writes can.

Upstream's pull request 3615 (hot pages followed by batched write-watch
askings instead of guard faults, 947 lines of `watch.rs`, open, measured in a
synthetic test only) aims at what is 5 % of each recording thread here and at
the guards' lock; it turned out not to apply here (fifth round).

### nv's frame generation

nv's README offers FSR 3 frame generation for cards without DLSS; its code
turns it off without DLSS (`streamline.rs` 387-398: the title stopped at
+0x2219650 with the console's upscaler). The fork that ran it on an AMD card
is crossducking/RAZDA4A-XEN (`D:\LEONIDA\razda`): it answers the title's FSR
calls with the PC FidelityFX upscaler and feeds frame generation from that
call. It needs the title's FSR path, not its TAA. A port plan (about 2,100
lines, in three steps that can each be tested by a script) is at the end of
`tools\nv-memory-gpu-report.md`. Done in the fifth round.

### An accident that did not happen

A test script written by an agent for the settings window dot-sourced
`settings.ps1`, whose `$script:Root` replaced the test's own `$root`
(PowerShell's names do not tell case apart) with `D:\LEONIDA`. The script
then started the real game twice and was one line from
`Remove-Item $root -Recurse -Force`. It was stopped before that line.
`settings.ps1` now defines functions only when dot-sourced, and agents' briefs
forbid recursive deletes and starting the launcher.

## Fifth round (night of 2026-11-29): frame generation, a frame cap, the mesh launch on

The owner played 72 minutes on the 28th's settings before this (log
run-20261129-040227): no crash, median 12.9 fps in the world (10th
percentile 10.0, 90th 17.4), by scene weight 23.3 fps under 2,000 draws, 16.9
at 2-4k, 13.7 at 4-6k, 12.0 at 6-8k, 10.2 at 8-10k, 9.6 above. No trend with
time: free RAM 4.6-7 GB throughout, the placed views' table flat at
8,200-8,750, host textures about 6 GB. Moving through the world costs about
15 % more than the scripted runs at the same draws (35-40 MB of copies a
frame against 26-28 MB). The card's budget for the game fell from 15.6 to
13.0 GB in the first minutes; eviction never ran. The driver's AFMF gave
"about 50 %" more frames shown, felt sluggish, with many artifacts; Lossless
Scaling did better. So: frame generation fed by the title's own motion
vectors, and a cap for an even base.

### FSR 3 frame generation and the PC FSR upscaler

Ported from crossducking/RAZDA4A-XEN (and nv's signature check and resize
handling) in worktree p8 by an agent, both off unless asked:

- `VICTORY_FSR_PC=1` (with `VICTORY_UPSCALER=7`): the title's calls into its
  console FidelityFX loader are answered by AMD's PC upscaler on the host
  device; the console DLLs are not loaded at all. `external.rs` (360 lines),
  `victory-hle/src/modules/fidelityfx.rs` (853), `list/thin.rs`
  `for_external`, `draw.rs` `external_compute`, `run.rs`.
- `VICTORY_FIDELITYFX_FRAMEGEN=1`: AMD's frame-generation proxy swap chain
  in the presenter, fed by the depth and motion vectors of the last upscale,
  the scene plane as the HUD-less colour; presents from the plain list, never
  sent ahead; idle allocators capped at 1,300 while it is on (`framegen.rs`,
  1,265 lines with tests).
- AMD's DLLs (FidelityFX SDK v2.4.0 `signedbin`, from AMD's GitHub) live in
  `D:\LEONIDA\fidelityfx`, outside the repository, and are loaded only with a
  valid Authenticode signature whose signer is AMD.
- The SDK offers this RX 6900 XT **FSR 4.1.2** (and 3.1.6, 2.3.4);
  `VICTORY_FSR_PC_VERSION=3.1` takes 3.1.6. The agent's tests ran the title's
  upscale through its own descriptions on this card (all 2,073,600 pixels
  right, 4.1.2 and 3.1.6) and the proxy on a hidden window (16 frames of ours,
  16 generated).

The newer save, same camera script and pictures, rendered frame rate over
the last 200 s (each run reaches somewhat different views):

| Run | Rendered fps (median, 10th, 90th) | Shown |
|---|---|---|
| The title's TAA (launcher default) | 13.4, 13.0, 15.6 | same |
| PC FSR 4.1.2 | 13.6, 13.1, 16.0 | same |
| PC FSR 4.1.2 + frame generation | 14.5, 11.6, 15.8 | 2x (12.0 → 24.0 per second at the end) |
| PC FSR 3.1.6 + frame generation | 13.3, 12.8, 15.9 | 2x (13.2 → 26.3) |

Neither the PC upscaler nor frame generation costs rendered frames here (the
processor is the limit; the card had room). The pictures in a fast turn show
no dark grid with the PC upscaler (`tools\shots\fg-*.png`); a mid-turn frame
with generation shows small specks where the railing uncovers the sea.

A 30-minute run of the newer save with `-FrameGen`, the camera turned every
25 s: rendered median 16.8 (16.4 / 17.0 / 17.1 by thirds; 16.9 without it
the day before), 29,400 frames generated, about 33 shown a second, no
failure, command allocators about 1,100, memory and the placed views' table
flat.

On the other saves with `-FrameGen`: the owner's own (in the house) rendered
a median of 17 and showed 37.9 a second at the end, no failure. The old route
rendered a median of 17 against 22.4 with the TAA the same morning; the PC
upscaler alone gave 22.0 there (heavy scene 21.6 against 22.4), so the cost
is frame generation's, on this route only. A run to repeat it was stopped
by Claude Code for low memory before it got far, so it rests on one run. A
guess to test: frame generation presents from the plain list, never sent
ahead, and that matters more where frames are short (45 ms here, 60-75 in
the newer save).

**The owner's first session with it (run-20261129-130435): textures went
black, and some stayed black.** The log says why. Five minutes in, the
system's budget for the game fell from 15,569 to 14,299 MB; the launcher had
set `VICTORY_TEXTURE_ROOM_PERCENT=86` with `-FrameGen` (from the port plan),
so the line fell to 12,296 MB, 7 MB under what the card held (12,303
weighed). From then on there was no room: 284,329 slots held back for room
(textures that stay black), and eviction began: 19,205 copies picked in the
first 30 s, of which 19,099 were made again within the same 30 s, so it took
textures still on screen (black, then back). By the end it had picked 67,646
copies (5.5 GB) and nulled 26,180 slots. The 30-minute scripted run never met
this: standing in one place it used 8.5 GB of the card. The launcher no
longer lowers the line with `-FrameGen`; at the usual 90 % (12,869 MB) that
session would have stayed under it. Eviction's evidence of use is as weak as
its notes said: in the one real session where it ran, nearly everything it
took was still in use. If it is seen again, turn it off (`VICTORY_EVICT=0`,
"Take textures off a full card" in the settings window).

FSR 4.1.2 alone, in the owner's eyes: less jagged than the TAA, a bit
blotchier. `VICTORY_FSR_PC_VERSION=3.1` gives FSR 3.1.6 instead.

Launcher: `-FsrPc`, `-FrameGen`; the settings window has "AMD FSR 4 (PC
SDK)" as an upscaler and a "Frame generation (FSR 3)" box. Not the
launcher's default: how it feels at 12-17 rendered frames is the owner's
call. Turn AFMF off with it.

### A frame cap

`VICTORY_FPS_CAP=<frames a second>` (`frame.rs` `cap()`): the title's frame
clock ticks no faster than that, so frames begin at most that often; a slow
frame still begins at once. For a frame generator outside the game, which
wants an even base. `-FpsCap`, and a field in the settings window. At 13 the
newer save held 13.0 in every 5-second line it could reach (11.5 in its
widest view).

### The mesh launch on

`launch.hlsl` now runs an indirect record over 65,535 groups empty, as the
clamp runs it (Kelvaroq's build bounded it to 65,535 groups). Compiled with
the Windows SDK 10.0.22621.0's dxc to `tools\launch.dxil` (4,376 bytes; that
dxc sets the "UAVs at every stage" flag, which the container test now
allows). One switch a run, every 8 s: 0.986 and 0.972 on the newer save
(20-21 cycles), 0.986 on the old route; with the 28th's 0.965 and 0.998,
1.4-3.5 % shorter frames. The launcher turns it on when its file is there
(`-Plain` takes it out).

### Measured, left off

- Upstream PR 3615 (hot pages by batched `GetWriteWatch`): does not apply
  here. This tree never guards write-watched memory (`watch::writes` asks the
  kernel first, one asking per submission); what faults is view memory of
  the title's physical pages, which Windows cannot write-watch. The agent left
  a test proving both (worktree p9).
- `VICTORY_STORE_BESIDE` (a faulting title store redone through our own view
  of the page): 0.985 (22 cycles). It decodes the title's instructions; with
  five tests, not turned on for 1.5 %.
- `VICTORY_COPY_BESIDE`: 0.996.

## Sixth round (2026-11-30): VIctory-NVIDIA's release of the 29th read, its fixes ported

trustno1-coder/VIctory-NVIDIA merged 490 community pull requests in a day
(v2026.11.29.01: 1,014 commits since the state this tree had read), then
shipped three hotfixes for what that broke; its notes say it is slower on
lower-end PCs. Three agents read the range against this tree
(`tools\nv2-draw-report.md`, `nv2-memory-report.md`, `nv2-stability-report.md`).

**Not for this tree.** Tables shared by a frame's lists
(`VICTORY_SHARED_TABLES`, `PARK_TABLES`) share only tables without a constant
view, which that fork has because NVIDIA caps its heap; here every fresh
table holds one, so none would qualify. `VICTORY_MEMORY_NO_WAIT` is ray
tracing's. "Write-watch large XMemAllocDefault allocations" does not touch
the view memory that faults here. Their bitmap slot allocator and target
aliasing were turned off again by their own hotfix. Nothing of theirs mentions
the stop at `+0x1884fb`.

**Ported** by five agents in worktrees q1-q5 (each with unit tests; the GPU
suite: 433 passed, the 3 known failures; victory-hle 196 passed):

- Fixes, on: an async call's status published before the call is removed,
  and a queue's termination that cancelled other queues' work (e010bafc,
  84570e1a); a refused memory commit tried again after spares are freed
  (b03c8817); a remap with an unknown page no longer unmaps first (6ea4529f,
  605182c6, and the same fault in our batched scatter path); a null constant
  buffer view clears the view before it (42fe996e); a released view heap
  leaves `Memory::heaps` (450e25b8); flights that may write pages land before
  a page-mapping copy remaps them (e80187fd, `VICTORY_LAND_BEFORE_REMAP=0`
  for before); two read-back hazards of 1da999c4; a texture read back again
  after its memory is reused (c8f08560); freed title memory told to renderer
  port 1 (9927947a, and `title_memory_freeing` asked the port after forgetting
  the range); two use-after-frees in the queue code (8c8c9a56: a released
  queue read at its address, fences held by address).
- **Eviction's rule.** `texture_slots_evict` took a copy whenever its slots
  and its title texture were its only holders, whatever kind the slots were:
  that favoured copies shown only by slots picked by index (no trace of use),
  which is what went black in play. Now a copy is taken only if every slot
  showing it is a table slot (as that fork's `VICTORY_SLOT_EVICT`); the rest
  are given up for half an hour so they stop filling the picks. A slot held
  back for room and an evicted one show grey, not black (not for integer
  formats). `VICTORY_EVICT=all` is the old rule. The `sizes:` line counts
  "shown by a slot picked by index".
- **The title's hang watchdog** (aee4c45a): the write to address 0 at
  `+0x23cf683` is the title ending itself after 30 s without a heartbeat (met
  here in a first run that translated every shader at 2 fps). Its quit flag
  is set when the trap bytes are where they were found;
  `VICTORY_TITLE_WATCHDOG=1` keeps the title's own. A real hang then lasts
  until the window is closed.
- Speed, each off until measured, each flips in a run: `VICTORY_UPLOAD_POOL`
  (a list's copy sources from a pool, 924911fb), `VICTORY_COMING_AT_SUBMIT`
  (the wait for the heap pass at submission, not at a list's close, 0a55f7f2,
  with one more wait than theirs: for passes begun before any of the
  submission's lists closed), `VICTORY_DYNAMIC_BITS` (free dynamic slots as
  bits, b60b3e2f, and a list's slots given back in one go), `VICTORY_DRAW_LEAN`
  (cached heap starts, target handles and barriers on the stack, a per-stage
  bias mask, target states remembered per host list by epoch),
  `VICTORY_WATCH_LEAN` (the clean check a word at a time, one retry before
  `VirtualQuery`, sorted asked-ahead ranges, the AVX2 compare in
  `Shadow::take`), `VICTORY_REMAP_SAME` (a remap of the same pages left
  alone, b2dfede2; a line under `victory_hle::remap` counts how often that
  is). Without a switch, proven equal by tests: the heap pass's ranges packed
  (bf8f3dc0), the views' maps hashed, `set_targets` without allocations.
- Frame generation: `VICTORY_FRAMEGEN_AHEAD=1` (its presents sent ahead like
  plain ones; the colour without the interface comes from a pool of 3 to 8
  textures, a slot taken again only once a submission begun after its
  frame's Present has finished), `VICTORY_FRAMEGEN_INTERVAL=0|1`, a re-arm
  when the proxy shows one frame a present for 90 presents, Alt+Enter off.

**Measured** (the merged build; each run started by hand in the foreground,
since Claude Code's low-memory guard had stopped two unattended queues while
the game loaded: the game alone takes 25 of this PC's 32 GB).

Frame generation on the old route, rendered median of the run / of its last
120 s (22.4 / 22.4 with the TAA):

| Run | Rendered | Per present: waiting for its list, in the proxy's Present |
|---|---|---|
| as it was (read now, interval 1) | 19.8 / 19.7 | 4.7 ms, 0.3 ms |
| `VICTORY_FRAMEGEN_INTERVAL=0` | 20.1 / 20.1 | 4.7 ms, 0.3 ms |
| `VICTORY_FRAMEGEN_AHEAD=1` | 21.4 / 21.9, 44 shown | 0.0 ms, 0.4 ms |

So the missing frames were the read-now wait, not the sync interval; the
launcher now sets `VICTORY_FRAMEGEN_AHEAD=1` with `-FrameGen`. The newer save
with it, 8 minutes in the world, the camera turned every 25 s: rendered
median 17.7, 36 shown, no failure, 3 colour textures, never more than 1 in
flight.

Eviction with `VICTORY_TEXTURE_BUDGET_MB=1800` on the newer save (its placed
textures want 2,340 MB), the camera turned every 15 s:

| Rule | Copies let go | Made again | Slots nulled | What the owner saw |
|---|---|---|---|---|
| old (`VICTORY_EVICT=all`) | 24,720 (1,104 MB) | 24,249 (953 MB) | 24,751 | "some things go black" |
| new | 0 | 0 | 0 | nothing reported |

The new rule gives up every pick (24,453 because a slot picked by index
shows the copy), so on this title eviction now frees nothing: textures that
do not fit wait (490,000 to 580,000 slots held back either way), shown grey.
The remedy for a full card stays what it was: more room (the line), not
eviction.

One switch a run, every 8 s (on/off frame time; newer save unless said):

| Switch | Result | Decision |
|---|---|---|
| `VICTORY_UPLOAD_POOL` | 0.975 (21 cycles); old route: heavy scene 0.959 (13 cycles), streaming 0.861 (3) | launcher default (`-Plain` removes) |
| `VICTORY_DRAW_LEAN` | 0.990 (22 cycles; 0.990, 0.995, 0.990 by stretch) | off: inside the noise |
| `VICTORY_COMING_AT_SUBMIT` | 0.992 (22 cycles) | off |
| `VICTORY_DYNAMIC_BITS` | 1.002 (21 cycles) | off |
| `VICTORY_WATCH_LEAN` | 1.005 (22 cycles) | off |
| `VICTORY_REMAP_SAME` | not run: the counter finds 0 same-page remaps in 9,000 calls a 10 s | off |

The packed heap ranges (no switch) show in the log: "their copies' spans and
refreshes" 1.5 ms a frame, 3.3-3.7 before.

The draws the frame line counts as dropped are, by the diagnostics build's
own account, "a stage of the ray-tracing structure builder, which is off":
not missing geometry.

**Trees popping at the end of the old route** (the owner's report): not
found yet. A burst of the horizon band at full size, three pictures a second
over the route's last 70 s (`tools\burst.ps1`, `shot-diff.ps1`,
`shot-strip.ps1`), shows 2-3 % of the band changing between pictures once the
boat stands, all of it shimmer along the tree line and the boat's bobbing, no
tree appearing or going. While the boat moves it could not be told from the
motion. VIctory-NVIDIA's three tree fixes do not apply (two are for 32-lane
NVIDIA shaders, one restored memory handling this tree never lost).

## What changed the numbers

| Change | Effect |
|---|---|
| 2026-11-28: `VICTORY_TABLE_NAMED_ONLY=1`, `VICTORY_WC_NO_BACK=1` from 1 MB, `VICTORY_TEXTURE_HASH_8=0` (launcher), new host lists left open, helper threads woken one a job (in the binary) | median of the route 18.2 -> 21.6-22.0, heavy scene 18-19.7 -> 21-22.4, steady stretch 24-27 -> the title's limit of 30; newer save 12.3 -> 16.2 (with `VICTORY_BACK_POOL=1` too). The table under "Fourth round" has each one's own measurement |
| `shadow.rs` `card_dirty` asks only touched copies (`VICTORY_CARD_TOUCHED=0`: as before) | steady stretch about 15.0 -> 16.9 fps |
| `VICTORY_ASYNC_SUBMIT=1` (launcher) | steady the same; the busy end of the run 10-12 -> 12.8-15 fps |
| `VICTORY_LEVELS_ON_DEMAND=0` (launcher; was 1) | streaming stretch 2-9 -> 7-13 fps, card memory 13.7-14.2 -> 11-12 GB, no passes left without room |
| `safecopy.rs`: copies of title memory by 32-byte AVX2 moves, not `rep movsb` (`VICTORY_COPY_WIDE=0`: as before). A Zen 2 processor copies 2.3-3.1 GB/s with `rep movsb` whenever source and destination are not aligned alike (8-19 GB/s with the moves; `tools\copybench.cpp`) | with the next two: steady stretch 17.7 -> 18.4 fps, the submitting thread 53 -> 47.5 ms a frame |
| `descriptor.rs`: a submission takes any round over the heaps' records that began after its lists were submitted (`VICTORY_HEAP_SYNC_REUSE=0`: a round each) | its wait for them 5 -> 1 ms a frame |
| `shadow.rs` `copy_unwatched`: unwatched memory copied in parts on several threads, and compared first where a landing was noted (`VICTORY_WHOLE_WIDE=0`: as before) | a 21 MB buffer no longer goes up to the card and down again whole every frame (with `VICTORY_LAND_ECHO`) |
| `VICTORY_LAND_ECHO=1` (launcher; was 0, the fork's `-Safe` set) | switched every 8 s in one run (`VICTORY_AB`): steady frame 51.4/53.9 -> 49.2/52.3 ms |

| `host\allocators.rs`: the command allocators alive are counted, a list's prelude is lent and given back at its reset (`VICTORY_PRELUDE_POOL=0`: its own for life), and lists that have run are not kept idle above `VICTORY_ALLOCATORS_MOST` (1,500) | not speed: this card's driver loses the device with 0x887A0007 at the 2,048th live allocator (`tools\allocs.cpp`, 4 of 4), and a session had reached about 1,900. Alive now: about 1,240. `VICTORY_THIN=1` survives a run for the first time (and is no faster) |
| Draw tables, first round (`VICTORY_KEEP_QUICK`, `VICTORY_TWIN_LOOK`, `VICTORY_COPY_BATCH`, `VICTORY_VIEWS_SHARDED`, `VICTORY_BACK_NO_WAIT`, each `=0` for the old way) | with the merges of that hour: median 12.0-12.2 -> 13.3-14.9, the late stretch 10-13 -> 13-17 fps; each alone 1-5 % in in-run comparisons |
| `VICTORY_SOFT_VIEWS=copies` (launcher; ported from Op-lite/victory-scarlett, reads redone to go straight to the section's lasting view) | streaming stretch 7-11 -> 12-17 fps, median 13.6 -> 15.6 back to back; `=verify` found no differing page |
| `VICTORY_PORT_CONSTANTS=1` (launcher; upstream's renderer port 1 with its ordering fix): the title's 185 MB constants heap read by the card in place | steady 19-21 -> 21-22 fps, the submitting thread 50 -> 45 ms a frame; in the tail it now idles |
| The build without the diagnostics feature (`--profile lean`, `play.ps1 -Build lean`) | steady 20-22 -> 21.5-24 fps, tail 15-16.5 -> 16-17.7 |
| `VICTORY_PORT_CBV=1` (launcher; upstream's renderer port 5, needs port 1): translated shaders read constant buffers as raw bytes where the title has them | 7,500 tables' constant buffers a frame no longer copied, the 7,800 fills port 1 left read out of in-place memory gone. Runs in turn: median 17.2/17.5/17.2 with, 16.4/16.4/17.1 without |
| `VICTORY_PORT_JOURNAL=1` with `VICTORY_HEAP_SYNC_REUSE=0` (launcher) | not speed (the lane waits 1.4-1.8 ms a frame for the heaps' records either way): port 7 knows of waits met later and of the layer's own heap writes, which the local reuse did not (a review found it could take a round begun too early) |
| `inplace::title_memory_freeing`: mappings outside renderer port 1's bounds no longer take both shadow tables' write locks | with the two rows above: median 17.2-17.8, tail 17-18.3 |

## Tried, no gain here

- `VICTORY_THIN=1`: lost the GPU device 12-29 s into the world, 8 of 8 runs,
  until the count of live command allocators was bounded (see the table: it
  keeps more lists alive than the plain path). Since then it runs a whole
  test without a loss, slower than the plain path: steady 17-18 fps, a list
  call 12.9 us against 6.5.
- 2026-11-27, each switched every 8 s in one run (`VICTORY_AB`), no gain:
  the write watch asked for the next submission by a thread of its own while
  one is finished (`VICTORY_ASK_NEXT=1`, `host\ask_next.rs`; 21 of 30 askings a
  frame taken, the frame the same); read-back buffers kept, not made per list
  (`VICTORY_BACK_POOL=1`); the caller of the kept threads staying awake for
  them (`VICTORY_WIDE_WAIT_SPIN=100`); `VICTORY_JOIN_PARTS`. All off.
- `VICTORY_ASK_EARLY=1`: the submissions' own askings no cheaper.
- The title's threads let off their processors (all affinities widened by a
  tool): steady stretch 15-16 fps, worse. The five recording threads alone
  given two more logical processors: inside the noise.
- `VICTORY_TIMELINE` loses the device right after its recording ends (2 of 2).
- Resizable BAR (`VICTORY_WINDOWS_BAR_MB`, `VICTORY_SEND_BAR`): never used
  while the card was at its budget; flat.
- Thread affinity for `victory-submit` (`play.ps1 -PinSubmit`): steady the
  same; the streaming stretch's worst interval looked steadier, not proven.
- `VICTORY_GUARD_REST=50000`: steady stretch 11-12.8 fps, worse.
- `VICTORY_WIDE_SPIN=200`, `VICTORY_HEAP_SYNC_EARLY=1`, `VICTORY_INPLACE=1`,
  `VICTORY_MAP_THREADS=8`, `-Fast` (JOIN_PARTS, UPLOAD_AHEAD), staging and
  scratch spares, fat LTO with znver2 by itself: flat.
- `VICTORY_TEXTURE_MAX=auto` (Belobug's cap, ported): no gain over
  levels-on-demand off, softer textures.
- `VICTORY_PORT_DESCRIPTORS=1` (renderer port 2, back-ported from
  avatarmanz/VIctory-7900XTX): works, no gain, and its fallback finds
  150-380 view records a frame that no patched store told of.
- The title's own settings file (async compute, transfer queues, LOD scale,
  grass LOD): kept by the title, no effect on submissions or list calls.
- avatarmanz/VIctory-7900XTX main (2de9980) as a whole: lost the device in
  both runs on this PC, at 31 s and 47 s into the world.
- 2026-11-27, second round. In-run comparisons over 28-45 cycles
  (`VICTORY_AB`, `tools\ab.ps1`; a cycle's ratio wanders by 10 %, so only the
  sign over many counts): a thread of its own for sending a submission's
  lists (`VICTORY_SEND_ASIDE=1`, `host\sender.rs`): none, each present
  waits for it anyway. Upstream's renderer ports 6 and 7
  (`VICTORY_PORT_GUARD`, `VICTORY_PORT_JOURNAL`): none and -1.5 %/+3 %.
  Op-lite's table memo (`VICTORY_TABLE_MEMO=1|verify`): 76 % of the table
  entries left alone, 1-2 %; `VICTORY_QUEUE_MARKS`, `VICTORY_LIST_HOLD`: none.
  Draw tables, second round (`VICTORY_BUFFER_VIEWS`, `VICTORY_RETIRE_BATCH`,
  `VICTORY_STATE_ROOM`: off in the launcher; `VICTORY_FOUND_LOOSE`: -1 %,
  on). All compiled in, off unless said.
- The title's processor numbers translated to this PC's (console 0-7 as the
  eight cores, 8-15 as their second threads: `1f00=2aa ff=5555 3fff=5fff
  2000=800`), flipped every 20 s: steady +4 %, the mixed stretch -11 %, the
  tail -6 %. The five workers alone on five cores' first threads
  (`1f00=5540`): +2 %, -7 %, 0. The title's own masks stay.
- `VICTORY_SUBMIT_FRAMES=2`: none (see the gates above).
- One run each against six of the launcher's settings (median 17.2-17.9,
  steady 22.4-23.5, tail 17-18.3): `VICTORY_CARD_AWAKE=0` median 16.6,
  steady 23.4, tail 15.9; the process at high priority (`trial.ps1 -Priority
  High`) median 16.4, steady 21.0, tail 16.4. Both worse; the launcher keeps
  the card awake and the priority as it is.
- Fewer DirectStorage workers or workers below the other threads
  (`VICTORY_DSTORAGE_WORKERS=8`, `VICTORY_DSTORAGE_PRIORITY=-1`, both, two
  runs each in turn): the dip's stretch 15.0-15.9 fps against 15.4-15.8,
  its worst 5 s 6.9-9.1 against 8.6-10. None.
- Profile-guided optimisation (`tools\pgo.ps1`; the counting build writes
  its counts on a timer, feature `pgo-dump`, as the title never ends by
  itself; `play.ps1 -Build pgo`): median 17.3 and 17.9 against 17.2, 17.8 and
  17.7 for the same source built without a profile. None.
- Not done: mimalloc in place of the process heap (its bookkeeping is 6 % of
  all processor time in a profile of the tail). It needs a new dependency,
  so a build without `--locked`.

## Known faults

- One run in about ten died with an access violation in `amdxc64.dll` under
  `HostHeap::copy_to` (2026-11-26; not seen on the 27th in some 60 runs).
- `VICTORY_PROFILE` crashed runs at its first round (an access violation in
  ntdll's `RtlVirtualUnwind` under the profiler's stack walk): a function
  table entry registered without an image base, then a frame register that
  did not point into the stack. `crash.rs` `unwind_into` stops at both since
  2026-11-28; a whole profile was taken after that.
- A crash in the title's own code, 24 minutes into the owner's session of
  2026-11-28 evening (run-20261128-190610.log): an access violation at
  `+0x1884fb`, a read of address 0. The title takes a command allocator out
  of a pool of its own (a lock-free list at a global, `+0x75df220`/`228`,
  48 bytes an entry, the allocator's pointer first) and calls its slot 0x48;
  the entry it took held none. At 11 fps in a view of about 9,000 draws and 65
  submissions a frame; 5.6 GB free, the card under its line, nothing unusual
  in the log before it. Never seen at that place before (crashes.log back to
  the 26th). Not known whether a change of the 28th has a part in it; the
  owner had played an hour on most of them before without it. If it comes
  back: the same place, and how long into a session, and then `-Plain`.
- Soft views with renderer port 6 on (`VICTORY_PORT_GUARD=1`) were made to
  compile together and not looked at beyond that: do not turn both on.
- Renderer port 5 (`VICTORY_PORT_CBV=1`) translates every shader again in
  its first run (35 s at 2 fps, then as usual); its translations are kept
  apart from the others. A review did not get through its binding of root
  constant buffers as one-view tables.
- Renderer port 1's `arrange` could move a never-used page of the 32-bit
  heap while a DirectStorage request writes it (`xmem.rs` `runs()` hands a
  slice out unmarked). Unlikely (the title maps that heap at its start); not
  fixed.
- The title does not end when its window is closed (it is stopped by the
  trial after 15 s, by hand otherwise).
