# Iron Dunes

An unofficial Rust port of the engine for Command & Conquer: Generals — Zero
Hour 1.04, aiming to reproduce the original game's behaviour exactly: the same
rules, timing and determinism.

**Status: work in progress.** Parity with retail is still being completed.
What plays now: a skirmish against the computer player, LAN games, the
single-player campaign and General's Challenge missions, and the ShockWave
data mod. The viewer has the game's shell (main menu, skirmish setup, options
and a mod button, the load list, the replay list and the scrolling credits)
and saves and loads games in retail's save-game layout. LOAD > LOAD REPLAY
lists the replays in the `Replays` folder beside `Options.ini` (where LAN
games record) and plays one back as retail does, seen by its observer;
each row shows the time and date as the community 1.04 build does, and
its delete and copy ask in retail's `MessageBox.wnd`. In a game, a
garrisoned building's or transport's control bar lists its occupants, its
empty slots showing the side's marker as retail's do, and cameos carry
their veterancy chevrons. ShockWave's HUD, its Classic Cameos and its
options screen match retail's.
Replays can be watched from above or in 3D over the map's textured terrain,
with objects drawn as animated W3D models, particle effects, shroud and the
game's audio. Iron Dunes is a provisional name; the project is not endorsed or
supported by EA.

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
  every campaign and General's Challenge mission (the 15 campaign and 9
  General's Challenge maps, each challenge with each of its generals, stock
  and ShockWave) runs with no player input to its scripted defeat or to
  60,000 frames with no stop, and every script action and condition those
  maps use is ported; a four-player free-for-all on Golden Oasis, Fallen
  Empire and Homeland Alliance runs 9,000 frames with no stop.
  Many object modules are still unported and stop with an explicit
  "not ported" error rather than guessing.
- **Client:** `iron-dunes-viewer` watches replays in 2D and 3D (W3D models,
  particles, shroud and audio), plays skirmishes and campaign missions, and
  draws the shell menus. Started with no arguments it plays the game, and it
  writes a crash report if it panics; [docs/TESTING.md](docs/TESTING.md) is
  the playtester checklist and [docs/RELEASE_NOTES.md](docs/RELEASE_NOTES.md)
  says what 1.0.0 contains and its known issues.
- **Networking:** the `iron-dunes-net` crate ports retail's LAN stack, with
  lockstep and CRC checks.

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
build so `-replay <map>` starts a single-player game, and
`iron-dunes-tools mission-crcs <map> <frames>` does the same in the port;
`tools/craft_compare.py` finds the first frame that differs. Of the 16
ShockWave mission maps, all 16 match: the challenge maps and Training01 to
retail's end, the campaign maps through 3,000 frames and MD_USA01 through
10,000. On Normal, all 45
stock mission maps in MapsZH.big and 7 ShockWave maps (52 missions in all)
match to the mission's end or to frame 60,000; on Hard and Easy all 45 stock
maps and all 7 ShockWave maps match to the mission's end or to frame 30,000. The mission check can now start them at any difficulty or as a General's
Challenge.

Simulation CRCs cannot see drawing bugs, so the client is also compared with
retail picture by picture: `tools/compare_retail.sh` renders the same replay
frame and camera in the retail oracle and in the viewer, on a private headless
display (`tools/headless_display.sh`, which needs gamescope), and scores each
pair by SSIM. With `PARTICLES=1` the retail run also logs retail's live
particle count every hundred frames, which the viewer (watch3d or play)
prints for the same replay with `IRON_DUNES_PARTICLE_COUNTS=1`; with `2` on
both sides each priority's count is logged every frame, and on the frames
listed in `PDUMP` (retail) or `IRON_DUNES_PARTICLE_DUMP` (viewer) every
particle system's share, by template. `iron-dunes-viewer asset-sweep [OUT]`
walks every object template's draw modules through every condition and
transition state and lists, tab separated, what the drawing names but the
files lack: models, sub-objects, materials, textures, animations, public and
particle bones, hidden or shown sub-objects, and the particle systems and FX
lists INI files name but none defines. Each finding is classed as one retail
also fails on (`retail`), one only the port's case-blind particle lookup
resolves (`case`), or a port bug (`port`). The release tests compare stock and
ShockWave (`IRON_DUNES_SHOCKWAVE`) with the known lists in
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

`tools/gates.sh TAG` runs the full pre-push gate: `tools/ci_local.sh`,
`tools/replay_progress.sh` and `tools/skirmish_matrix.sh` at once, with the
results in `target/gates/`. The replay and matrix runs need
`IRON_DUNES_INSTALL`, `IRON_DUNES_BASE_INSTALL` and `IRON_DUNES_REPLAY_CORPUS`,
set in the environment or in a local env file (`IRON_DUNES_ENV`, default
`target/tmp/env.sh`).

To also run the tests that read your own installation (read-only):

```sh
IRON_DUNES_INSTALL=path/to/ZeroHour IRON_DUNES_BASE_INSTALL=path/to/Generals \
  cargo test --workspace -- --nocapture
```

A crafted replay is compared with its retail oracle by printing the port's
logic CRCs (`IRON_DUNES_REPLAY_PRINT_CRCS=1`) and passing them to
`tools/craft_compare.py`. `IRON_DUNES_REPLAY_CRC_EVERY_FRAME=1` computes the
CRC on every frame and finds the exact first divergence. For sweeps,
`IRON_DUNES_REPLAY_CRC_STRIDE=N` samples less often. It computes the CRC every
gcd(N, interval) frames, where interval is the replay's own CRC interval, so
the recorded checks still run. Use a divisor of 100, such as 25, for the
crafted replays. The compare
then names the first sample that differs and the last one that matched.

A small diagnostic tool is included; run it with no arguments for usage:

```sh
cargo run -p iron-dunes-tools
```

A divergence hunt late in a long replay need not replay the whole game each
time. Save a checkpoint once, then rerun only the window from it with the
usual `--crc-dump`, `--until`, `IRON_DUNES_REPLAY_*` and trace options:

```sh
iron-dunes-tools replay game.rep --save-at 70000:target/tmp/game-70000.sav
iron-dunes-tools replay game.rep --resume-from target/tmp/game-70000.sav \
  --crc-dump target/tmp/dump --until 70720
```

A checkpoint is the logic snapshot, loaded into a freshly started game of
the same replay. Trust it only for a replay that `tools/save_roundtrip.sh`
round-trips cleanly at nearby frames.

Regenerating the reference fixtures (`tools/generate_*.py`) needs Python 3
and a C++ compiler; C++ is used only at development time and is not linked
into the port.

### Building for Windows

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
. tools/windows/wine_env.sh        # maps IRON_DUNES_INSTALL to wine's Z: drive
wine "$WIN_RELEASE/iron-dunes-viewer.exe" play
```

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
and water (wgpu on Vulkan), every object its W3D model, animated and in its player's colour (a box where none loads), with particle effects and the shroud, under
`W3DView`'s camera (`GameData.ini`'s `CameraPitch` and `MaxCameraHeight`, a
50 degree field of view). Controls: Space pause, `.` step while paused, `+`/`-`
speed (0.25x to 16x), WASD or arrows pan, the wheel zooms, Q/E turn (3D), Home
resets the view, Esc quits. Frames before `--from` run without drawing.
`--screenshot-after F --screenshot out.png` saves the picture at frame F and
exits.

## Playing a skirmish

`iron-dunes-viewer play` starts a live 1v1 skirmish in 3D: you are player 1
against one computer player on a stock map, with the same environment
variables as above. `play --list-maps` prints every stock map and marks the
recommended 1v1 ones.
The program run with no command at all (a double-click in a file manager or
Explorer) is `play`. A crash writes a report to `crashes/` in the
configuration directory and prints its path; [docs/TESTING.md](docs/TESTING.md)
is the checklist for playtesters.
`play` with no arguments opens a setup screen first, where the map, the
sides and the difficulty are chosen. It starts from retail's skirmish
defaults (Random armies, an Easy computer, the other slots open and the
first multiplayer map) unless `--map`, `--faction`, `--ai-faction`,
`--difficulty` or `--opponents` is given.

```sh
cargo run --release -p iron-dunes-viewer -- play --map "Tournament Desert" \
  --faction FactionChina --difficulty normal
```

Options: `--map` (any part of a map name; the default is Tournament
Desert), `--faction` and `--ai-faction` (`FactionAmerica`, the default,
`FactionChina`, `FactionGLA` or one of the generals' factions),
`--difficulty easy|normal|hard` (default hard), `--seed N` and `--speed X`.
`--no-audio`, `--no-music` and `--audio-wav FILE` control sound.
`--record FILE.mp4` pipes the window's frames to `ffmpeg`, one per logic
frame; `--record-frames a-b,c-d` keeps only those ranges of logic
frames. The game stops at VICTORY or DEFEAT.

`play --campaign <USA|GLA|China|CHALLENGE_n>[:<mission>]` plays a
single-player mission of `Campaign.ini` (the first, or the 0-based
`<mission>`) with its map's scripts. A General's Challenge campaign
(`CHALLENGE_0`...) plays as `--general <n>` (0-based in `ChallengeMode.ini`,
default the campaign's own general). The score screen's continue starts the
next mission, or retries a lost one.

The game starts fullscreen (borderless, over the taskbar), as retail does;
Alt+Enter switches between fullscreen and a window and the game remembers
the choice. Start it with `-win` (retail's flag, or `--windowed`) for a
window.

Controls follow retail's `CommandMap.ini`. A left click selects a unit or
building (Shift adds, a double click selects every unit of that type on
screen, Ctrl+A selects all your units) and a drag box-selects. A right click
gives the context command: move, attack, enter, dock, repair, get repaired,
resume construction, capture and so on. Ctrl forces an attack and Alt adds
waypoints. A then a left click attack-moves and S stops. E selects the units
matching the selection (on screen, else across the map), X all your combat
units, H looks at your command centre, Ctrl+H selects your hero, and
Ctrl+Left or Right picks the previous or next unit (Up or Down, a worker).
Ctrl and a digit make a team of the selection, the digit selects it, Shift
and the digit adds it and Alt and the digit looks at it; Ctrl+F1 to F8
bookmark the camera and F1 to F8 return to it. A command bar button's
underlined letter presses it when released. The arrows, or the mouse at the
window's border, pan; keypad 4 and 6 turn (Q and E no longer do), keypad 8
and 2 and the wheel zoom, keypad 5 or Home resets the camera, Space jumps to
the last alert, P or Pause pauses and Esc quits. Holding the cursor on a
button shows its name, cost, build time, description and missing
prerequisites.

The radar at the bottom left shows the map and the objects (only yours
without a radar building): a left click moves the camera and a right click
orders the selection there. The command bar shows the selection's buttons. A
structure button places the building (press to anchor, drag or wheel to turn,
release to build, right click cancels); unit and upgrade buttons queue at the
factory, and a right click on a queued item cancels it. A button that needs
a target, such as guard, attack move, a rally point or a special power, waits
for a left click on one, and the cursor names what a right click would do.

Sound (weapon fire, deaths, unit responses, EVA voices and the game's music
playlist) is mixed by the viewer and played through `pw-cat` or `pacat`,
whichever is installed; without either, nothing is heard. The sounds of a
replay can be mixed and played the same way with `watch3d --audio` and
`audio-render`. With `IRON_DUNES_AUDIO_EVENTS` set, `audio-render` prints
each sound it asks for (`AU frame event owner at X Y`) to stderr. That
output can be compared with a retail build hooked at `addAudioEvent`.
The logic's own `addAudioEvent` sites reach the client as client-only events
that make no random draws, so CRCs are unchanged. Against retail's
`addAudioEvent` log, 1.04 replay 18-13-02 (frames 9800-10400) matches for
turret loops, impacts, debris, garrisons, veterancy, powers, battle plans,
jets, placement and the Spectre, and ShockWave a7 (frames 3000-14900) is
within 20 requests in total over frames 3000-14983 (defector ticks, detector
pings, stealth, ejecting pilots, parachutes, production voices, special
abilities, promotions, helicopter crashes and disable and radar feedback).
The retail oracle runs `-headless`, so its listener stays at the world
origin; `audio-render --headless` hears from there to compare, and the
default listener is retail's replay start camera. The client also topples
trees under crushers, plays a bunker buster's CrashThroughBunkerFX, and
draws rally and waypoint nodes with retail's SCMNode and RallyPointMarker
models.

The logic runs at retail's 30 frames a second while the window redraws at
the display's refresh rate, and between logic frames every model's bones
are blended from the previous frame's pose to the newest (rotation by
quaternion, objects that teleport or just appeared snap), so units, turrets
and animations move smoothly at 60 or 144 Hz. The picture is at most one
logic frame behind the newest; orders reach the logic as before, and the
simulation, its CRCs and the LAN lockstep never see the blend. When the
next frame is late (a LAN stall, a pause) the picture holds the newest
pose. `--no-interpolate` (or `IRON_DUNES_INTERPOLATE=0`) draws each logic
frame's exact pose as retail does; scripted and screenshot runs draw exact
poses unless `IRON_DUNES_INTERPOLATE=1`.

Save and load: the quit menu's Save and Load, and the main menu's LOAD >
Load Game list (`SaveLoad.wnd`, load only), use retail's save-game block
layout (the `GameLogic`, `Players`, `TeamFactory`, `ScriptEngine`,
`SidesList` and partition blocks, with the port's own state in extra
blocks). A loaded game continues with the same frame CRCs as the game it was
saved from; the same snapshot is what a desynced LAN peer is resynchronised
from.

## Playing ShockWave

Iron Dunes can run the ShockWave 1.2 data mod for Zero Hour 1.04, read in
place: it never copies, renames or writes anything in either installation.
You need your own installed copy of ShockWave 1.2, which is not included.
Point the viewer at its directory:

```sh
iron-dunes-viewer --mod-dir PATH/TO/ShockWave play
```

A directory holding `Shockwave_Lnchr.dat` is recognised as ShockWave, and
`--profile shockwave+classic` adds the Classic Cameos archives. Every viewer
mode and tool takes the same options (or `IRON_DUNES_MOD_DIR` and
`IRON_DUNES_PROFILE`); without them the stock game loads exactly as before.

`IRON_DUNES_MOD_DIR=.../ShockWave` (or `--mod-dir`) lays the mod's
`.big`/`.gib` archives over the game in retail load order.
`IRON_DUNES_PROFILE` (`--profile`) picks `stock`, `mod`, `shockwave` or
`shockwave+classic`.

Where ShockWave is at hand (`IRON_DUNES_MOD_DIR` on a ShockWave directory next
to `IRON_DUNES_INSTALL`, or a pack with both views) the main menu's Options
screen shows a `Mod: Stock` or `Mod: ShockWave` button (the keyboard options
slot); clicking it flips the pick, and accepting the options saves it as
`Mod = ...` in `IronDunes.ini` beside `Options.ini` and restarts the viewer
with it (Back drops the pick). `play` applies the saved choice at startup unless
`--profile`, `--mod-dir`, `IRON_DUNES_PROFILE` or `IRON_DUNES_PACK` name a
profile.

## LAN play

The `iron-dunes-net` crate ports retail's LAN stack (the 0xFADE-obfuscated UDP
packets, the lobby, lockstep with run-ahead and the logic CRC exchange) and
the viewer's Multiplayer, then Network, then LAN lobby menus drive it. Two
players on one network each run the viewer; the lobby listens on UDP 8086, so
allow it through the firewall. The host refuses an Iron Dunes joiner whose
build or INI checksum differs; a retail 1.04 joiner, whose checksums are
retail's own, is let in, as a retail host would. Mixed games with the retail
oracle are tested headless in both directions by `tools/lan_retail_mixed.sh`
(see [docs/TESTING.md](docs/TESTING.md) for a two-machine game with the
retail exe). A logic CRC mismatch shows "DESYNC DETECTED AT FRAME N"
on both peers. Under retail's profile the game keeps running, as in retail;
under the Enhanced profile the peers resynchronise: the game pauses behind a
"Resyncing..." banner while the host's logic snapshot is sent to the others
and loaded, then carries on, and recovery gives up only after three failures
in a row. When every player runs
Iron Dunes the game plays the Enhanced network profile; otherwise it plays
retail's. No flag is needed: each Iron Dunes viewer advertises what it
supports in spare bytes of its lobby messages, which retail never reads, the
host starts the game with what every player shares, and a player who
advertises nothing (a retail game) makes the whole game retail's. Two Iron
Dunes builds that differ cannot meet in a game, because the build checksum
the host compares covers the network code as well as the simulation. Enhanced keeps the game's commands and simulation identical and
changes network timing and recovery: it sets the run-ahead from measured round trips rather than the worst latency
(on a LAN of two a command takes about 130 ms instead of 230 ms, and about
165-200 ms with three or four players and 300 ms with eight), can send each command straight to every other player instead of through
the packet router (an opt-in mesh for three or four players, `lan-soak
--mesh`: over a VPN about 400 ms instead of 500 ms, but more stalls on a
lossy link, so it is off by default), slows only the peer
that is ahead, starts the game faster, shows the
disconnect screen sooner, lets a player whose viewer died rejoin (the rejoiner loads a
surviving peer's snapshot, checked by CRC with a fallback to replaying the
game, and the others wait about 3 s; the survivors agree the rejoin point, snapshots are sent compressed (4-7 MB going as 0.3-0.55 MB), and rejoin stalls in long games fell from 20-113 s to about 6-9 s on a VPN and 17-21 s on the lossy 256 kbit/s link; early-game rejoins on lossy links take 3.6-4.2 s (the snapshot downloads while the map loads, and the rejoiner re-simulates when that is sooner); a router-death rejoin desync is fixed (0 of 60 in the harness, from 12-34 of 60); survivors resend to a rejoined packet
router), does not report a false desync when
a player leaves or quits on a CRC frame, and has the packet router pass a
quit on, so a player the quitter cannot reach does not wait for it forever.
[Playing with a friend](#playing-with-a-friend) walks through a game on a
home network.

```sh
iron-dunes-viewer play --lan-name Alice            # one machine
iron-dunes-viewer play --lan-name Bob              # the other
```

`--lan-ip ADDR` picks the interface when it is not detected, and
`--lan-loopback` lets two viewers on one machine find each other, for
example `--lan-loopback --lan-ip 127.0.0.1 --lan-name A` and
`--lan-loopback --lan-ip 127.0.0.2 --lan-name B`. Without a display,
`iron-dunes-tools lan-selftest` runs two bot peers over loopback and checks
that their CRC histories match; it is also the `lan_two_peer` test.

## Playing with a friend

Two players on one home network, each on Linux or Windows, in any mix.

1. **Get the same build.** Both players need the same Iron Dunes build: the
   host refuses a joiner whose simulation source differs. Build it once and
   copy the executables to the other machine, or build the same commit on
   both.
   - Linux: `cargo build --release -p iron-dunes-viewer -p iron-dunes-tools`
     gives `target/release/iron-dunes-viewer` and `iron-dunes-tools`.
   - Windows: cross-build from Linux as in
     [Building for Windows](#building-for-windows) and copy
     `iron-dunes-viewer.exe` and `iron-dunes-tools.exe` from
     `target/windows/x86_64-pc-windows-gnu/release/`.
2. **Use the same game data.** Each player needs their own Zero Hour 1.04
   installation, with the same mod (or none) on both. The viewer reads it
   in place and never writes to it. Point `IRON_DUNES_INSTALL` at it and
   `IRON_DUNES_BASE_INSTALL` at the base Generals directory (`ZH_Generals`
   inside a combined install), as in [Watching a replay](#watching-a-replay):

   ```sh
   export IRON_DUNES_INSTALL=".../Command & Conquer Generals - Zero Hour"   # Linux
   export IRON_DUNES_BASE_INSTALL="$IRON_DUNES_INSTALL/ZH_Generals"
   ```

   ```bat
   rem Windows (cmd)
   set IRON_DUNES_INSTALL=C:\Games\Command and Conquer Generals Zero Hour
   set IRON_DUNES_BASE_INSTALL=%IRON_DUNES_INSTALL%\ZH_Generals
   ```

   A joiner the host refuses sees the reason in the lobby, for example
   "Build mismatch: the host runs a different Iron Dunes build (its
   simulation source differs). Play with the same build." or "Content
   mismatch: the host's game data differs from yours (INI files,
   multiplayer scripts or mod archives). Use the same install and mod."
3. **Open the firewall** on both machines for incoming UDP 8086 (the lobby)
   and UDP 8088 (the game).
   - Windows: the first time the viewer opens the lobby, Windows Defender
     Firewall may ask whether to allow it. Allow it on Private networks,
     and make sure the home network is set to Private. If it never asked,
     run this in an administrator prompt:
     `netsh advfirewall firewall add rule name="Iron Dunes LAN" dir=in action=allow protocol=UDP localport=8086,8088`
   - Linux with firewalld:
     `sudo firewall-cmd --add-port=8086/udp --add-port=8088/udp` (add
     `--permanent` to keep it). With ufw:
     `sudo ufw allow 8086/udp && sudo ufw allow 8088/udp`.
4. **Start the viewer** on both machines with `iron-dunes-viewer play`
   (`iron-dunes-viewer.exe play` on Windows), then choose Multiplayer and
   Network to open the LAN lobby. Type your name in the lobby's name box,
   or pass `--lan-name NAME`. If the lobby shows the wrong address (it
   prints "Your LAN address" when it opens), pass `--lan-ip A.B.C.D`.
5. **Host and join.** One player presses Host and picks the map, the
   starting cash, the superweapon limit and the other slots (open, closed or
   a computer, with faction, colour and team). The other selects the game in
   the list and joins. The joiner accepts, and the host presses Start.
6. **If you cannot see each other's games**, broadcasts are probably
   blocked: Wi-Fi client isolation, a guest network or the firewall. After
   10 s with nobody seen, the lobby lists the ports to open and how. Use
   Direct Connect (the lobby's Direct Connect button) instead: the host
   presses Host there, and the joiner types the host's address (shown as
   "Your LAN address" in the host's lobby, or under Local IP on the Direct
   Connect screen) and presses Join.
7. **Check the network** with `/doctor` typed into the lobby chat. Or, with
   the viewer closed, run `iron-dunes-tools lan-doctor` (`--listen 10`
   listens longer for the other player's lobby). It lists the machine's
   addresses, checks that UDP 8086 and 8088 are free and that broadcasts
   leave the machine, and prints the firewall command for this system.

The viewer remembers the name, the last Direct Connect addresses, your
faction and colour, and the host's map, cash, superweapon limit and computer
players in `Network.ini`, beside `Options.ini`. That is `~/.config/iron-dunes`
on Linux and `%APPDATA%\iron-dunes` on Windows; `IRON_DUNES_CONFIG_DIR`
overrides the location. Command-line flags win over saved values.

In the lobby, `/profile retail` makes this viewer offer only retail's
network profile (no rejoin), and `/profile enhanced` switches back. Both
are saved; `--lan-retail` forces retail for one run.

In a game, F11 shows a network panel near the top right: each player's ping,
the run-ahead and frame rate, stalls, resends and traffic. If your viewer
crashes, start it again within two minutes and press "Rejoin last game" in
the lobby (Enhanced profile only). Your viewer loads a surviving player's
snapshot of the game (checked by CRC; if the check fails it replays the
game from the start instead), and the other players wait about 3 s.

**Replays and desyncs.** Every LAN game is recorded in the `Replays`
directory under the same configuration directory: `LastReplay.rep`, plus a
`LAN_<date>_<time>_<map>.rep` copy that the next game does not overwrite.
The lobby names the file after each game. If the game desyncs ("DESYNC
DETECTED AT FRAME N"), each viewer also writes
`<same name>_desync_slot<N>.txt` beside the replay, and the lobby names that
file too. To report a desync, send both players' desync reports and both
replays (the `LAN_*.rep` copies, or `LastReplay.rep` before you play again),
and the output of:

```sh
iron-dunes-tools desync-diff host_desync_slot0.txt joiner_desync_slot1.txt
```

It names the first object and field whose state differs between the two
machines.

## Packaging

A whole profile also packs into one file, read in place of the
installation with the same results: `iron-dunes-tools pack <game dir>
<out.idpk> [base game dir]` (honouring the mod settings above) writes it,
`pack-check` compares it with the directories byte for byte, and
`IRON_DUNES_PACK=<file>` (or `IRON_DUNES_PROFILE=pack:<file>`) mounts it.
`embed-pack <program> <pack> <out>` appends a pack to a program; with no
other setting the program then runs from `<program>.idpk` beside it, else
from the pack inside it. The format is described in
`crates/formats/src/vfs/pack.rs`. A pack holds the game's assets: keep it
out of version control like the installation; its archives are named
below their roots, so it holds no path of the machine that made it.
`tools/package.sh` does all of this in one go: the release viewer for
Linux and Windows, the pack of the installation plus `assets/shockwave`,
and `target/dist/iron-dunes-<version>-linux` and `-windows.exe`, each the
viewer with the pack appended, plus `SHA256SUMS`. (`iron-dunes-linux` and
`iron-dunes.exe` link to the newest pair.) The version is the workspace
version and the commit, and the programs print it for `--version`. The
builds are reproducible. `--no-pack` builds the asset-free programs that may
be shared: with no `IRON_DUNES_INSTALL` they find an owned installation in
the Steam libraries, on Windows the retail registry key, or the retail
installer's default folder (also in Wine and Lutris prefixes on Linux),
and when they find none the window says where they looked
(`IRON_DUNES_NO_DISCOVERY=1` turns this off). `play` warns on the console
when the stock game's data is not 1.04's (its INI CRC checkpoints). See [RELEASING.md](RELEASING.md). A pack of a mod also holds the stock game
as a second view (sharing every payload, so it costs only the archives the mod
replaces; `IRON_DUNES_PROFILE=packstock:<file>` mounts it). Packs
written before the stock view existed are rebuilt to offer it.

## Layout

| Crate | Contents |
| --- | --- |
| `engine-core` | random number generator, name keys, dictionaries, fixed math |
| `formats` | archives, file system, compression, INI reader |
| `game-data` | parsed INI game data |
| `map` | map files and their contents |
| `net` | retail's LAN networking: packets, lobby, lockstep, CRC exchange |
| `logic` | the game simulation |
| `port-tools` | command-line diagnostics and the headless scenario runner |
| `viewer` | the client: replay viewing, the playable game, shell menus, audio |

## More

- [Release notes](docs/RELEASE_NOTES.md)
- [Porting plan](docs/PORTING_PLAN.md)
- [Compatibility decisions and known gaps](docs/COMPATIBILITY.md)
- [Notice and attribution](NOTICE.md) · [License (GPL v3 with EA's additional terms)](LICENSE.md)
