# Developing Iron Dunes

How to build, test and check the port, and how to chase a difference from
retail. Start with [the README](../README.md) for what the project is and
[COMPATIBILITY.md](COMPATIBILITY.md) for the rules the port follows.

## Building and testing

Requires a stable Rust toolchain. The simulation and format crates have no
third-party dependencies; the viewer (`crates/viewer`) uses `winit` for
its window, `softbuffer` for the 2D view and `wgpu` (with `pollster`) for
the 3D one.

```sh
cargo test --workspace
```

The full gate (formatting, Clippy, fixture regeneration, debug and release
tests) runs locally; GitHub Actions only runs it when started by hand:

```sh
tools/ci_local.sh
```

`tools/gates.sh TAG` runs the full pre-push gate: `tools/ci_local.sh`,
`tools/replay_progress.sh` and `tools/skirmish_matrix.sh` at once, with the
results in `target/gates/`. The replay and matrix runs need
`OXIDE_HOUR_INSTALL`, `OXIDE_HOUR_BASE_INSTALL` and `OXIDE_HOUR_REPLAY_CORPUS`,
set in the environment or in a local env file (`OXIDE_HOUR_ENV`, default
`target/tmp/env.sh`).

Settings were named `IRON_DUNES_*` up to 1.0.0. The programs still read an
old name when the new `OXIDE_HOUR_*` one is unset, and the tools'
`tools/env_compat.sh` copies old names to new ones, so older env files keep
working.

To also run the tests that read your own installation (read-only):

```sh
OXIDE_HOUR_INSTALL=path/to/ZeroHour OXIDE_HOUR_BASE_INSTALL=path/to/Generals \
  cargo test --workspace -- --nocapture
```

The logic tests live in `crates/logic/tests/`, grouped into topic binaries
(`aircraft`, `ai_skirmish`, `combat`, `contain`, `movement`, `object`, `pools`,
`scripts` and so on), each a directory of one file per subject. Run one topic
with `cargo test -p oxide-hour-logic --release --test <topic>`, or the tests of
one file with `--test <topic> <file>::`. `skirmish_headless_gate` stays its own
binary because `tools/skirmish_matrix.sh` runs it. Tests that need the game
installation read `OXIDE_HOUR_INSTALL` and skip without it. The LAN tests in
`crates/net/tests/lan.rs` read `OXIDE_HOUR_REPLAY_CORPUS`, the folder that holds
the `.rep` files (it defaults to the pinned corpus under `reference/checkouts/`,
and the tests skip when that folder is missing).

A crafted replay is compared with its retail oracle by printing the port's
logic CRCs (`OXIDE_HOUR_REPLAY_PRINT_CRCS=1`) and passing them to
`tools/craft_compare.py`. `OXIDE_HOUR_REPLAY_CRC_EVERY_FRAME=1` computes the
CRC on every frame and finds the exact first divergence. For sweeps,
`OXIDE_HOUR_REPLAY_CRC_STRIDE=N` samples less often. It computes the CRC every
gcd(N, interval) frames, where interval is the replay's own CRC interval, so
the recorded checks still run. Use a divisor of 100, such as 25, for the
crafted replays. The compare
then names the first sample that differs and the last one that matched.

A small diagnostic tool is included; run it with no arguments for usage:

```sh
cargo run -p oxide-hour-tools
```

A divergence hunt late in a long replay need not replay the whole game each
time. Save a checkpoint once, then rerun only the window from it with the
usual `--crc-dump`, `--until`, `OXIDE_HOUR_REPLAY_*` and trace options:

```sh
oxide-hour-tools replay game.rep --save-at 70000:target/tmp/game-70000.sav
oxide-hour-tools replay game.rep --resume-from target/tmp/game-70000.sav \
  --crc-dump target/tmp/dump --until 70720
```

A checkpoint is the logic snapshot, loaded into a freshly started game of
the same replay. Trust it only for a replay that `tools/save_roundtrip.sh`
round-trips cleanly at nearby frames.

Regenerating the reference fixtures (`tools/generate_*.py`) needs Python 3
and a C++ compiler; C++ is used only at development time and is not linked
into the port.

## Building for Windows

The viewer and tools cross-build from Linux to `x86_64-pc-windows-gnu`
without a mingw, clang or MSVC install: rust-lld links them against the
mingw libraries from Rust's own `rust-mingw` component, and a small Python
script stands in for `dlltool`. On Windows the viewer plays audio through
WASAPI (`cpal`) instead of `pw-cat`/`pacat`.

```sh
tools/windows/setup_toolchain.sh   # once: rustup target, rust-mingw libs, dlltool shim
tools/windows/build.sh             # target/windows/x86_64-pc-windows-gnu/release/*.exe
```

To try the executables under Proton's wine (default `Proton 11.0`, override
with `PROTON`), in a prefix of their own under `target/windows`:

```sh
tools/windows/wine_prefix.sh       # once: Proton's vkd3d DLLs for d3dcompiler_47
. tools/windows/wine_env.sh        # maps OXIDE_HOUR_INSTALL to wine's Z: drive
wine "$WIN_RELEASE/oxide-hour-viewer.exe" play
```

## The gate

Push only work that passed the local gate (`tools/gates.sh`, above): a
replay may not match fewer CRC checks than before, and the skirmish matrix may
show only the known Hovercraft map error. A change that departs from the
source gets a note in [the compatibility notes](COMPATIBILITY.md). A change to
anything the docs state (counts, tools, capabilities) updates README.md and
the progress log in [PORTING_PLAN.md](PORTING_PLAN.md) in the same push.

## How correctness is checked

EA's released `GeneralsMD` source is the reference. The community
modernization by TheSuperHackers is a second reference, and community
changes are adopted only after individual review. Tests compare the port
with C++ functions compiled from both pinned upstream sources. Optional
tests run against a real installation. Agreement with the retail
executable is measured against the logic CRCs recorded in a corpus of ten
1.04 replays, and all ten match retail to their end
(`tools/replay_progress.sh`). Crafted replays written by the port's bot are
checked frame by frame against the retail executable (`tools/craft_oracle.sh`,
`tools/craft_compare.py`): 67 of 67 stock ones in batches 1-10 match to the end,
and so do all the stock ones in batches 11 and 12 (83 of 83), and so do all 16 in
batches 13 and 14: 99 of 99, and all 8 in batch 15: 107 of 107. ShockWave
replays are checked the same way (`tools/shockwave_oracle_tree.sh`), and
all 94 in batches 5-23 match to the end.

Retail records no single-player game, and it plays every replay back as a
multiplayer session, which turns a mission map into a skirmish. Campaign and
General's Challenge maps are therefore compared without a replay: both sides
start the map as the debug build's `-file` does, with no input, and log the
logic CRC of every frame. `tools/mission_oracle.sh` patches a debug oracle
build so `-replay <map>` starts a single-player game, and `oxide-hour-tools
mission-crcs <map> <frames>` does the same in the port;
`tools/craft_compare.py` finds the first frame that differs. Of the 16
ShockWave mission maps, all 16 match: the challenge maps and Training01 to
retail's end, the campaign maps through 3,000 frames and MD_USA01 through
10,000. On Normal, all 45 stock mission maps in MapsZH.big and 7 ShockWave
maps (52 missions in all) match to the mission's end or to frame 60,000; on
Hard and Easy all 45 stock maps and all 7 ShockWave maps match to the
mission's end or to frame 30,000. The mission check can now start them at any
difficulty or as a General's Challenge.

Simulation CRCs cannot see drawing bugs, so the client is also compared with
retail picture by picture: `tools/compare_retail.sh` renders the same replay
frame and camera in the retail oracle and in the viewer, on a private headless
display (`tools/headless_display.sh`, which needs gamescope), and scores each
pair by SSIM. With `PARTICLES=1` the retail run also logs retail's live
particle count every hundred frames, which the viewer (watch3d or play)
prints for the same replay with `OXIDE_HOUR_PARTICLE_COUNTS=1`; with `2` on
both sides each priority's count is logged every frame, and on the frames
listed in `PDUMP` (retail) or `OXIDE_HOUR_PARTICLE_DUMP` (viewer) every
particle system's share, by template. `oxide-hour-viewer asset-sweep [OUT]`
walks every object template's draw modules through every condition and
transition state and lists, tab separated, what the drawing names but the
files lack: models, sub-objects, materials, textures, animations, public and
particle bones, hidden or shown sub-objects, and the particle systems and FX
lists INI files name but none defines. Each finding is classed as one retail
also fails on (`retail`), one only the port's case-blind particle lookup
resolves (`case`), or a port bug (`port`). The release tests compare stock and
ShockWave (`OXIDE_HOUR_SHOCKWAVE`) with the known lists in
`crates/viewer/src/asset_sweep/`. With `SELECT_CLIENT=1` both sides
put the local player's recorded selections on screen (retail through a
`selectObject` cave, the viewer through `play --replay-selects`), so the
control bars of a selected unit, structure or group can be compared.
LAN changes are checked with
`tools/lan_soak_matrix.sh`, which
plays 2-8 peer games over simulated LAN, VPN and lossy links with kills,
rejoins and hiccups and must report no desyncs.

Saves are checked by round trip: `tools/save_roundtrip.sh` runs a replay
once for its logic CRC on every frame, writing the logic to a file before
each chosen frame on the way. A second run saves and loads the logic back
into the same game before those frames, and for each frame a new process
loads its file into a freshly started game of that replay and carries on.
Every frame's CRC after a load must equal the uninterrupted run's, to the
replay's end. With `ORACLE=FILE` (retail's per-frame CRCs) the loads are
compared with retail instead, and `UNTIL=N` stops a replay that diverges
from retail at frame N. The 1.04 corpus, and every stock and ShockWave
crafted replay up to its first divergence from retail, round-trip cleanly.

## Fixing a replay divergence

When a replay stops matching retail:

1. Find the first mismatching frame with `tools/replay_progress.sh`, then the
   first differing object with the per-frame retail oracle
   (`tools/retail_per_frame_crc.sh`) and `tools/crc_trace_diff.py`.
2. Read the upstream symbol, then the retail disassembly
   (`target/zh-trace/game/or8-sym/generalszh.exe` with its PDB): several fixes
   came from compiled term order or x87 sequences that differ from the source.
3. Port the smallest change, record it in [the compatibility
   notes](COMPATIBILITY.md) when it departs from the source, and add a focused
   regression test.
4. Gate: `tools/ci_local.sh`, `tools/replay_progress.sh` (no regression) and
   `tools/skirmish_matrix.sh` (only the expected Hovercraft map error).

Unported modules still stop by name; when a replay reaches one, port it under
the same rules rather than skipping it.

## Watching a replay

`oxide-hour-viewer` plays a retail replay headless and draws it from above:
the shaded terrain, water in blue, and every live object in its player's
colour (structures as outlined squares, units as discs, aircraft over them,
projectiles as yellow dots, trees as small dark dots). It reads the
simulation only; frames go to `ffmpeg` as an H.264 video, or to PPM files.

```sh
export OXIDE_HOUR_INSTALL=".../Command & Conquer Generals - Zero Hour"
export OXIDE_HOUR_BASE_INSTALL="$OXIDE_HOUR_INSTALL/ZH_Generals"
export OXIDE_HOUR_REPLAY_CORPUS=.../GeneralsReplays-src/GeneralsZH/1.04
cargo run --release -p oxide-hour-viewer -- replay \
  "$OXIDE_HOUR_REPLAY_CORPUS/Replays/11-25-57_2v2_Kana_HardAI_Erbolat_Hulk.rep" \
  --out target/viewer/kana.mp4 --until 3000
```

Options: `--from`/`--until` (logic frames, inclusive), `--every N` (draw
every Nth frame, default 2, so the video plays at 15 fps for real time),
`--speed X` (playback speed), `--scale S` (pixels per map cell, default 3),
`--ppm-dir DIR` (PPM frames instead of a video). The run continues past CRC
mismatches, so a replay can be watched to its end even where the port has
diverged from retail. World `+x` is right and `+y` up, matching the map
preview. Write videos under `target/`, never into the game installation.

`oxide_hour_tools::replay::run_replay_observed` (used by the viewer) runs a
replay and shows a callback the object list, context and height map after
every frame; `ReplayOptions::continue_on_mismatch` keeps it going past the
first mismatch.

`oxide-hour-viewer watch REP [--from F] [--speed X] [--scale S]` plays the
same top-down view live in a window, and `oxide-hour-viewer watch3d REP
[--from F] [--speed X] [--height H]` plays it in 3D: the map's textured,
blended terrain and water (wgpu on Vulkan), every object its W3D model,
animated and in its player's colour (a box where none loads), with particle
effects and the shroud, under `W3DView`'s camera (`GameData.ini`'s
`CameraPitch` and `MaxCameraHeight`, a 50 degree field of view). Controls:
Space pause, `.` step while paused, `+`/`-` speed (0.25x to 16x), WASD or
arrows pan, the wheel zooms, Q/E turn (3D), Home resets the view, Esc quits.
Frames before `--from` run without drawing. `--screenshot-after F --screenshot
out.png` saves the picture at frame F and exits.

## Packaging

A whole profile also packs into one file, read in place of the installation
with the same results: `oxide-hour-tools pack <game dir> <out.idpk> [base game
dir]` (honouring the mod settings above) writes it, `pack-check` compares it
with the directories byte for byte, and `OXIDE_HOUR_PACK=<file>` (or
`OXIDE_HOUR_PROFILE=pack:<file>`) mounts it. `embed-pack <program> <pack>
<out>` appends a pack to a program; with no other setting the program then
runs from `<program>.idpk` beside it, else from the pack inside it. The format
is described in `crates/formats/src/vfs/pack.rs`. A pack holds the game's
assets: keep it out of version control like the installation; its archives are
named below their roots, so it holds no path of the machine that made it.
`tools/package.sh` does all of this in one go: the release viewer for Linux
and Windows, the pack of the installation plus `assets/shockwave`, and
`target/dist/iron-dunes-<version>-linux` and `-windows.exe`, each the viewer
with the pack appended, plus `SHA256SUMS`. (`iron-dunes-linux` and
`iron-dunes.exe` link to the newest pair.) The version is the workspace
version and the commit, and the programs print it for `--version`. The builds
are reproducible. `--no-pack` builds the asset-free programs that may be
shared: with no `OXIDE_HOUR_INSTALL` they find an owned installation in the
Steam libraries, on Windows the retail registry key, or the retail installer's
default folder (also in Wine and Lutris prefixes on Linux), and when they find
none the window says where they looked (`OXIDE_HOUR_NO_DISCOVERY=1` turns this
off). `play` warns on the console when the stock game's data is not 1.04's
(its INI CRC checkpoints). See [RELEASING.md](../RELEASING.md). A pack of a
mod also holds the stock game as a second view (sharing every payload, so it
costs only the archives the mod replaces;
`OXIDE_HOUR_PROFILE=packstock:<file>` mounts it). Packs written before the
stock view existed are rebuilt to offer it.

[RELEASING.md](../RELEASING.md) lists the steps and checks for a release.
