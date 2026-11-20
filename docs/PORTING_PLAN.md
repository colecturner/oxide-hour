# Porting plan

## Scope and approach

A complete faithful port is a substantial, multi-stage engine project. Translate
subsystems with measurable contracts; do not attempt a mechanical whole-tree
conversion. Preserve data-driven behavior and original content formats. Use
Rust ownership and explicit handles internally while preserving observable
ordering and state. Keep the runtime entirely Rust; temporary C++ test oracles
remain development tools.

Start with a headless core usable on the current Linux machine. Validate stock
behavior against a controlled Windows retail installation as fixtures become
available. The final supported platforms and graphics/audio backends remain
open decisions. Avoid committing to an ECS or renderer before inspecting the
original object model and W3D rendering requirements.

## Source map

Paths below are relative to EA's `GeneralsMD/Code/` unless stated otherwise.
This is an initial navigation guide, not an exhaustive audit.

| Area | Source entry points | Porting concern |
| --- | --- | --- |
| Randomness | `GameEngine/Source/Common/RandomValue.cpp` | State and exact arithmetic; integer mapping, provisional float mapping |
| Main engine | `GameEngine/Source/Common/GameEngine.cpp` | Subsystem initialization and lifecycle |
| Archives | `GameEngine/Source/Common/System/ArchiveFile.cpp`, `ArchiveFileSystem.cpp` | BIG indexes, precedence, path handling; follow device-specific readers too |
| Configuration | `GameEngine/Source/Common/INI/INI.cpp` | Original grammar, dispatch, defaults and override rules |
| Simulation | `GameEngine/Source/GameLogic/System/GameLogic.cpp` | Frame loop, objects, update order |
| Navigation | `GameEngine/Source/GameLogic/AI/AIPathfind.cpp` | Deterministic path and tie-breaking behavior |
| Terrain | `GameEngine/Source/GameLogic/Map/TerrainLogic.cpp` | Height, terrain queries and map integration |
| Checksums | `GameEngine/Source/Common/crc.cpp`, `Common/System/XferCRC.cpp` | Exact algorithm and serialized state |
| Presentation | `GameEngineDevice/Source/W3DDevice/`, `GameEngine/Source/GameClient/` | Models, terrain, animation, particles, UI |
| Network | `GameEngine/Include/GameNetwork/` and corresponding sources | Commands, frame buffering, transport and protocol |

The community tree consolidates much shared code under `Core/`. Particularly
useful references are `Core/GameEngine/Source/Common/ReplaySimulation.cpp`,
`TESTING.md`, and its `GeneralsReplays` submodule. Its test documentation warns
that retail-compatible replay testing requires the appropriate VC6 optimized
build and debug option settings. A generic modern host build is not automatically
a retail oracle.

## Milestones and completion gates

| Stage | Deliverable | Required evidence |
| --- | --- | --- |
| 0 — done | Provenance, compatibility policy, integer RNG, oracle harness | Both pinned C++ sources and Rust agree on committed fixtures |
| 1 — done | BIG archive reader, virtual file resolution, RefPack, INI reader and INI CRC, INI block parsing of every CRC-tracked file and most client files (done); `ParticleSystem`, `CommandMap`, `ControlBarScheme`, `InGameUI`, `WebpageURL`; zlib if needed | List/read files from owned installation; synthetic malformed-input tests; original override behavior fixtures |
| 2 — done | Map chunks and terrain data; W3D models, textures, camera and rendering (the viewer draws terrain, water, models, particles, shroud and the HUD) | Load an unmodified stock map and show its terrain and a unit; compare captures |
| 3 — done | Headless 30 Hz simulation with stable IDs, commands and snapshot diagnostics: new game players, teams, map object placement, object creation and the frame loop; retail CRC parity continues under the current milestone | Repeated command streams produce identical state; subsystems match reference traces |
| 4 — largely done | Movement, pathfinding, combat, economy, construction, upgrades and powers (skirmishes of up to eight players run to victory; every 1.04 corpus replay matches retail to its end) | One complete faction can finish a skirmish with reference scenario outcomes |
| 5 — in progress | All factions, scripts, AI, campaigns, General's Challenge, UI and audio/video (all factions and the skirmish AI are in; campaign and General's Challenge missions play; the UI and effects are being checked against retail screenshots) | Scenario matrix and visual/event comparisons cover the original game modes |
| 6 — in progress | Saves, replays, LAN/network behavior and original mod formats (replays done; saves load and save in retail's layout; LAN stages 1-8 done: the mesh opt-in, the ack bitmap not pursued, drawing at the display rate, stage 7 (the mesh) opt-in; the ShockWave mod plays) | Corpus round trips and deterministic replay checks; stock peer interoperability tested separately |
| 7 — done (1.0.0) | Packaging, performance and platform support (single-file Linux and Windows packages from `tools/package.sh`, versioned and reproducible; asset-free `--no-pack` programs find an owned install; the bare program plays, a missing install is explained and a crash writes a report; the Windows package passes its checks under Wine) | Owned-install discovery, no bundled proprietary assets, reproducible builds and regression suite |

Stages may overlap, but a visible demo is not evidence of simulation parity.
The work is going headless first: Stage 3 comes before the rendering half
of Stage 2, and client-only INI blocks are ported when the client needs
them.
Map editor and other authoring tools should be tracked as additional deliverables
if full toolchain replacement becomes part of the intended scope.

## Current state: 1.0.0 released, cleanup next

Oxide Hour 1.0.0 is released (tag `v1.0.0`, commit 29708ccd; see
[RELEASE_NOTES.md](RELEASE_NOTES.md)). It plays skirmish, campaign, General's
Challenge and LAN games of up to eight players, stock and ShockWave, from an
owned Zero Hour 1.04 installation.

The evidence that the logic matches retail:

- **The 1.04 corpus.** All ten replays in
  `reference/checkouts/GeneralsReplays-src/GeneralsZH/1.04` reproduce every
  recorded `MSG_LOGIC_CRC` to their end (Golden: 1,766 checks over 178,497
  frames). `tools/replay_progress.sh` checks them.
- **Crafted replays.** The port's bot writes replays aimed at what the corpus
  does not reach (every general, air, superweapons, garrisons, crates, 6- and
  8-player games). The retail oracle keeps every frame's CRC for each one. All
  107 stock and 94 ShockWave crafted replays match retail to their end.
- **Missions.** Retail records no single-player game, so
  `oxide-hour-tools mission-crcs` and `tools/mission_oracle.sh` start each map
  with no input on both sides and compare every frame. All 45 stock and 7
  ShockWave mission maps match on Easy, Normal and Hard, to the mission's end
  or a frame limit (30,000 or 60,000). All 16 ShockWave mission maps also match
  at the default difficulty for at least their first 3,000 frames.
- **Skirmish matrix.** `tools/skirmish_matrix.sh` runs 62 skirmish setups to
  their end with no stop (one known Hovercraft map error).
- **LAN.** `tools/lan_soak_matrix.sh` and `oxide-hour-tools lan-soak` run 2-8
  peer games over simulated LAN, VPN and lossy links, with kills, rejoins and
  freezes, and must stay free of desyncs. Mixed games with the retail
  executable agree on every CRC (`tools/lan_retail_mixed.sh`).
- **Client.** Simulation CRCs cannot see drawing bugs, so the client has its
  own checks: `oxide-hour-viewer context-test`, scripted shell and game runs
  that take screenshots, and `tools/compare_retail.sh`, which scores the
  port's frame against retail's by SSIM (most scenes 0.90-0.99).

The LAN track kept the lockstep command stream and CRCs unchanged but
replaced the timing for games where every player runs Oxide Hour (the
Enhanced profile): fast disconnect handling and rejoin, run-ahead from
measured round trips, a pacer that slows only the peer that is ahead, an
opt-in mesh, and drawing at the display's rate. A game with a retail player
uses retail's profile. [compatibility/network.md](compatibility/network.md)
has the details.

### Next

1. **Cleanup (in progress).** Make the folders, repository, docs and code easy
   to read: split the largest files, add module docs, remove dead code. Every
   change keeps every logic CRC identical (gate plus crafted sweep).
2. **Bugs from players.** Fix what friends report from real games, with the
   known issues in the release notes first (busy 8-player games, NVIDIA tree
   shadows, heat haze, shoreline waves, missing effects).

Unported modules still stop by name, with a stop report. When a game reaches
one, port it under the same rules rather than skipping it.

The live work list and running agents are in the supervisor handoff
(`.handoff/HANDOFF.md`, ignored).

## Progress log

Each batch of changes adds an entry here: what it ported, the notes it added
and its gate results. Older entries, from the first BIG reader to the 1.0.0
release, are in [archive/progress-log.md](archive/progress-log.md).

Save fix and rename (c142-c143): a load resets each player's academy stats, as
retail's load starts a new game (note 535; the score screen's tips counted the
receiving game). The project is renamed Oxide Hour, version 1.1.0: crates
`oxide-hour-*`, settings `OXIDE_HOUR_*` (the old `IRON_DUNES_*` names still
work), settings folder `oxide-hour` (an `iron-dunes` folder is copied on first
start). Save chunk names and the LAN build identity prefix keep the old name.
Gate: 3,571 release tests pass (3,553 debug), and with the install 3,247 logic,
tools, net and viewer tests pass; the 10 corpus replays are unchanged, the
matrix has 62 runs without a stop plus the known Hovercraft map error, and the
crafted sweep (200 replays) is identical to the baseline.

Cleanup (c140-c141): the docs became guides (compatibility notes split into
topic files under `compatibility/` with a number index, this plan's old log
moved to the archive, a short README with `PLAYING.md` and `DEVELOPING.md`). The
largest source files became directories of documented submodules, moved without
edits: logic `pathfind/search`, `contain`, `ai/moving`; net `connection_manager`
and `lan/api` (with a crate doc of the network layers); viewer `play`,
`render3d`, `effects`, `setup`, `lan_shell`, `controlbar`, `watch3d`, `models`
(with a crate map). The logic integration tests went from 437 binaries to 14
topic binaries (rebuild after a logic change 228 s to 47 s, 3.4 GB to 0.2 GB),
and `tests/object.rs` became ten topic modules. Eight unused net helpers were
removed. Gate: 3,567 release tests pass (3,549 debug), the 10 corpus replays are
unchanged, the matrix has 62 runs without a stop plus the known Hovercraft map
error. The crafted sweep (200 replays) is identical to the baseline.

1.0.0 final candidate (c139; LAN15 and AUDIT1, notes 533-534): the LAN disconnect
handling is checked against retail's `DisconnectManager` (screen after 5 s stuck,
a dead peer removed 60 s later, a vote at once) with two new tests, and `lan-soak`
takes `--map` and reports how long the disconnect screen was up. The audit of
"not ported" stops found none reachable in a normal skirmish or LAN game (every
template placed, every special power fired, every multiplayer map script
action); a stop that does happen now writes `crashes/stop-*.txt` and shows a red
"THE GAME HAS STOPPED" banner (Esc closes). Release notes and TESTING.md say so.
Gate: 3,567 release tests pass (3,549 debug), the 10 corpus replays are unchanged,
the matrix has 62 runs without a stop plus the known Hovercraft map error. The
crafted sweep (200 replays) is identical to the baseline.

## Dependency replacement inventory

EA's README identifies missing historical SDKs, including DirectX, Miles, Bink,
GameSpy, and legacy compression/tooling dependencies. A Rust engine needs an
explicit replacement or compatible implementation for each runtime service.
Renderer, audio output, video decoding, compression, and network services need
separate compatibility evaluation. Historical editor/exporter SDKs should not
block the first runtime milestone. Do not assume the source repositories alone
constitute a runnable or redistributable complete game.

## Working method

For each subsystem, record the exact upstream symbols, inspect community changes,
create reference traces, port the smallest coherent interface, and compare
output and state. Record unresolved differences rather than weakening expected
results. Add new crates when a real boundary emerges: formats, simulation,
rendering, platform services, and the game executable. Currently the
`engine-core`, `formats`, `game-data`, `map`, `logic`, `net`, `port-tools`
and `viewer` crates exist.
