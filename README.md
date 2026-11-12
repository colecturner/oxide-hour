# Iron Dunes

An unofficial Rust port of the engine for Command & Conquer: Generals — Zero
Hour 1.04, aiming to reproduce the original game's behaviour exactly: the same
rules, timing and determinism.

**Status: work in progress, not yet playable.** Replays can be watched from
above or in 3D over the map's textured terrain (units are still boxes); there
is no model rendering, audio, input, networking or save/load yet. Iron Dunes is a provisional name; the project is
not endorsed or supported by EA.

No game assets are included. Iron Dunes reads data, read-only, from a Zero
Hour installation you own.

## What exists

- **File formats:** BIG archives, the game's virtual file system, RefPack
  compression, INI files and chunk-based map files.
- **Game data:** every INI block the game loads, including all 2,103 stock
  object definitions and their modules.
- **Maps:** terrain, objects, waypoints, players, teams and scripts for all
  170 stock maps.
- **Headless simulation (partial):**
  - creating objects, the frame loop, movement and pathfinding;
  - combat, the economy and production;
  - the script engine and the skirmish AI.

  A two-player skirmish on a stock map runs headless until one side wins;
  all 15 campaign and 9 General's Challenge maps run 9,000 frames with no
  stop, as does a four-player free-for-all on Golden Oasis, Fallen Empire
  and Homeland Alliance.
  Many object modules are still unported and stop with an explicit
  "not ported" error rather than guessing.

## How correctness is checked

EA's released `GeneralsMD` source is the reference. The community
modernization by TheSuperHackers is a second reference, and community
changes are adopted only after individual review. Tests compare the port
with C++ functions compiled from both pinned upstream sources. Optional
tests run against a real installation. Agreement with the retail
executable is measured against the logic CRCs recorded in a corpus of ten
1.04 replays: each currently matches retail for its first 2,000 to 5,000
frames (`tools/replay_progress.sh`).

## Build and test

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

To also run the tests that read your own installation (read-only):

```sh
IRON_DUNES_INSTALL=path/to/ZeroHour IRON_DUNES_BASE_INSTALL=path/to/Generals \
  cargo test --workspace -- --nocapture
```

A small diagnostic tool is included; run it with no arguments for usage:

```sh
cargo run -p iron-dunes-tools
```

Regenerating the reference fixtures (`tools/generate_*.py`) needs Python 3
and a C++ compiler; C++ is used only at development time and is not linked
into the port.

## Watching a replay

`iron-dunes-viewer` plays a retail replay headless and draws it from above:
the shaded terrain, water in blue, and every live object in its player's
colour (structures as outlined squares, units as discs, aircraft over them,
projectiles as yellow dots, trees as small dark dots). It reads the
simulation only; frames go to `ffmpeg` as an H.264 video, or to PPM files.

```sh
export IRON_DUNES_INSTALL=".../Command & Conquer Generals - Zero Hour"
export IRON_DUNES_BASE_INSTALL="$IRON_DUNES_INSTALL/ZH_Generals"
export IRON_DUNES_REPLAY_CORPUS=.../GeneralsReplays-src/GeneralsZH/1.04
cargo run --release -p iron-dunes-viewer -- replay \
  "$IRON_DUNES_REPLAY_CORPUS/Replays/11-25-57_2v2_Kana_HardAI_Erbolat_Hulk.rep" \
  --out target/viewer/kana.mp4 --until 3000
```

Options: `--from`/`--until` (logic frames, inclusive), `--every N` (draw
every Nth frame, default 2, so the video plays at 15 fps for real time),
`--speed X` (playback speed), `--scale S` (pixels per map cell, default 3),
`--ppm-dir DIR` (PPM frames instead of a video). The run continues past CRC
mismatches, so a replay can be watched to its end even where the port has
diverged from retail. World `+x` is right and `+y` up, matching the map
preview. Write videos under `target/`, never into the game installation.

`iron_dunes_tools::replay::run_replay_observed` (used by the viewer) runs a
replay and shows a callback the object list, context and height map after
every frame; `ReplayOptions::continue_on_mismatch` keeps it going past the
first mismatch.

`iron-dunes-viewer watch REP [--from F] [--speed X] [--scale S]` plays the same
top-down view live in a window, and `iron-dunes-viewer watch3d REP [--from F]
[--speed X] [--height H]` plays it in 3D: the map's textured, blended terrain
and water (wgpu on Vulkan), every object a box in its player's colour, under
`W3DView`'s camera (`GameData.ini`'s `CameraPitch` and `MaxCameraHeight`, a
50 degree field of view). Controls: Space pause, `.` step while paused, `+`/`-`
speed (0.25x to 16x), WASD or arrows pan, the wheel zooms, Q/E turn (3D), Home
resets the view, Esc quits. Frames before `--from` run without drawing.
`--screenshot-after F --screenshot out.png` saves the picture at frame F and
exits.

## Layout

| Crate | Contents |
| --- | --- |
| `engine-core` | random number generator, name keys, dictionaries, fixed math |
| `formats` | archives, file system, compression, INI reader |
| `game-data` | parsed INI game data |
| `map` | map files and their contents |
| `logic` | the game simulation |
| `port-tools` | command-line diagnostics and the headless scenario runner |

## More

- [Porting plan](docs/PORTING_PLAN.md)
- [Compatibility decisions and known gaps](docs/COMPATIBILITY.md)
- [Notice and attribution](NOTICE.md) · [License (GPL v3 with EA's additional terms)](LICENSE.md)
