# LHVII: VIctory on an RX 6900 XT and a Ryzen 7 3700X

[codec-d/cool_fox](https://github.com/DoubleGhosty/cool_fox) at f4b48ad (a fork
of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer that
runs an Xbox Series title natively on Windows from files the user supplies),
with changes made while tuning it for one PC that is slower than the ones the
forks were written on.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## Where it stands on this PC (2026-11-26)

One machine only: Windows 11, Ryzen 7 3700X, 32 GB RAM, Radeon RX 6900 XT
16 GB (resizable BAR on), Series S profile, ray tracing off. Measured from one
save point with scripted input; the full account is in
[docs/local-6900xt.md](docs/local-6900xt.md).

| | |
|---|---|
| Steady stretch in the world | 16.5-18.5 fps (about 57 ms a frame) |
| While the title streams | 7-13 fps |
| Memory | 28-30 GB of private memory (a page file of 48-64 GB is needed with 32 GB of RAM), 11-12 GB of the card's |
| What sets the frame | the one thread that prepares and sends submissions: about 43 ms of its own work a frame, in about 30 submissions. The card is not the limit. |

What moved the numbers here:

| Change | Effect |
|---|---|
| `card_dirty` asks only the copies touched since it last asked (`shadow.rs`; `VICTORY_CARD_TOUCHED=0`: as before) | steady stretch about 15.0 to 16.9 fps |
| `VICTORY_ASYNC_SUBMIT=1` | steady stretch the same; the busy end of the test 10-12 to 12.8-15 fps |
| `VICTORY_LEVELS_ON_DEMAND=0` on a 16 GB card | streaming stretch 2-9 to 7-13 fps; card memory 13.7-14.2 to 11-12 GB; no passes left waiting for room |

What did not, on this PC:

- `VICTORY_THIN=1` loses the GPU device 12-29 s into the world in every run: a
  race between its translating threads (one thread: no loss, but slower).
- Resizable BAR (`VICTORY_WINDOWS_BAR_MB`, `VICTORY_SEND_BAR`), thread
  affinity, a longer guard rest (worse), spinning helper threads, earlier heap
  sync rounds, `VICTORY_INPLACE`, `-Fast`, whole-program optimisation for Zen 2.
- The texture size cap of VIctory-Belobug-AMD (`VICTORY_TEXTURE_MAX=auto`,
  ported, off by default): no gain once levels-on-demand is off.
- Renderer port 2 of avatarmanz/VIctory-7900XTX (`VICTORY_PORT_DESCRIPTORS=1`,
  back-ported, off by default): all six stores patch and it runs, with no gain,
  and its fallback finds 150-380 view records a frame that no store told of.
- avatarmanz/VIctory-7900XTX main (2de9980) as a whole lost the device in both
  runs here, 31 s and 47 s into the world.
- The title's own settings file (async compute, transfer queues, LOD scales):
  no effect on submissions or list calls.

Known faults: about one run in ten dies with an access violation in
`amdxc64.dll` under `HostHeap::copy_to`; the sampling profiler
(`VICTORY_PROFILE`) crashed a run once.

### Running it here

```powershell
$env:RUSTFLAGS='-Ctarget-cpu=znver2'
cargo build --locked --profile zen2 -p victory --features diagnostics
copy local\play.ps1 ..         # the launcher runs from the folder above
..\play.ps1                    # Series S, the measured settings
..\play.ps1 -PinSubmit         # also keeps the submitting thread on one core
```

The launcher looks beside itself for this checkout as `cool_fox-main` and for
the dump as `victory` (here both are in `D:\LEONIDA`); `-PinSubmit` also needs
`tools\pin.exe` there, which is not in the repository.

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
