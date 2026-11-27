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

## What changed the numbers

| Change | Effect |
|---|---|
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
- `VICTORY_PROFILE` crashes a run now and then (an access violation in
  ntdll under the profiler's unwinder, seconds after "the profile begins").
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
