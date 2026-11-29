# LHVII: VIctory on an RX 6900 XT and a Ryzen 7 3700X

[codec-d/cool_fox](https://github.com/DoubleGhosty/cool_fox) at f4b48ad (a fork
of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer that
runs an Xbox Series title natively on Windows from files the user supplies),
with changes made while tuning it for one PC that is slower than the ones the
forks were written on.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## Where it stands on this PC (2026-11-28)

One machine only: Windows 11, Ryzen 7 3700X, 32 GB RAM, Radeon RX 6900 XT
16 GB (resizable BAR on), Series S profile, ray tracing off, upscaled by the
title's own TAA since the evening of the 27th. Measured from one save point
with scripted input (a 385 s route that ends in a heavy scene which then stays
the same); the full account, with every comparison, is in
[docs/local-6900xt.md](docs/local-6900xt.md).

| | 2026-11-26 | 2026-11-27 | 2026-11-27, evening (one run) | 2026-11-28 |
|---|---|---|---|---|
| Steady stretch in the world | 16.5-18.5 fps | 22.4-23.5 fps | 24-26 fps | 29-30 fps (the title's own limit of 30) |
| Heavy scene (3,550 draws and 38 submissions a frame) | 10-13 fps | 17-18.3 fps | 18.1-18.9 fps | 21-22.4 fps |
| While the title streams | 7-13 fps | 12-19 fps, with a dip of 10-15 s at 7-11 | not read again | 15-23 fps, with a dip of 10 s at 7-9 |
| Median of the whole route | about 12 fps | 17.2-17.9 fps | 18.5 fps | 21.6 and 22.0 fps in two runs (18.2 the same morning, before the day's changes) |
| The newer save: outside a house at dusk, 5,600 draws a frame / 11,600 in its widest view | | | 12.5-13 / 8.4-9.6 fps (the morning of the 28th) | 15.8-17.1 / 11.1-12.0 fps (median of a run 16.2, against 12.3) |
| Memory | 28-30 GB private | 25 GB private (a page file of 48-64 GB is needed with 32 GB of RAM), 12 GB of the card's | the same; the card's share is now logged every 30 s | the same; a table that grew without end in long sessions is bounded |

The aim was a median of 20 on the route: met on the 28th (see "The 28th"
below). The newer save's scenes draw two to three times as much and are not
there: about 16 fps outside the house, 12.5-16 inside it, 11-12 in its widest
view.

Sessions: a scripted run of 30 minutes of the newer save, the camera turned
by injected mouse moves, kept the device at 16.9 fps, the same in each third.
The owner played two sessions of about an hour on the 28th; the second ended
after 24 minutes in a crash in the title's own code (see "Known faults").

What sets the frame now: the processor, and of its time the layer's share,
not the title's. With `VICTORY_NO_DRAWS=1` (nothing drawn, everything else
running) the newer save holds the title's own 30 frames a second with 22 ms
of every 33 idle. With drawing, the title's five recording threads spend half
their time in the layer's binding of draws (`State::bind`): the title gives
every draw a descriptor table of its own, about 20,900 new ones a frame in the
widest view, and each is made again in the host's heap. The card is 30-55 %
busy. While the world streams, the sixteen DirectStorage workers also run five
cores' worth of decompression that the console does in hardware.

### The device loss

The card's driver loses the device (0x887A0007, no page fault, no breadcrumbs)
at the 2,048th live `ID3D12CommandAllocator`, whatever the lists recorded:
`D:\LEONIDA\tools\allocs.cpp` (not in the repository) makes them one after the
other and loses it there 4 times of 4; 1,900 run and run again. A play session
of 37 minutes had reached about 1,900 of them in a heavy area when it died.
`host/allocators.rs` now counts them, lends a list its prelude instead of
giving it one for life, and keeps no idle list above 1,500: about 1,200 are
alive in every run since. `VICTORY_THIN=1`, which lost the device within half
a minute in every run before, runs a whole test with that (and is slower than
the plain path here). Whether this was that session's loss is very likely, not
shown: the session cannot be played again by a script.

### The evening of the 27th: the picture in motion, the card's memory

After a 39-minute play session on those settings (device kept) three things
were looked into; the account is in the notes under "Third round".

- **Black things that move with the camera** were the layer's own frames, not
  the driver's frame generation. The Series S profile upscales with the
  console build of AMD FSR, which under this layer goes dark with a fine grid
  and ghosts for as long as the camera turns. The launcher now sets
  `VICTORY_UPSCALER=6` (the title's own TAA, a switch of upstream's): sharp
  frames in a turn, and on the old route a median of 16.7 against 15.7-16.2
  with 11 % less processor time a frame. FSR's two missing clears and its
  pipeline query are implemented (`VICTORY_UAV_CLEAR`); that did not cure
  FSR, which stays open. Indoors without ray tracing a room went black when
  the camera turned from its window: `VICTORY_AMBIENT_HOLD` holds the light
  that left the picture for some seconds (on; not yet judged in play).
- **The picture getting worse with play time** was the card filling up:
  nothing could free a texture that a stale descriptor slot still named, so
  from about 13 GB new textures waited. The log now has a `sizes:` line every
  30 s in every build, and on a full card the copies used longest ago that
  only slots hold are taken off it (`VICTORY_EVICT`; one that comes back is
  spared for half an hour). Tested by lowering the budget, where it settles
  with the picture and frame rate unchanged; not yet seen in a long session
  at the real limit.
- **The new save** (a house): 10-13 fps, the whole processor busy (670-770 ms
  of processor time a frame). Runs from it start in a different place each
  time, so speed is still compared on the old route. `-RayTracing` there:
  10.2 against 12.0 fps, darker and properly shadowed.

With the evening's settings on the old route: median 18.5 fps (lean build),
steady stretch 24-26 fps, heavy scene 18.1-18.9 fps (one run; 17.2-17.9, 22.4-23.5 and 17-18.3 before).

Not worth it here, measured or decided the same evening: `VICTORY_THIN=1`
(slower), `-Fast`, renderer port 2 again, a 1440p output on Series S (the
title stops), GPU decompression (the title's streams are zlib and BCPack,
which a PC card's DirectStorage does not decode), another allocator. Built-in
FSR frame generation is possible (the upscale call has depth and motion
vectors) but is weeks of work and would show its artifacts at 10-17 real
frames a second.

**No FSR 4 here.** This build has no PC FSR path at all. The picture is
upscaled by the title's own TAA, or with `VICTORY_UPSCALER=7` by the console's
FSR DLL, which is the older kind without machine learning (and is faulty in
motion under this layer). The forks that name FSR 4.1.2 answer the title's FSR
calls with the PC FidelityFX SDK instead; that is not brought over. It is not
ruled out by the card any more: FSR 4 ran on RX 9000 cards only until AMD's
INT8 model for older ones, reported for the RX 6000 series from Adrenalin
26.10.1 (October 2026) at a cost of 10-20 % of the card's time in others'
tests. The driver installed here (26.11.2) has the component
(`amdxcffx64.dll`). Whether the SDK then offers FSR 4 to this card under this
layer was not tried.

### The 28th: ports from VIctory-NVIDIA, the mouse, a settings window

[trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)
stands on foxhound, which was taken from the same cool_fox commit as this
tree, so its changes could be read as a plain difference and brought over
piece by piece (it was not built or run here). Each piece has a switch and was
measured by turning it on and off every 8 s inside one run. The notes have
the whole list under "Fourth round".

- **Speed** (the last column above): descriptor tables made only where a
  shader can read them (`VICTORY_TABLE_NAMED_ONLY=1`, after
  Op-lite/victory-scarlett: 31-46 % of the slots a frame are no longer made,
  and its check mode found no slot read that was not made), what shaders write
  into large write-combined buffers left on the card
  (`VICTORY_WC_NO_BACK=1`: 3-4 %, the picture's brightness unchanged between
  the on and off phases), and whole-texture hashes every 64th frame instead of
  every 8th (`VICTORY_TEXTURE_HASH_8=0`: 2.5-4 %; they found nothing the write
  guards had not seen in any run), and the read-back buffers of textures copied
  back kept instead of made and destroyed by every list (`VICTORY_BACK_POOL=1`:
  2.6 %).
- **Long sessions.** The table of placed views filled in about half an hour
  (the title leaves padding words of its descriptions unwritten, so equal
  views looked different) and then every view became a permanent entry: memory
  grew for as long as the session ran. The words are cleared now and entries no
  resource frees are capped. Also taken: page numbers given out again before
  they pass the title's 21 bits, raw buffer views kept inside their buffers,
  dynamic descriptor slots given back only to the heap they came from, a
  texture kept alive while a copy uses it, fence waits that notice a removed
  device, and a compare of shader writes that skipped the first part of large
  buffers (a bug of this tree's own).
- **Shaders.** A division that gave infinity where the console gives zero
  (the first run after this translates every shader again, once), and the
  console's early depth test for pixel programs (`VICTORY_EARLY_DEPTH=1`, off).
- **Mouse and keyboard.** The mouse is the pad's right stick
  (`VICTORY_MOUSE=stick`, the default): raw input, so it does not stop at the
  window's edge; left and right buttons are the triggers, the middle one the
  stick's click, the wheel the d-pad's left and right; F8 frees or captures
  the cursor. `VICTORY_MOUSE_SENS`, `VICTORY_MOUSE_INVERT_Y`,
  `VICTORY_MOUSE_DEADZONE` tune it; `VICTORY_PAD_KEYS` rebinds keys (Space is
  X, left Shift A, left Ctrl the left stick's click, R is B, G is Y, beside
  the keys the fork had). Letter keys count by their place on the keyboard,
  not their letter. Checked with injected motion: the camera turned both ways.
  Nobody has played with it yet, so sensitivity and dead zone are guesses.
- **A settings window**: `Settings.cmd` beside the launcher (`local\settings.ps1`).
  It saves `victory-settings.json`, which `play.ps1` applies; measurements
  (`trial.ps1`) pass `-NoSaved`.
- **Night light.** Palms and trees were magenta at night and the far shore
  had a violet band: the light probes' refresh pass was left out and their
  leftovers lit the picture. It runs now (`VICTORY_ACTIVATE_RAYS=1`) and the
  leftovers are dropped (after VIctory-NVIDIA 64d4931 and 826ba15); no change
  of frame rate.
- **The window.** The mouse is taken by a click in the picture, not when the
  window comes forward, so the title bar can be used; `-Fullscreen` (or the
  settings window) makes the window borderless and monitor-sized, which the
  AMD driver's frame generation (AFMF) wants. The process to name in AMD
  Software is `victory.exe` (`cool_fox-main\target\lean`), not the title's
  exe, which never runs as a process of its own.
- **From stellarr-studio/kelvaroq**: a mesh draw's indirect record read by an
  amplification stage on the card instead of a clamp pass of ours
  (`VICTORY_MESH_LAUNCH=1`, off: 3.5 % in the newer save, nothing on the
  route; its compiled stage is not in the repository, see "Running it
  here"), `VICTORY_NO_DRAWS=1`, which draws nothing (see above), and a region
  copied within one texture, which was dropped.

Measured without gain here and left off: a time cap for the texture pass
(`VICTORY_TEXSPK_PASS_MS`), its per-slot trims, helper threads at the
submitting thread's priority (`VICTORY_HELPERS_RAISED`), tearing presents
(`VICTORY_ALLOW_TEARING`), 64 KiB buffers made ahead (`VICTORY_BUFFERS_AHEAD`,
not measured); and again, one switch a run, the opt-in table switches of the
27th, a thread layout over the cores, and `VICTORY_THIN=1` (a little faster
in the widest view only). That fork's FSR 3 frame generation does not run without DLSS
(its own code turns it off), so it was not a candidate.

**In play.** The owner's sessions of the 28th, read from their logs:

- *Slower with time.* In an hour the PC's free memory fell from 18 GB to
  3-5 GB ("host memory pressure" in the log), and the system lowered the
  card's budget for the game from 15.6 to about 12.7 GB as the card filled;
  other programs held 2.7 GB of it, the driver's own service 1.5 GB. A restart
  of the game gives it back; fewer programs beside it (chat, launchers,
  lighting software) leave more. The table of placed views stayed at
  8,500-8,700 entries for the whole hour: the long-session fix holds in play.
- *Slower in the house.* The save loads inside it now (7,000-9,000 draws):
  12.5-16 fps from a fresh start. Nothing had worn out: the standard runs gave
  the morning's numbers, and borderless full screen costs nothing.
- The scripted 30 minutes above stay in one place; a long session through
  the world is still the real test.

### Where more could come from

- **Tables made once.** With a draw's constant buffers bound as root views
  instead of table entries, its table would hold only what its material holds
  and could be kept. A count in the game (`VICTORY_TABLE_SHAPES=1`, diagnostics
  builds) found that without them 35-45 % of the tables repeat; the rest
  differ in per-draw buffers at moving addresses. Reckoned from that, about
  one frame a second in the widest view, for a change of the translator. Not
  built.
- **The title's memory in the card's.** The processor's own reads of the
  card's memory (resizable BAR, a GPU upload heap) were measured here at
  850 ns each and never cached, against 10 ns for ordinary memory; its writes
  are as fast as ordinary memory's. So only memory the title writes and never
  reads can live there as it is; the rest needs pages that move to whichever
  side uses them, which is a rebuild of the layer's core. stellarr-studio/kelvaroq
  describes such a layer; it is not in its public patches.
- **Frame generation** fed by the title's FSR call, as crossducking/RAZDA4A-XEN
  does on AMD: about 2,100 lines, and it needs the title's FSR path, not its TAA.

### What moved the numbers here

| Change | Effect |
|---|---|
| 2026-11-28: `VICTORY_TABLE_NAMED_ONLY=1`, `VICTORY_WC_NO_BACK=1` (from 1 MB), `VICTORY_TEXTURE_HASH_8=0`, new host lists left open, helper threads woken one a job | median of the route 18.2 to 21.6-22.0 fps, heavy scene 18-19.7 to 21-22.4, steady stretch at the title's limit of 30; the newer save 12.3 to 16.2 with the pooled read-back buffers as well |
| `card_dirty` asks only the copies touched since it last asked (`VICTORY_CARD_TOUCHED=0`: as before) | steady stretch about 15.0 to 16.9 fps |
| `VICTORY_ASYNC_SUBMIT=1` | the busy end of the test 10-12 to 12.8-15 fps |
| `VICTORY_LEVELS_ON_DEMAND=0` on a 16 GB card | streaming stretch 2-9 to 7-13 fps; card memory 13.7-14.2 to 11-12 GB |
| Copies of title memory by 32-byte AVX2 moves instead of `rep movsb` (2.3-3.1 GB/s on Zen 2 when source and destination are not aligned alike, 8-19 GB/s with the moves), unwatched memory compared before it is sent, `VICTORY_LAND_ECHO=1` | steady stretch 17.7 to 19-21 fps |
| Draw-table work on the recording threads (`VICTORY_KEEP_QUICK`, `VICTORY_COPY_BATCH`, `VICTORY_BACK_NO_WAIT` and others, each `=0` for the old way) | heavy scene 10-13 to 13-17 fps with the other changes of that hour |
| `VICTORY_SOFT_VIEWS=copies`, after Op-lite/victory-scarlett: views of the title's batch page-mapping copies are mapped only when touched | streaming stretch 7-11 to 12-17 fps; its check mode found no differing page |
| `VICTORY_PORT_CONSTANTS=1`, renderer port 1 of avatarmanz/VIctory-7900XTX with its ordering fix: the title's 185 MB constants heap is read by the card in place | steady stretch 19-21 to 21-22 fps; the submitting thread 50 to 45 ms a frame |
| `VICTORY_PORT_CBV=1`, renderer port 5: constant buffers read as raw bytes in place | median 17.2-17.5 against 16.4-17.1 in runs taken in turn |
| The build without the diagnostics feature | 1-2 fps throughout |
| `VICTORY_UPSCALER=6`: the title's own TAA instead of the console build of FSR (made for the picture, see above) | median 16.7 against 15.7-16.2 in the diagnostics build; 492 ms of processor time a frame against 534-554 in the heavy scene |

`VICTORY_PORT_JOURNAL=1` (renderer port 7) is on for correctness, not speed:
it decides which pass over the descriptor heaps' records a submission may
take, where a local shortcut could take one begun too early.

What did not, on this PC (each measured; details in the notes):

- Profile-guided optimisation, two layouts of the title's threads over the
  cores, high process priority, fewer or lower DirectStorage workers,
  `VICTORY_SUBMIT_FRAMES=2`, the keep-awake loop off (worse).
- A thread of its own for sending a submission's lists (`VICTORY_SEND_ASIDE`),
  renderer ports 2 and 6 (`VICTORY_PORT_DESCRIPTORS`, `VICTORY_PORT_GUARD`),
  Op-lite's table memo (`VICTORY_TABLE_MEMO`: 76 % of the entries left alone,
  1-2 %), a second round of draw-table switches. All compiled in, off.
- Resizable BAR (`VICTORY_WINDOWS_BAR_MB`, `VICTORY_SEND_BAR`), a longer guard
  rest (worse), spinning helper threads, `VICTORY_INPLACE`, `-Fast`,
  `VICTORY_TEXTURE_MAX=auto`, the title's own settings file.

Known faults and loose ends:

- With the console build of FSR (`VICTORY_UPSCALER=7`, the Series S profile's
  own choice) the picture is dark with a grid and ghosts while the camera
  turns. Not found; the launcher avoids it with the title's TAA.
- `VICTORY_AMBIENT_HOLD` (the indoor light kept through a turn from a window)
  has not been seen in an indoor turn yet, and after a cut from a bright place
  to a dark one it leaves the dark one too bright for some seconds. `0` in
  `-More` turns it off.
- **A crash in the title's own code** (`+0x1884fb`, a read of address 0), 24
  minutes into a play session of the 28th, at 11 fps in a view of 9,000 draws:
  the title took a command allocator out of a pool of its own and found an
  empty slot. Never seen at that place before; memory was not short; the last
  autosave was a minute old. Whether a change of the 28th has a part in it is
  not known. If it comes back, `play.ps1 -Plain` (the settings window's safe
  mode) tells.
- `VICTORY_EVICT` (textures taken off a full card) has not acted yet: in an
  hour's session the card stayed just under its line while the system lowered
  the budget, and textures waited at the line instead. What the layer knows of
  a texture's use is weak where shaders pick textures by index, so a texture in
  use could be taken and be missing until it is brought back.
- 1.1 GB of the card holds second copies of memory the title describes in two
  ways; one texture with a view per description would give it back. Not done.
- The first run of a new build translates every shader again: half a minute at
  2 fps once the world loads. During such a run with `VICTORY_MESH_LAUNCH=1`
  the title stopped in its own code (a write to address 0); the runs after it
  were clean.
- With `VICTORY_MESH_LAUNCH=1` a mesh record over 65,535 groups (a slot the
  title never filled) runs 65,535 groups, where the clamp runs it empty.
- Soft views and renderer port 6 were made to compile together and not looked
  at beyond that: do not turn both on.
- A review of renderer port 5 did not get through its binding of root constant
  buffers; if the picture is wrong, `play.ps1 -Plain` takes the additions out.
- The sampling profiler (`VICTORY_PROFILE`) no longer dies at its first round
  (its stack walk now stops at two kinds of frame it could not follow). One run
  in about ten died in `amdxc64.dll` under `HostHeap::copy_to` on the 26th; not
  seen since.
- The title does not end when its window is closed.

### Running it here

```powershell
$env:RUSTFLAGS='-Ctarget-cpu=znver2'
cargo build --locked --profile lean -p victory                           # what the launcher runs
cargo build --locked --profile zen2 -p victory --features diagnostics    # for measuring (-Build zen2)
copy local\play.ps1 ..         # the launcher runs from the folder above
copy local\settings.ps1 ..; copy local\Settings.cmd ..; copy local\Play.cmd ..
..\play.ps1                    # Series S, the measured settings
..\Settings.cmd                # a window for the choices below; Play.cmd runs with what it saved
..\play.ps1 -Plain             # without the additions of 2026-11-27 and 28
..\play.ps1 -Fullscreen        # borderless and monitor-sized (for AFMF); ..\tools\fullscreen.ps1 does it to a running game
..\play.ps1 -More @{VICTORY_MOUSE='off'}     # no mouse look (F8 frees the cursor while playing)
..\play.ps1 -RayTracing        # the title's ray-traced indirect light (10.2 against 12.0 fps in the house)
..\play.ps1 -More @{VICTORY_UPSCALER='7'}    # the console build of FSR back (faulty in motion)
..\play.ps1 -More @{VICTORY_NO_DRAWS='1'}    # nothing drawn: what the title's own code and the layer's services cost
```

`VICTORY_MESH_LAUNCH=1` needs its stage's code, which the repository does not
hold (no compiled bytes are taken in): `crates\victory-gpu\src\launch.hlsl`
compiled with `dxc -T as_6_6 -E main -Fo launch.dxil launch.hlsl`, kept as
`launch.dxil` beside `victory.exe` or named by `VICTORY_MESH_LAUNCH_CODE`. The
launcher names `tools\launch.dxil` when it is there. Without it the switch
stays off.

Each run's log (`%LOCALAPPDATA%\victory\logs\run-*.log`, the newest ten kept)
has a line `victory_gpu::residency: sizes: ...` every 30 s (the card's use
against the line where new textures start to wait, the PC's free memory, the
placed views' table) and, since the 28th, the frame rate every 5 s, so a play
session's log says when it slowed and why.

The launcher looks beside itself for this checkout as `cool_fox-main` and for
the dump as `victory` (here both are in `D:\LEONIDA`). `local\tools` holds the
scripts the measurements were made with (`trial.ps1` for one unattended run,
`queue.ps1` for a list of them, `ab.ps1` and `fps.ps1` to read the logs,
`run-check.ps1` for the standard runs, `vram-watch.ps1` for who holds the
card's memory, `fullscreen.ps1`); they expect that layout too.

Everything below is the README of the fork this is built on, as it was.

---

# VIctory on an RX 7900 XTX

## Run the codec_d Windows build

Download and extract the Windows x64 ZIP from the [private releases](https://github.com/codec-d/cool_fox/releases/latest). Open PowerShell in the extracted folder and point the launcher at your own complete Xbox dump.

```powershell
$env:VICTORY_GAME_DIR = 'D:\Games\MyDump'
.\Play-VIctory.cmd pareto-residency
```

The launcher selects Series S and the RTX-tested residency settings. It builds its shader cache locally under `%LOCALAPPDATA%\VIctory\cache-pareto`. Set `VICTORY_CACHE_DIR` to reuse an existing cache outside the checkout. Windows x64, an AVX2 CPU, and a Direct3D 12 GPU with shader model 6.6 and mesh shader support are required.

To build from this checkout, install the pinned Rust toolchain and the MSVC C++ build tools with a Windows SDK, then run `cargo build --release --locked -p victory`. The same launcher finds `target\release\victory.exe`. The sections below describe the upstream AMD fork and its separate launcher.

A fork of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer
that runs an Xbox Series title natively on Windows from files the user supplies.
This one is about **speed on AMD RDNA 3**: the world at 30 frames a second on
one PC, without giving up the picture. It is not there yet.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## Where it stands (2026-11-25)

Tested on one machine only: Windows 11, Intel i9-12900K, 64 GB RAM, Radeon
RX 7900 XTX, 1440p, the Series X profile.

| | |
|---|---|
| Menus, videos, loading screens | 30 fps |
| Prologue, indoors | 50-75 ms a frame (13-20 fps) |
| First mission with the boat | 46-53 ms (19-22 fps) |
| Street chase with many cars and people | 100-165 ms (6-10 fps), single frames far longer |
| Outdoors on foot, the camp | 60-90 ms |
| Flying | 42-57 ms |
| Longest session so far | 41 minutes, no crash |
| Memory | 40-46 GB of private memory: **64 GB of RAM recommended** |

It started at 280 ms a frame in the same scenes two days earlier.

What is known to be wrong:

- Trees, plants and far buildings flicker outdoors in some places.
- Rooms with little direct light are too dark without `-RayTracing`.
- Textures of what just came into view appear late while the title streams.
- The first run with a new driver or a new build stutters while the driver makes
  pipelines (`victory warm` makes them ahead).
- Recording a frame in the world makes the title's own watchdog end it.

## How to run it

You need Windows 10/11 x64, a CPU with AVX2, a Direct3D 12 GPU with shader
model 6.6 and mesh shaders, Rust (the toolchain is pinned), the MSVC build
tools, and your own dump of the title.

```powershell
git clone https://github.com/avatarmanz/VIctory-7900XTX
cd VIctory-7900XTX
copy victory.example.toml victory.toml      # then set your paths, outside this folder
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path of your copy's executable>
```

`scripts\play.ps1 -Safe` leaves out the newest, faster ways; try it first when
something is wrong. `-RayTracing` turns the title's ray-traced indirect light on.

Before the first run, ahead of time (both can be stopped and go on later):

```powershell
target\diag\victory.exe shaders <the shader archives>   # every shader translated, minutes
target\diag\victory.exe warm --used                     # pipelines earlier runs drew with, for a new driver or build
```

Commands, debugging switches and upstream's own description:
[docs/README-fxceless.md](docs/README-fxceless.md). Every `VICTORY_...` switch is
described in a comment where it is read.

## What is different here

In short; the reasons and the measurements are in [docs/findings.md](docs/findings.md).

- **List calls are written down, not carried out, on the title's threads**
  (`VICTORY_THIN`): eight threads of ours translate them.
- **Submissions are prepared by a thread of ours and joined**
  (`VICTORY_ASYNC_SUBMIT`, `VICTORY_JOIN_PARTS`), with what can be spread over
  threads spread: refreshes, compares (AVX2), descriptor records, landings.
- **What shaders wrote comes back beside the write guards**, by the dwords that
  changed, on a thread of its own (`VICTORY_RELAY`, `VICTORY_LAND`).
- **Buffer fills that need bytes still on the card are done on the card**
  (`VICTORY_CARD_STEPS`) instead of waiting for it.
- **The title's writes are caught more cheaply**: one view opened at a fault,
  blocks that rest, places in the title's code that look before they write.
- **Textures go up on a copy queue of their own** and a slot shows one only after
  its upload ran, which also ended a device loss that came every 15 minutes or so.
- **Boats float**: textures that shaders write and the title's CPU reads go back
  to title memory (from fxceless and Geckomacabre, on by default here).
- **Frame record and replay** with per-pass times and shader variants compared
  turn by turn ([docs/replay.md](docs/replay.md)).

## Credits

This is a tree of other people's work with more on top. The history is kept, and
commits taken from elsewhere name the commit and its author.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and
  the shader recompiler.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**: the fork
  this one started from, and the people whose pull requests it carries.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)**: ray tracing fixes,
  cube gradients, sparse textures.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**:
  the ambient light idea, pipeline workers, and work by romainhedouin.
- **[FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY)**.
- **[myokex/victory-amd](https://github.com/myokex/victory-amd)**: the guard over
  every view of a page (with Spexivus, joroyt and tightfall), and Joshua Odom's
  reads into title memory.
- **Geckomacabre** and **cxy0072019-sketch**: the texture read-back.
- **[XCL](https://github.com/ivall/xcl)** (GPL-2.0-only) was read for how the same
  title behaves under another layer; no code of it is here.
- This fork's changes were made with [Claude Code](https://claude.com/claude-code).
- For LHVII: **codec_d**'s cool_fox, the tree this starts from;
  **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**,
  renderer port 2; **Belobug/VIctory-Belobug-AMD** and `VIctory-vitesse`, the
  texture size cap.

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE); the one file that is not
covered is named in [docs/asset-policy.md](docs/asset-policy.md).
