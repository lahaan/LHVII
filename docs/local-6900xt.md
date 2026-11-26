# Local notes: one PC (RX 6900 XT 16 GB, Ryzen 7 3700X, 32 GB)

This branch is codec-d/cool_fox at f4b48ad plus changes made while tuning it
for one machine: Windows 11, Ryzen 7 3700X, 32 GB RAM, Radeon RX 6900 XT
16 GB (driver 32.0.21045.29003), Series S profile, ray tracing off. Nothing
here was tested on any other PC. No game files are in the repository; the
tools refuse to write game-derived output under the checkout.

## How it is run and measured

- `local/play.ps1` is the launcher (it expects the layout `D:\LEONIDA`:
  this checkout as `cool_fox-main`, the dump as `victory`, the tools as
  `tools`). Binary: `target\zen2\victory.exe`, built with
  `$env:RUSTFLAGS='-Ctarget-cpu=znver2'; cargo build --locked --profile zen2 -p victory --features diagnostics`.
- `local/tools/trial.ps1 -Label <text> [-More "VICTORY_X='1'"]` starts a run
  with scripted pad presses from one save point, closes it, and prints frames
  a second per 5-second log interval, the submitting thread's time a frame and
  whether the device was lost.
- Not in the repository (the asset policy's allowlist has no `.py` or `.cpp`):
  the readers kept beside the checkout in `D:\LEONIDA\tools`. `intervals.py
  <run log>` gives a table per interval; `analyze.py`, `whole.py` and
  `callers.py` read a `VICTORY_PROFILE` file; `pin.cpp` and `threads.cpp` set
  and list thread affinity.
- A run has the same shape each time: loading in, a steady stretch of about
  nine intervals, then a streaming stretch. The steady stretch repeats to
  about 1 fps; the streaming stretch varies between identical runs.

## Where it stands (2026-11-26)

Steady stretch 16.5-18.5 fps (about 57 ms a frame); streaming stretch 7-13.
What sets the frame is the thread that prepares and sends submissions
(`victory-submit`): about 43 ms of its own time a frame, in about 30
submissions.

## What changed the numbers

| Change | Effect |
|---|---|
| `shadow.rs` `card_dirty` asks only touched copies (`VICTORY_CARD_TOUCHED=0`: as before) | steady stretch about 15.0 -> 16.9 fps |
| `VICTORY_ASYNC_SUBMIT=1` (launcher) | steady the same; the busy end of the run 10-12 -> 12.8-15 fps |
| `VICTORY_LEVELS_ON_DEMAND=0` (launcher; was 1) | streaming stretch 2-9 -> 7-13 fps, card memory 13.7-14.2 -> 11-12 GB, no passes left without room |

## Tried, no gain here

- `VICTORY_THIN=1`: loses the GPU device 12-29 s into the world, 8 of 8 runs;
  a race between its translating threads (1 thread: no loss, slower).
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

## Known faults

- One run in about ten died with an access violation in `amdxc64.dll` under
  `HostHeap::copy_to`.
- `VICTORY_PROFILE` crashed a run once (`RtlVirtualUnwind` under
  `crash::unwind_into`).
