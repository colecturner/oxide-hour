# Oxide Hour

An unofficial Rust port of the engine for Command & Conquer: Generals — Zero
Hour 1.04. It aims to reproduce the original game exactly: the same rules,
the same timing and the same determinism, so its games stay in step with the
retail executable frame for frame.

Oxide Hour was called Iron Dunes up to 1.0.0. The project is not endorsed or
supported by EA. No game assets are included: Oxide Hour reads the data, read-only, from a
Zero Hour installation you own.

## Status: 1.0.0

Version 1.0.0 is released (tag `v1.0.0`). It plays:

- skirmish against the computer on the stock maps, up to eight players;
- LAN games of up to eight players, Linux and Windows in any mix;
- the single-player campaigns and General's Challenge;
- the ShockWave 1.2 data mod, from your own copy;
- saves and replays, in retail's formats.

The game logic matches retail: every replay of the 1.04 corpus, 107 crafted
stock replays and 94 ShockWave replays reproduce retail's logic CRC on every
frame to their end. [docs/RELEASE_NOTES.md](docs/RELEASE_NOTES.md) says what
1.0.0 contains and lists its known issues. The work now is cleanup and fixing
what players report ([docs/PORTING_PLAN.md](docs/PORTING_PLAN.md)).

## Playing

You need Zero Hour patched to 1.04 (the Steam release already is).

1. Get a build: a `-nopack` program from someone who has one (they hold no
   game files and may be passed on), or build it yourself (below).
2. Run it with no arguments. It finds the installation in the Steam
   libraries, the retail registry key or installer folder, or a Wine or
   Lutris prefix. If it does not, set `OXIDE_HOUR_INSTALL` to the folder that
   holds `INIZH.big`.
3. For LAN games, every player needs the same build (`--version` prints it)
   and UDP ports 8086 and 8088 open.

[docs/PLAYING.md](docs/PLAYING.md) covers the options, the controls,
ShockWave and LAN play step by step. [docs/TESTING.md](docs/TESTING.md) is
the checklist for playtesters and says what to report.

## Building

Requires a stable Rust toolchain. The simulation and format crates have no
third-party dependencies; the client uses `winit`, `softbuffer`, `wgpu` and,
on Windows, `cpal`.

```sh
cargo build --release -p oxide-hour-viewer   # target/release/oxide-hour-viewer
cargo test --workspace                       # the unit and integration tests
tools/ci_local.sh                            # the full local CI: fmt, Clippy, fixtures, tests
```

`tools/windows/build.sh` cross-builds the Windows programs from Linux, and
`tools/package.sh` builds the single-file release programs.
[docs/DEVELOPING.md](docs/DEVELOPING.md) explains both, the pre-push gate
(`tools/gates.sh`), the replay and retail comparison tools, and how to chase
a difference from retail. [RELEASING.md](RELEASING.md) is the release
procedure.

## Project layout

| Path | Contents |
| --- | --- |
| `crates/engine-core` | random number generator, name keys, dictionaries, x87-exact math |
| `crates/formats` | BIG archives, the virtual file system, RefPack, INI and chunk readers, packs |
| `crates/game-data` | the parsed INI game data: objects, modules, weapons, sciences and the rest |
| `crates/map` | map files: terrain, objects, waypoints, sides, teams and scripts |
| `crates/logic` | the game simulation: objects, modules, AI, pathfinding, scripts, saves |
| `crates/net` | retail's LAN networking (packets, lobby, lockstep, CRC exchange) and the Enhanced profile |
| `crates/port-tools` | `oxide-hour-tools`: replays, mission checks, LAN soaks, packs and diagnostics |
| `crates/viewer` | `oxide-hour-viewer`: the client, with rendering, audio, the shell menus and the playable game |
| `tools/` | gate, comparison, packaging and fixture scripts |
| `reference/` | the pinned upstream source files and fixture data the port is checked against |
| `docs/` | the documentation below |

## Documentation

- [Playing](docs/PLAYING.md): options, controls, ShockWave, LAN.
- [Playtesting](docs/TESTING.md): what to try and how to report it.
- [Release notes](docs/RELEASE_NOTES.md): what 1.0.0 contains, known issues.
- [Developing](docs/DEVELOPING.md): building, testing, the gate, the
  comparison tools.
- [Compatibility notes](docs/COMPATIBILITY.md): how the port matches retail,
  topic by topic, and every deliberate departure.
- [Porting plan](docs/PORTING_PLAN.md): milestones, current state and the
  progress log ([archive](docs/archive/progress-log.md)).
- [Releasing](RELEASING.md): the release steps and checks.
- [Notice and attribution](NOTICE.md) · [License (GPL v3 with EA's
  additional terms)](LICENSE.md)
