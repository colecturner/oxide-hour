# Iron Dunes — Rust engine port research

An unofficial, modified Rust port project targeting the behavior of Command &
Conquer: Generals — Zero Hour 1.04. **This is a tested starting point, not a
playable game.** Iron Dunes is a provisional project name. EA has not endorsed
or supported this project.

The first priority is original gameplay, content interpretation, timing, and
determinism. EA's `GeneralsMD` source is the baseline; TheSuperHackers' modernized
code supplies a second reference and useful testing approaches. Community
changes must be reviewed individually before adoption. No game assets are
included. The eventual engine will load assets from a user's own installation.

## What works today

- Pure Rust six-word random generator and retail integer range mapping.
- Independent logic, client, and audio streams.
- 2,656 output/state transitions checked against C++ functions extracted from
  **both** pinned upstream sources, including overflow and unusual bounds.
- Read-only BIG archive reader (`BIGF`), tested against synthetic malformed
  archives and successfully listing all 36 archives of a Steam 1.04 install.
- Read-only virtual file resolution following EA's original rules: archive
  load order, case-insensitive paths with `\` or `/`, first archive wins,
  loose files override archives, and the original path walk's quirks.
- INI line reading and the INI CRC multiplayer uses to compare game data,
  checked against both upstream C++ readers and matching two retail Zero Hour
  CRC checkpoints on a Steam 1.04 install.
- RefPack decompression for compressed maps, checked against EA's and the
  community's C++ decoders and against all 166 RefPack maps of a Steam 1.04
  install.
- INI block parsing with the original field tables, defaults, error rules
  and name key allocation, with tokens and number scanning checked against
  both upstream C++ tokenizers:
  - every block type before the Object directory (`Science`, `Multiplayer`,
    `Terrain`, `Roads`, `Rank`, `PlayerTemplate`, `FXList`, `Weapon`,
    `ObjectCreationList`, `Locomotor`, `SpecialPower`, `DamageFX` and
    `Armor`), parsing the stock files of a Steam 1.04 install;
  - `Object` and `ObjectReskin`: the template framework, the module add,
    remove, replace and inherit rules, and the registry of all 218 module
    types, of which 179 parse their data so far: every body, death, W3D
    draw, AI update, physics, upgrade, container, create, special power,
    dock, production exit and superweapon module, the plain crates, the
    most used updates and damage effects (`FlammableUpdate`,
    `TransitionDamageFX`, `ProductionUpdate`, `LifetimeUpdate`,
    `StealthDetectorUpdate`, `CommandButtonHuntUpdate`, `ToppleUpdate`,
    `SpawnBehavior`, `HordeUpdate`, `BoneFXUpdate` and more), plus those `Default\Object.ini` uses. 2,035 of the 2,103 stock object definitions
    parse completely; nearly all the rest wait on a module not yet ported.
- A small command-line diagnostic, reproducible fixtures, and a CI workflow.

No zlib decompression (one base-game map), the INI block types after the
Object directory, rendering, game loop, map loading, units, AI, audio,
networking, saves, or replay playback exists yet. Floating-point random mapping and RNG CRC
are deliberately pending. The current tests establish subsystem agreement with
source compiled on this host, not compatibility with the retail executable.

## Run

With a stable Rust toolchain installed:

```sh
cargo test --workspace
cargo test --workspace --release
cargo run -p iron-dunes-tools -- rng 42 10
cargo run -p iron-dunes-tools -- big-list path/to/INIZH.big
cargo run -p iron-dunes-tools -- vfs-find path/to/ZeroHour 'Data\INI\GameData.ini' path/to/Generals
cargo run -p iron-dunes-tools -- ini-crc path/to/ZeroHour path/to/Generals
cargo run -p iron-dunes-tools -- object-coverage path/to/ZeroHour path/to/Generals
```

To also check against your own installation (read-only):

```sh
IRON_DUNES_INSTALL=path/to/ZeroHour IRON_DUNES_BASE_INSTALL=path/to/Generals \
  cargo test -p iron-dunes-formats -p iron-dunes-data -- --nocapture
```

The Rust crates have no third-party dependencies. To independently regenerate
the fixtures, install Python 3 and a GCC/Clang-compatible C++ compiler, then run:

```sh
python3 tools/generate_rng_fixtures.py
python3 tools/generate_refpack_fixtures.py
python3 tools/generate_ini_fixtures.py
cargo test --workspace
```

The generators verify reference hashes, compile unmodified upstream function
bodies with a small standalone harness, and require both outputs to agree.
C++ is only a development-time oracle; it is not linked into the Rust runtime.
On Windows, use WSL or a compatible C++ toolchain for these generators.

## Project guide

- [Porting plan and acceptance criteria](docs/PORTING_PLAN.md)
- [Compatibility decisions and known gaps](docs/COMPATIBILITY.md)
- Exact upstream revisions and source hashes:
  [random generator](reference/sources.json), [archives](reference/archives.json),
  [compression](reference/compression.json), [INI reader](reference/ini.json),
  [name keys](reference/name_key.json) and [game data](reference/game_data.json)
- [Attribution and licensing](NOTICE.md) and [complete license](LICENSE.md)

Next milestone: the remaining 39 module types, starting with the most used
(`SpyVisionUpdate`, `ConvertToHijackedVehicleCrateCollide`,
`FireWeaponWhenDamagedBehavior`, `PilotFindVehicleUpdate`), until the whole Object directory
parses; then the INI block types after it, and map chunk loading on top of
RefPack. Build one verified subsystem at a time before joining them into a
headless simulation and then a graphical client.
