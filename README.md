# LHVII: VIctory on an RX 6900 XT and a Ryzen 7 3700X

CGBJ's [cool_fox](https://github.com/DoubleGhosty/cool_fox) at f4b48ad (a fork
of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer that
runs an Xbox Series title natively on Windows from files the user supplies),
tuned for one PC that is slower than the ones the forks were written on.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## Status

One PC: Windows 11, Ryzen 7 3700X, 32 GB RAM, Radeon RX 6900 XT 16 GB
(resizable BAR on), Series S profile, the title's own TAA upscaler, ray tracing
off. Figures come from scripted runs from fixed saves; every comparison is
recorded in [docs/local-6900xt.md](docs/local-6900xt.md).

| Scene | 26 Nov | 27 Nov | 28 Nov (now) |
|---|---|---|---|
| Test route, light scene | 16.5-18.5 fps | 22.4-26 fps | 29-30 fps (the title's 30 fps cap) |
| Test route, heavy scene (3,550 draws) | 10-13 | 17-18.9 | 21-22.4 |
| Test route, streaming | 7-13 | 12-19 | 15-23 |
| Test route, median | ~12 | 17.2-18.5 | 21.6-22.0 |
| Open world at dusk (5,600 / 11,600 draws) | | 12.5-13 / 8.4-9.6 | 15.8-17.1 / 11.1-12.0 |
| Interior (7,000-9,000 draws) | | 10-13 | 12.5-16 |
| Memory | 28-30 GB private | 25 GB private, 11-12 GB VRAM | same |

A 30-minute scripted run in the open world held 16.9 fps throughout; with
FSR 3 frame generation (`-FrameGen`) it renders 17-18 and shows about 36, and
the test route renders 21.4 and shows 44. With 32 GB of RAM a page file of 48-64 GB is needed.

**What limits performance.** The CPU; the GPU is 30-55 % busy. With nothing
drawn (`VICTORY_NO_DRAWS=1`) the open world runs at the title's 30 fps cap with
two thirds of each frame idle, so the remaining cost is the layer's, not the
title's. Most of it is per-draw binding on the title's five recording threads:
every draw has a descriptor table of its own (about 21,000 new tables a frame
in the heaviest view), each rebuilt in the host's heap. While the world
streams, DirectStorage decompression (zlib and BCPack, done in hardware on the
console) takes about five cores.

## Changes in this tree

Each change has a `VICTORY_*` switch. The launcher (`local/play.ps1`) sets the
measured defaults; `-Plain` turns the recent additions off.

**Performance**
- Descriptor tables built only for the slots a shader reads (`VICTORY_TABLE_NAMED_ONLY`).
- Renderer ports 1, 5 and 7: the constants heap read in place, constant buffers
  read as raw views, a journal of descriptor-heap writes.
- Page-mapping copies kept as soft views, mapped only when touched (`VICTORY_SOFT_VIEWS`).
- Shader writes to large write-combined buffers stay on the GPU (`VICTORY_WC_NO_BACK`).
- AVX2 copies instead of `rep movsb`, which is 3-8x slower on Zen 2 when
  source and destination are not aligned alike.
- Draw-table caches, fewer texture hashes, pooled read-back buffers, a build
  without diagnostics (`--profile lean`).
- Indirect mesh draws launched by an amplification shader instead of a clamp
  pass (`VICTORY_MESH_LAUNCH`): 1.5-3.5 % shorter frames.
- A list's upload buffers taken from a pool (`VICTORY_UPLOAD_POOL`): 2.5-4 %
  shorter frames.

**Stability and memory**
- Live command allocators kept under the AMD driver's limit of 2,048, past
  which the device is removed (0x887A0007).
- The placed-view table bounded; it grew without limit after about 30 minutes.
- Textures evicted from a full card (`VICTORY_EVICT`) only when nothing a
  shader could still read shows them; card and RAM use logged every 30 s.
- Fixes for page-number reuse, raw view bounds, dynamic descriptor slots,
  fence waits after a device loss, aliased-texture lifetime, region copies
  within one texture, and the profiler's stack walk.
- From VIctory-NVIDIA's release of 2026-11-29: async call and task queue
  races, remaps that left holes, a refused memory commit retried, copy-backs
  landed before their pages are remapped, two use-after-frees in the queue
  code, freed memory reported to renderer port 1, and the title's 30-second
  hang watchdog switched off (`VICTORY_TITLE_WATCHDOG=1` keeps it).

**Rendering**
- The title's TAA instead of the console FSR build (`VICTORY_UPSCALER=6`),
  which shows a dark grid and ghosting while the camera moves.
- Or the title's FSR calls served by AMD's PC FidelityFX SDK (`-FsrPc`,
  `VICTORY_FSR_PC`): FSR 4.1.2 on this card, no grid, same frame rate as TAA.
- FSR 3 frame generation fed by the title's depth and motion vectors
  (`-FrameGen`, `VICTORY_FIDELITYFX_FRAMEGEN`): twice the frames shown for
  about 3 % of the rendered ones (its presents are sent ahead like plain
  ones, `VICTORY_FRAMEGEN_AHEAD`). Off by default.
- Light probes refreshed and their violet artifacts filtered
  (`VICTORY_ACTIVATE_RAYS`, `VICTORY_AMBIENT_VIOLET`): fixes magenta foliage at night.
- Indoor light held through camera turns (`VICTORY_AMBIENT_HOLD`), UAV clears,
  a division edge case in translated shaders.

**Input and window**
- Mouse look as the right stick from raw input (`VICTORY_MOUSE`, `_SENS`,
  `_INVERT_Y`, `_DEADZONE`): click in the window to capture, F8 to release.
  Extra key bindings (`VICTORY_PAD_KEYS`).
- Borderless full screen (`-Fullscreen`) for AMD Fluid Motion Frames; add
  `victory.exe` in AMD Software, not the title's exe.
- A frame-rate cap (`-FpsCap`, `VICTORY_FPS_CAP`) for an even base under an
  external frame generator such as Lossless Scaling.
- A settings window (`Settings.cmd`).

**Measurement modes**
- `VICTORY_NO_DRAWS` and `VICTORY_TABLE_SHAPES`.

Measured without gain here: `VICTORY_THIN`, renderer ports 2 and 6, the table
memo, resizable-BAR uploads, PGO, thread affinity layouts, texture-pass time
caps, raised helper-thread priority, tearing presents, redoing faulting stores
or copies beside the write guards, and from VIctory-NVIDIA's release: the wait
for the heap pass moved to submission, a bitset for free descriptor slots,
per-draw and write-guard micro changes (each within 1 %). Upstream PR 3615 (hot pages by
`GetWriteWatch`) does not apply: this tree already uses write watches where
Windows allows them.

### What moved the numbers

| Change | Effect |
|---|---|
| Named-only tables, write-combined writes kept on the GPU, fewer texture hashes, pooled read-backs | test route median 18.2 → 21.6-22.0; open world 12.3 → 16.2 |
| Renderer port 1 | light scene 19-21 → 21-22 fps |
| Renderer port 5 | median 16.4-17.1 → 17.2-17.5 |
| Soft views | streaming 7-11 → 12-17 fps |
| AVX2 copies and related copy changes | light scene 17.7 → 19-21 fps |
| Draw-table caches | heavy scene 10-13 → 13-17 fps |
| `VICTORY_LEVELS_ON_DEMAND=0` | streaming 2-9 → 7-13 fps; VRAM 14 → 11-12 GB |
| `VICTORY_ASYNC_SUBMIT=1` | busy stretch 10-12 → 12.8-15 fps |
| Touched-copy list for card copies | light scene 15.0 → 16.9 fps |
| Title's TAA instead of console FSR | median 15.7-16.2 → 16.7; 11 % less CPU per frame |
| Lean build | +1-2 fps |
| Mesh launch on the GPU | 1.5-3.5 % shorter frames |

## Known issues

- One crash in the title's code (`+0x1884fb`, null command allocator from the
  title's own pool) 24 minutes into a session; cause unknown. If it recurs,
  try `-Plain`.
- In long sessions free RAM can fall to 3-5 GB and Windows lowers the game's
  VRAM budget while other programs hold VRAM; textures then load late.
  Restarting the game or closing other programs helps.
- The console FSR path (`VICTORY_UPSCALER=7`) shows a dark grid and ghosting in motion.
- On a full card textures wait (shown grey) instead of being evicted: on this
  title nearly every texture is reachable by a shader that leaves no trace of
  use, so eviction finds nothing it may take. The old rule (`VICTORY_EVICT=all`)
  frees memory but blacks out textures in view.
- Trees are reported to pop in and out near the end of the test route; not
  reproduced in captures yet.
- `VICTORY_AMBIENT_HOLD` leaves a dark room too bright for a few seconds after
  a cut from a bright scene.
- The first run of a new build re-translates every shader (about 30 s at 2 fps).
- Frame generation from 12-17 rendered frames adds a frame of latency and
  shows small artifacts where objects uncover the background; AFMF must be
  off with it.
- Soft views together with renderer port 6 are untested.
- About 1.1 GB of VRAM holds duplicate copies of memory the title describes twice.
- The title does not exit when its window is closed.

## Possible next steps

- Cache descriptor tables across draws by binding constant buffers as root
  views: about 40 % of tables would repeat, estimated +1 fps in the heaviest view.
- A unified memory model (title memory owned by the GPU, moved on CPU
  access). CPU reads from VRAM measured 850 ns each and uncached, so only
  write-only data can live there directly.

## Running it

```powershell
$env:RUSTFLAGS='-Ctarget-cpu=znver2'
cargo build --locked --profile lean -p victory                           # what the launcher runs
cargo build --locked --profile zen2 -p victory --features diagnostics    # for measuring (-Build zen2)
copy local\play.ps1 ..         # the launcher runs from the folder above
copy local\settings.ps1 ..; copy local\Settings.cmd ..; copy local\Play.cmd ..
..\play.ps1                    # Series S, the measured settings
..\Settings.cmd                # settings window; Play.cmd starts with the saved choices
..\play.ps1 -Fullscreen        # borderless full screen
..\play.ps1 -FrameGen          # PC FSR 4 upscaling + FSR 3 frame generation (AMD's DLLs needed, below)
..\play.ps1 -FsrPc             # PC FSR 4 upscaling only
..\play.ps1 -FpsCap 13         # frames begin at most 13 times a second
..\play.ps1 -Plain             # without the recent additions
..\play.ps1 -RayTracing        # the title's ray-traced lighting (about 15 % slower)
..\play.ps1 -More @{VICTORY_MOUSE='off'}     # no mouse look
```

- The mesh launch needs `launch.hlsl` compiled
  (`dxc -T as_6_6 -E main -Fo launch.dxil launch.hlsl`) and placed in
  `..\tools` (the launcher then turns it on), beside `victory.exe`, or named
  by `VICTORY_MESH_LAUNCH_CODE`; the repository holds no compiled code.
- `-FsrPc` and `-FrameGen` need AMD's signed `amd_fidelityfx_loader_dx12.dll`,
  `amd_fidelityfx_upscaler_dx12.dll` and `amd_fidelityfx_framegeneration_dx12.dll`
  from the [FidelityFX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK)
  v2.4.0 (`Kits/FidelityFX/signedbin`) in `..\fidelityfx`, under AMD's licence.
  They load only with a valid AMD signature.
- Logs go to `%LOCALAPPDATA%\victory\logs` (the newest ten are kept), with the
  frame rate every 5 s and card and RAM use every 30 s.
- The launcher expects this checkout as `cool_fox-main` and the game dump as
  `victory` beside it. `local\tools` holds the measurement scripts.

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

---

## Additional credits

LHVII takes code and findings from these projects. Thanks to their authors.

- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and contributors:
  the layer this all runs on.
- CGBJ (codec_d): [cool_fox](https://github.com/DoubleGhosty/cool_fox), the tree
  LHVII starts from.
- [VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA) by
  trustno1-coder, built on [foxhound](https://github.com/readmet3xt-lab/foxhound)
  by readmet3xt-lab: the bounded placed-view table, the night lighting fixes,
  write-combined copy-back, the mouse device, and many smaller fixes.
- Belobug (VIctory-Belobug-AMD): the violet probe filter, the texture size cap
  and the ambient light estimate.
- [DexNom/VIctory](https://github.com/DexNom/VIctory): its renderer and memory
  handling, studied for the upscaler and VRAM work.
- [RAZDA4A-XEN](https://github.com/crossducking/RAZDA4A-XEN) by crossducking:
  the PC FidelityFX upscaler serving the title and FSR 3 frame generation.
- [Kelvaroq](https://github.com/stellarr-studio/kelvaroq) by Stellarr Studio:
  the mesh launch on the GPU, the no-draw mode, the region copy and parallel
  compare fixes.
- Also: Op-lite (victory-scarlett) for soft views and named-only tables,
  avatarmanz (VIctory-7900XTX) for renderer ports 1, 5 and 7, and fxceless
  (victory-fork).
