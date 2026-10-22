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
| Randomness | `GameEngine/Source/Common/RandomValue.cpp` | State and exact arithmetic; integer subset implemented |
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
| 1 — started | BIG archive reader, virtual file resolution, RefPack, INI reader and INI CRC (done); INI block parsing (started); zlib if needed | List/read files from owned installation; synthetic malformed-input tests; original override behavior fixtures |
| 2 | Map chunks, terrain data, W3D models, textures, camera, minimal rendering | Load an unmodified stock map and show its terrain and a unit; compare captures |
| 3 | Headless 30 Hz simulation with stable IDs, commands and snapshot diagnostics | Repeated command streams produce identical state; subsystems match reference traces |
| 4 | Movement, pathfinding, combat, economy, construction, upgrades and powers | One complete faction can finish a skirmish with reference scenario outcomes |
| 5 | All factions, scripts, AI, campaigns, General's Challenge, UI and audio/video | Scenario matrix and visual/event comparisons cover the original game modes |
| 6 | Saves, replays, LAN/network behavior and original mod formats | Corpus round trips and deterministic replay checks; stock peer interoperability tested separately |
| 7 | Packaging, performance and platform support | Owned-install discovery, no bundled proprietary assets, reproducible builds and regression suite |

Stages may overlap, but a visible demo is not evidence of simulation parity.
Map editor and other authoring tools should be tracked as additional deliverables
if full toolchain replacement becomes part of the intended scope.

## Next concrete task

The read-only BIG reader and virtual file resolution (`crates/formats/src/vfs.rs`)
are done, tested against synthetic archives and a Steam 1.04 installation
(see `COMPATIBILITY.md`). A survey of that installation found compression only
on `.map` files; RefPack is ported and decodes all 166 RefPack maps. The INI
line reader and INI CRC are ported and reproduce two retail checkpoints. INI
block parsing has its core (`strtok` tokens, block dispatch, `initFromINI`,
scalar field parsers, checked against both C++ tokenizers), name keys,
and the `Science`, `Multiplayer`, `Terrain`, `Roads`, `Rank`,
`PlayerTemplate`, `FXList`, `Weapon`, `ObjectCreationList`, `Locomotor`,
`SpecialPower`, `DamageFX` and `Armor` blocks in `crates/game-data`, all
parsing the stock files: every CRC-tracked block before the Object
directory. `Object` and `ObjectReskin` are ported (`ThingTemplate`, the
module add, remove, replace and inherit rules, and the registry of all 218
module types) with the modules `Default\Object.ini` uses and every body,
die, W3D draw, AI update, physics, upgrade, container, create, special
power, dock and production exit module, and `FlammableUpdate`, `TransitionDamageFX`,
`ProductionUpdate`, `LifetimeUpdate`, `StealthDetectorUpdate`,
`CommandButtonHuntUpdate`, `ToppleUpdate`, `PoisonedBehavior`,
`FireWeaponWhenDeadBehavior`, `DefaultProductionExitUpdate`,
`FireWeaponUpdate`, `AutoFindHealingUpdate`, `BaseRegenerateUpdate`,
`SpecialAbilityUpdate`, `CountermeasuresBehavior`, `HeightDieUpdate`,
`RailroadBehavior`, `LaserUpdate`, `SlavedUpdate`,
`PointDefenseLaserUpdate`, `DumbProjectileBehavior`,
`GenerateMinefieldBehavior`, `MobMemberSlavedUpdate`, `SpawnBehavior`,
`PropagandaTowerBehavior`, `DeletionUpdate`, `HordeUpdate`,
`AnimationSteeringUpdate`, `AutoDepositUpdate`, `StructureCollapseUpdate`,
`ParkingPlaceBehavior`, `RadarUpdate`, `BoneFXUpdate`, the plain and
car bomb crates, `ParticleUplinkCannonUpdate`, `BridgeBehavior`,
`MissileLauncherBuildingUpdate`, `RadiusDecalUpdate`,
`SpectreGunshipUpdate`, `CleanupHazardUpdate`, `DemoTrapUpdate`,
`DynamicShroudClearingRangeUpdate`, `FireOCLAfterWeaponCooldownUpdate`,
`HijackerUpdate`, `StructureToppleUpdate`, `TechBuildingBehavior`,
`AssistedTargetingUpdate`, `EMPUpdate`, `FloatUpdate`, `OCLUpdate`,
`PowerPlantUpdate`, `SpectreGunshipDeploymentUpdate`, every crate,
`FireWeaponCollide`, `FireWeaponWhenDamagedBehavior`,
`OverchargeBehavior`, `RebuildHoleBehavior`, `SpyVisionUpdate`,
`PilotFindVehicleUpdate`, `BattlePlanUpdate`, `FireSpreadUpdate`,
`StickyBombUpdate`, `MinefieldBehavior`, `NeutronMissileUpdate`,
`WeaponBonusUpdate`, the dynamic geometry and firestorm updates,
`NeutronBlastBehavior`, `TensileFormationUpdate` and `WaveGuideUpdate`.
Next, port the remaining module data classes in groups (the most used,
such as `BeaconClientUpdate`, `BunkerBusterBehavior`, `CheckpointUpdate`
and `EnemyNearUpdate`, first; `object-coverage` ranks what remains by use) until the
`Data\INI\Object` directory parses, checking them against both upstream parsers and the
stock INI files. Matching the retail name key count (2,265 after the
Object directory) also needs the keys allocated outside these files in
between:
the audio settings, the community `syncNameKeyID` names, the function
lexicon and the module factory. Decide separately whether zlib
(one base-game map, `ZL5`) is worth a dependency-free inflate. Keep assets outside
version control; never write into the install.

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
rendering, platform services, and the game executable. Currently the core, file
formats and diagnostic tool crates exist.
