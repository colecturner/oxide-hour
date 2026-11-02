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

- Pure Rust six-word random generator, with retail integer range mapping
  and provisional float mapping.
- Independent logic, client, and audio streams.
- 2,656 integer and 2,080 float output/state transitions checked against
  C++ functions extracted from **both** pinned upstream sources, including
  overflow and unusual bounds; the float ones also under the x87 FPU mode
  the game sets.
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
- The chunk file reader maps are stored in (`DataChunkInput`, with `Dict`),
  walking all 170 stock maps' top-level chunks.
- Map contents (`crates/map`): terrain (`HeightMapData`, `BlendTileData`,
  `GlobalLighting`), `WorldInfo`, map objects, polygon triggers, and `SidesList` with its players, build lists, teams and
  scripts (with the condition and action templates generated from both
  upstream trees), completing the logic pass over all 170 stock maps;
  then `TerrainLogic`'s map load: extent, height range, waypoints with
  their links, and the ground heights `newMap` snaps them to (with the
  original's float floor and rounding helpers).
- A new game's players and teams (`crates/logic`): `PlayerList::newGame`
  with each player's template, money, colors, handicap, AI kind and
  relationships, the local player, the observer every game adds, and the
  team factory's prototypes,
  singleton teams and default teams, set up on all 170 stock maps; then
  the terrain's bridges, measured from their W3D models, with the objects
  the terrain logic makes for them, and
  which map objects become bridges, trees, props and logic objects, with
  their teams, positions and angles; then the first part of making them
  (`ThingFactory::newObject`): build variations picked with the logic
  random stream, object IDs, team membership, helper and behavior module
  order, starting veterancy, update scheduling with the sleepy update
  heap, and the module constructors that draw logic random values (the
  AI module with its turrets, locomotors and idle state, and ten more)
  and every constructor's wake frame, then the upgrades granted as the
  objects are made and built, the veterancy they start with, their
  bodies' health, their map properties, the payloads overlords are
  made with and the mines minefields place (with the terrain's water and
  cliff queries), for all 91,668 objects of the stock maps.
- The first part of the frame loop: the sleepy update modules called in
  heap order with the disabled filter, rescheduled in their phases, and
  the first two module updates, and the partition manager's cells: the
  cells each object covers, the sight, shroud, threat and value it
  spreads from them, and the collisions of objects sharing them; and
  the pathfinder's ground cells, classified from the terrain and the
  structures placed, which pick each AI's first locomotor; and the AI
  update of an idle unit, which claims its goal cells and steps onto
  them on frame 1 (or moves off another unit, the pathfinder's A*
  search finding its path and legs and treads following it), with its turrets' idle state, and physics' update
  of objects at rest or falling, and the empty garrisons, docks, money
  deposits and base regeneration, the object creation timers and the
  partition's closest object query (for repulsors), the dozers',
  workers', supply trucks' and Chinooks' idle state, stealth, the search for heal pads, the jets' first flight and the lift of hovering and flying
  units toward their preferred heights (over the highest layer too), bone effects' timers, collisions' push, idle deploying units and delivery aircraft, healers with no one to heal, demo traps, radars, floating objects, continuous weapons, Spectre deployments, enemy-near and stealth detector scans, living bridges, spawners' timers, empty tunnels and transports, assault transports and countermeasures, dynamic shroud ranges, parking places, point defense lasers scanning for and tracking their targets, hazard cleaners, idle hackers and internet hack centers, the art's pristine bones, Stinger sites' soldiers and tunnels' spawns following their exit paths (or the closest paths), with the bridges' pathfinding layers and their zones, weapon collides holding fire, hordes with their morale bonuses, Helixes as transports, animation steering's turns, strategy centers with no battle plan, angry mobs budding their members with their aggregate health, trains on their tracks, shoving what they meet, railed transports following their waypoint paths, carriers parking their jets on their decks, and workers and supply trucks following their exit paths out of supply centers (straight out, as from a factory), crushers toppling trees and sandbags, containers stealthed by their riders' rules, transports leaving full-health riders unhealed, moving crushers overlapping what they can crush, hijackers waiting to hijack, mob members waiting between their tasks, damaged base structures regenerating, hurt units finding no heal pad in range, paths clipped to the map, moves arriving at their ends, propaganda towers, mines not set off by what touches them, and special powers' timers with particle cannons charging by them, then the computer players building their initial structures and running their base building timers, objects stuck to the terrain's slope aligned on it, and Chinooks taking their exit paths, flying units following their quick paths around tall buildings and hovering toward their goals, factories counting the frames of the dozers computer players queue, objects destroyed at the frame's end, money crates paying out and sites cleared for construction, units moved out of the way of the computer players' first structures, wheeled vehicles driving and turning around their locomotors' pivots, the water grid's flat surface, and wave guides disabling themselves, the pathfinding layers of walls and landmark bridges with their towers, every map's zones, objects placed on their layers and units standing on them, checkpoint gates opening for allies, computer players' pilots going to their bases, and the closest enemy and ally searches' filters, fire weapon updates shooting and their damage's armor, last attackers and fear, the computer players' dozers placing their structures on flattened ground and taking their build tasks, dozers and workers moved aside and units going part of the way along clear lines, objects killed, with their destroying die modules, killers' scores checked, and objects resting on the ground or mob members losing their mobs dying, point defense lasers firing at their targets, healers woken by damage, and poison dosing what it infects, units off the map going off it taking quick paths, slow deaths sinking, flinging and running their phases, with the AI's dead state, mines scooting, draining and detonating with what hurts them, missile launchers' doors, and dying objects firing their weapons, damaged objects firing their reaction and continuous weapons, and hijackers without a goal leaving vehicles alone, flammable objects set alight by flame damage, burning and hurting until they go out, garrisons hearing of damage, falling objects landing, bouncing and taking falling damage, with friction on moving objects, idle Spectre gunships, computer players' alert units turning their moves into attack moves, slaves leaving their spawners onto bridges, allies moving out of the way of paths, collisions and units leaving factories, hurt computer soldiers heading into heal pads, searches and path following across bridge layers, computer players buying sciences, winged units circling, the supply gathering cycle (supply truck and worker machines, the players' resource managers, dock queues, `AI_DOCK`), asking for a path again and stopping a moving object, assault transport members, `LifetimeUpdate`'s kill and stealth with passive riders, the mood target search up to its attack filters, the attack filters, line of sight over terrain and obstacles included, a dozer's whole build task and a player's power, a jet's parking place on a flight deck and its return to a dead airfield, a mob member's catching up and wandering, auto healing, and a followed path's legs, a train's stops at stations and a winged aircraft's destination, a unit's attack on a mood target, for weapons off a turret, turrets aiming at and firing on their victims, units going after their victims, units turning to aim, stealth detection, limited target pitch and clipped path starts, shells flying on Bezier paths, delayed damage and weapon scatter, stopping hovering objects and crushing, missiles with thrust locomotors, moves to objects and temporary moves, projectile streams, damage state callbacks, object creation lists and spinning physics, a human player's supply search through the shroud, a Chinook's dock, the points and experience of a kill and a projectile clearing a garrison, a move that found no path and a waypoint path reaching its waypoint, crush deaths, CreateObjectDie, production refunds and stealth while firing, a dead object's crates and a dead transport's riders, a networked weapon's request for assistance, a train's last car at the end of its line, a bored dozer's search for repairs and mines, a factory finishing a unit, a pilot's ejection, toppling's death, falling onto what is immobile and a supply center's stealth, a jet's landing, taxiing, reload and takeoff at an airfield, an attack move's mood target, a deletion update, a train running over what it hits, a disarming shot, a spawner's death and its slaves', an OCL at the map's edge, a module's weapon emptying its clip, clearing a waypoint path, entry or dock, delivered payloads, parachutes, and a rider's exit state, flares and missile diversion, tilted transforms and heal pads' deaths, the script engine's core behind a switch, script conditions on objects, teams, players and areas, scripted moves, attacks, hunts, garrisons and wanders, reinforcement teams, computer players building and recruiting teams, and upgrade research from production queues and command buttons: 170
  stock maps run
  their first frames,
  and the others report what each needs next.
  Most modules' own state is not ported yet.
- INI block parsing with the original field tables, defaults, error rules
  and name key allocation, with tokens and number scanning checked against
  both upstream C++ tokenizers:
  - every block type before the Object directory (`GameData`, `WaterSet`,
    `WaterTransparency`, `Weather`, `Science`, `Multiplayer`,
    `Terrain`, `Roads`, `Rank`, `PlayerTemplate`, `FXList`, `Weapon`,
    `ObjectCreationList`, `Locomotor`, `SpecialPower`, `DamageFX` and
    `Armor`), parsing the stock files of a Steam 1.04 install;
  - `Object` and `ObjectReskin`: the template framework, the module add,
    remove, replace and inherit rules, and all 218 module types with their
    data: every body, death, draw, AI, physics, upgrade, container, create,
    special power, dock, collide, damage, update and behavior module. All
    2,103 stock object definitions parse completely;
  - `Upgrade`, with the veterancy upgrades `UpgradeCenter::init` makes
    before the upgrade files load, `AIData` with its side info, skill
    sets and skirmish build lists, and `CrateData`: with these every
    CRC-tracked INI file of a Steam 1.04 install parses;
  - the game LOD blocks (`StaticGameLOD`, `DynamicGameLOD`, `LODPreset`,
    `BenchProfile`, `ReallyLowMHz`).
  - the control bar's `CommandButton` and `CommandSet` blocks.
  - `Campaign` blocks (`Campaign.ini`) with their missions, and the
    `ChallengeGenerals` block (`ChallengeMode.ini`).
  - `MapCache` blocks (`Maps\MapCache.ini`, the stock maps' metadata),
    with their display names from the compiled game text (`Generals.csf`).
  - the audio blocks (`MusicTrack`, `AudioEvent`, `DialogEvent`,
    `AudioSettings`, `MiscAudio`) and `EvaEvent`.
  - `Language` and `HeaderTemplate` (the English files), `Video`,
    `DrawGroupInfo`, `Mouse`, `MouseCursor`, `MappedImage`, `Animation`,
    `ShellMenuScheme`, `WindowTransition` and `Credits`.
- A small command-line diagnostic, reproducible fixtures, and a CI workflow.

No zlib decompression (one base-game map), rendering, most of the game
loop and object modules, AI, audio, networking, saves, or replay playback exists yet. The RNG
CRC is deliberately pending, and the float mapping is unconfirmed against the
retail executable. The current tests establish subsystem agreement with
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
  cargo test -p iron-dunes-formats -p iron-dunes-data -p iron-dunes-map -- --nocapture
```

The Rust crates have no third-party dependencies. To independently regenerate
the fixtures, install Python 3 and a GCC/Clang-compatible C++ compiler, then run:

```sh
python3 tools/generate_rng_fixtures.py
python3 tools/generate_refpack_fixtures.py
python3 tools/generate_ini_fixtures.py
python3 tools/generate_script_templates.py
cargo test --workspace
```

The generators verify reference hashes, compile unmodified upstream function
bodies with a small standalone harness, and require both outputs to agree.
The script template generator instead reads the templates `ScriptEngine::init`
assigns, and the enums numbering them, from both trees and requires them to
agree.
C++ is only a development-time oracle; it is not linked into the Rust runtime.
On Windows, use WSL or a compatible C++ toolchain for these generators.

## Project guide

- [Porting plan and acceptance criteria](docs/PORTING_PLAN.md)
- [Compatibility decisions and known gaps](docs/COMPATIBILITY.md)
- Exact upstream revisions and source hashes:
  [random generator](reference/sources.json), [archives](reference/archives.json),
  [compression](reference/compression.json), [INI reader](reference/ini.json),
  [name keys](reference/name_key.json), [game data](reference/game_data.json)
  [chunk files](reference/chunk.json), [maps](reference/map.json),
  [players and teams](reference/logic.json) and [W3D models](reference/w3d.json)
- [Attribution and licensing](NOTICE.md) and [complete license](LICENSE.md)

Next milestone: the AI players' dozers and work orders, idle units moved apart, the other spawners' exits, the
art's animated bones (which transports' initial riders need), physics
for moving objects, physics
for objects moving across the ground, the mood target search and the other module updates the frame loop needs, and the rest of the frame, so a new game can run idle frames and
be compared with the original.
Build one verified subsystem at a time before joining them into a
headless simulation and then a graphical client.
