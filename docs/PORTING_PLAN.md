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
| 7 — 1.0.0 release candidate | Packaging, performance and platform support (single-file Linux and Windows packages from `tools/package.sh`, versioned and reproducible; asset-free `--no-pack` programs find an owned install; the bare program plays, a missing install is explained and a crash writes a report; the Windows package passes its checks under Wine) | Owned-install discovery, no bundled proprietary assets, reproducible builds and regression suite |

Stages may overlap, but a visible demo is not evidence of simulation parity.
The work is going headless first: Stage 3 comes before the rendering half
of Stage 2, and client-only INI blocks are ported when the client needs
them.
Map editor and other authoring tools should be tracked as additional deliverables
if full toolchain replacement becomes part of the intended scope.

## Current milestone: retail parity across the replay corpora

The ten 1.04 corpus replays
(`reference/checkouts/GeneralsReplays-src/GeneralsZH/1.04`) were the first
evidence of agreement with the retail executable rather than with the source.
All ten now reproduce every recorded `MSG_LOGIC_CRC` to their end, Golden
included (1,766 checks over 178,497 frames). The milestone covers three
corpora, and the crafted ones keep growing to reach code the corpus does not:

1. **The 1.04 corpus.** `tools/replay_progress.sh` prints each replay's first
   mismatching CRC frame. A change must not move any replay's first mismatch
   earlier. All ten match.
2. **Crafted replays.** The port's bot writes replays with `craft-replay`, aimed
   at areas the corpus does not reach: every general, air, superweapons,
   garrisons and crates, long 3v3, 6- and 8-player games.
   `tools/craft_oracle.sh` plays each one in the retail oracle and keeps its
   full logic CRC for every frame, and `tools/craft_compare.py` reports the
   port's first divergence. 67 of 67 stock crafted replays in batches 1-10
   match to the end, and so do all 16 in batches 11 and 12 (83 of 83). Batches
   13 and 14 match too, and so do the 8 in batch 15: 107 of 107 stock crafted
   replays match retail.
3. **ShockWave replays.** These are played in an isolated ShockWave oracle tree
   (`tools/shockwave_oracle_tree.sh`), so the mod's rules are checked too.
   All 94 in batches 5-23 match to the end.
4. **Campaign and General's Challenge maps.** Retail records no single-player
   game, so `tools/mission_oracle.sh` and `iron-dunes-tools mission-crcs` start
   each map with no input on both sides and compare every frame's CRC. Of
   the 16 ShockWave mission maps, all 16 match (the challenge maps and
   Training01 to retail's end, the campaign maps through 3,000 frames and
   MD_USA01 through 10,000). On Normal, all 45 stock mission maps in
   MapsZH.big and 7 ShockWave maps (52 missions in all) match to the
   mission's end or to frame 60,000; on Hard and Easy all 45 stock maps
   and all 7 ShockWave maps match to the mission's end or to frame 30,000. The
   check takes a difficulty (`--difficulty`) and a General's Challenge
   general (`--general`); the Hard runs so far match.

The live per-replay table, the next lead for each replay and the running
agents' deliverables are in the supervisor handoff (`.handoff/HANDOFF.md`,
ignored).

Alongside parity, the client track brings the playable skirmish
(`iron-dunes-viewer play`) to retail's interface. Simulation CRCs cannot see
drawing bugs, so the client gets checks of its own: headless scripted games
(`iron-dunes-viewer context-test`), per-frame checks that compare what the
viewer draws against the logic's state, and screenshot comparisons with
retail. `tools/compare_retail.sh` renders the same replay frame and camera in
the retail oracle and in the port, both on a private headless display
(`tools/headless_display.sh`), and scores each pair by SSIM. Most stock and
ShockWave scenes score 0.90-0.99.

The LAN track replaces the network timing under the Enhanced profile, which
peers use when every player runs Iron Dunes, while the Retail profile keeps
retail's behaviour for mixed games. The lockstep command stream and CRCs are
never changed. `tools/lan_soak_matrix.sh` runs 2-8 peer games over simulated
LAN, VPN and lossy links with kills, rejoins and hiccups, and every change
must keep it free of desyncs. All eight stages of the plan are settled. Stages 1-6 are in: fast
disconnect handling and rejoin (a rejoining peer loads a surviving peer's
snapshot, with a CRC check and a fallback to replay, so the others wait about
3 s instead of 9-46 s; the survivors agree the rejoin point, snapshots are sent compressed (4-7 MB going as 0.3-0.55 MB), and rejoin stalls in long games fell from 20-113 s to about 6-9 s on a VPN and 17-21 s on the lossy 256 kbit/s link; a router-death rejoin desync is fixed (0 of 60 in the harness, from 12-34 of 60)), run-ahead from measured round trips, a pacer
that slows only the peer that is ahead, a faster game start, rejoin resends
after a packet-router kill, a run-ahead floor of 3 frames whose safety
allowance shrinks with a short round trip (LAN command latency 230 ms ->
about 130 ms for two players, 200 ms for four), and the router passes a quit
on. Stage 7, the mesh (each peer sends its commands straight to every
other, hedging a copy that stays unacked through the router), is in as an
opt-in for three or four players and off by default: over a VPN it takes
p95 command latency from about 530 ms to 400-430 ms, but on lossy links it
stalls more than the star (four players on the `bad` link: 4.2 s against
1.2 s in a 9000-frame game). Its run-ahead, timed over one hop, is 6-7
frames shorter than the star's two-hop one, and the `bad` link's 600 ms
dropouts outlast it; it trades lower latency for those stalls. With the
mesh off, the matrix matches main within run-to-run noise (an A/A run of
main against itself varies stalls by 2-3x on lossy rows). Stage 8's ack
bitmap is not pursued: Enhanced already resends every command unacked for
30 ms in each frame's packet, so a lost packet is recovered within a frame,
and no retransmit scheme crosses a dropout. The lobby already makes Enhanced
the default without a flag: the host starts with the capabilities every human
advertised (all Iron Dunes players: Enhanced; any retail player: retail's
profile, which stays for that case and for the `/profile retail` override),
and a different Iron Dunes build is refused at join by the build checksum,
which covers the network crate (a retail joiner, which advertises nothing,
skips that check; note 491). `lan_capabilities` tests two- and three-player
lobbies started with no flags, a retail-like player among three, a raw retail
join request, and an older build without the mesh. Mixed games with the
retail oracle (the GeneralsGameCode vc6 build retail replays verify against)
are tested end to end, headless, by `tools/lan_retail_mixed.sh`: retail
hosting with the port joining, and the port hosting with retail joining, each
played about 3,100 frames with the port's bot issuing commands; all 31 CRC
frames agree on both sides, and retail's recording has no desync.
Stage 8's client half, drawing at the display's rate, is in: the window
redraws at the refresh rate and blends the posed models' bones between the
last two logic frames (`crates/viewer/src/interpolate.rs`), at most one
frame behind, holding the newest pose through a stall; the logic, its CRCs
and the lockstep timing are untouched, and `--no-interpolate` draws exact
logic frames.

Method for one divergence:

1. Find the first mismatching frame with `tools/replay_progress.sh`, then the
   first differing object with the per-frame retail oracle
   (`tools/retail_per_frame_crc.sh`) and `tools/crc_trace_diff.py`.
2. Read the upstream symbol, then the retail disassembly
   (`target/zh-trace/game/or8-sym/generalszh.exe` with its PDB): several fixes
   came from compiled term order or x87 sequences that differ from the source.
3. Port the smallest change, record it in `COMPATIBILITY.md` when it departs
   from the source, and add a focused regression test.
4. Gate: `tools/ci_local.sh`, `tools/replay_progress.sh` (no regression) and
   `tools/skirmish_matrix.sh` (only the expected Hovercraft map error).

Unported modules still stop by name; when a replay reaches one, port it under
the same rules rather than skipping it.

## Progress log

The rounds below record what each wave ported, oldest first.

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
module types) with every module's data, so the whole `Data\INI\Object`
directory parses: all 2,103 stock object definitions, checked against both
upstream parsers and the stock INI files. `Upgrade` is ported, with
`UpgradeCenter::init`'s veterancy upgrades, and so are `AIData` and
`CrateData`, so every CRC-tracked INI file parses. The chunk file reader
(`DataChunkInput` and `Dict`) is ported and walks every stock map, and
`crates/map` loads every stock map's terrain (`HeightMapData`,
`BlendTileData`, `GlobalLighting`, `WorldInfo`) and its objects, polygon
triggers and waypoint links, and `SidesList` with its players, build lists,
teams and scripts, which completes the logic pass, and `TerrainLogic`'s
map load with its waypoints, links and ground heights. `GameData` is
parsed, and `crates/logic` sets up a new game's players and teams from
`SidesList` on every stock map, and plans where each map object goes.
Outside the CRC-tracked files, the control bar's `CommandButton` and
`CommandSet`, `Campaign`, `ChallengeGenerals`, `MapCache`, the compiled
game text (`Generals.csf`), the audio blocks (`MusicTrack`, `AudioEvent`,
`DialogEvent`, `AudioSettings`, `MiscAudio`), `EvaEvent`, `Language`,
`HeaderTemplate`, `Video`, `DrawGroupInfo`, `Mouse`, `MouseCursor`,
`MappedImage`, `Animation`, `ShellMenuScheme`, `WindowTransition` and
`Credits` parse their
stock files, and `ControlBarResizer` reads nothing, as in the original.
Still unported: `ParticleSystem` (its emission unions need modelling byte
for byte), `CommandMap`, `ControlBarScheme`,
`InGameUI` and `WebpageURL`; these wait for the client.
`crates/logic` now makes the map's objects (`ThingFactory::newObject`):
build variations, IDs, teams, helper and behavior module order,
veterancy, the helpers' schedules, the constructors of the five modules
that draw integers (`AutoHealBehavior`, `HordeUpdate`,
`StealthDetectorUpdate`, `EnemyNearUpdate`, `CheckpointUpdate`), and the
sleepy update heap `registerObject` fills, and the `AIUpdateInterface`
constructor with its turrets and locomotors (using the float random
mapping, ported provisionally), and `MobMemberSlavedUpdate`,
`ParachuteContain` and `EMPUpdate`: every constructor found to draw
logic random values directly, on every stock map. Every constructor's
wake frame is ported too, with the lifetime draws an audit of indirect
calls found, and the AI module's `onObjectCreated`, which enters its
idle state with one more draw; each player's rank and sciences; and
upgrades as objects are made: `initObject`'s upgrade modules,
`GrantUpgradeCreate` and map objects' `onBuildComplete`, with the
upgrade implementations that run on stock maps, starting veterancy
(`VeterancyGainCreate` and `onVeterancyLevelChanged`), the bodies'
health, the map objects' properties, the overlords' initial payloads,
and `GenerateMinefieldBehavior`'s mines, with the terrain's water and
cliff queries (the partition holds nothing in its cells while a new
game makes its map objects), and the terrain's bridges, each measured
from its W3D model's left piece and given its `GenericBridge` object
and a pathfinding layer number. The frame loop has started: the sleepy
update loop with the disabled filter and two module updates, and the
partition manager's cells, dirty list and sight, shroud, threat and
value, with the stock maps reporting what each needs next. The partition's
collisions follow, with physics' state and the collide responses an
object at rest can have, and the pathfinder's ground cells, which
pick the AI's current locomotor, the AI's moves with the pathfinder's
search for a path, the AI update of an idle unit with
its turrets' idle state, physics' update of objects at rest, and the
empty garrisons, docks, money deposits and base regeneration, the
object creation timers, the partition's closest object query, the
dozers', workers', supply trucks' and Chinooks' idle state, stealth, the search for heal pads, the jets' first flight and the lift toward a
preferred height (over the highest layer too), the bone effects' timers, the push of collisions, idle deploying units and delivery aircraft, healers with no one to heal, demo traps, radars, floating objects, continuous weapons, Spectre deployments, enemy-near and stealth detector scans, living bridges, spawners' timers, empty tunnels and transports, assault transports and countermeasures, dynamic shroud ranges, parking places, point defense lasers scanning for and tracking their targets, hazard cleaners, idle hackers and internet hack centers, the art's pristine bones for the drawable's condition, and Stinger sites' soldiers on their spawn points, and tunnels' exits for
their spawns, which follow their exit paths (the closest path when
none reaches the goal), and the bridges' pathfinding layers, with their
cells and zones, and hordes with their morale bonuses (with the
partition's range iteration and the off-map status), Helixes as
transports, animation steering's turn conditions, strategy centers
waiting with no battle plan, and angry mobs budding their members out
of their queue exits with their aggregate health, and trains finding
their tracks, hitching their carriages, starting off and shoving what
they meet, and railed transports following their waypoint paths to
their closest ends, carriers parking their jets on their decks, and
workers and supply trucks following their exit paths out of supply
centers (straight out, as from a factory), and crushers toppling trees
and sandbags, and containers stealthed by their riders' rules, and transports
leaving full-health riders unhealed, and moving crushers
overlapping what they can crush, hijackers waiting to hijack, mob members waiting between their tasks, damaged base structures regenerating, hurt units finding no heal pad in range, paths clipped to the map, moves arriving at their ends and going idle, propaganda towers, mines not set off by what touches them, and
special powers' timers with particle cannons charging by them, and the
computer players' build lists (`PlayerList::newMap`) and base building
timers (`PlayerList::update`), objects stuck to the terrain's slope aligned on it, and Chinooks taking their exit paths, flying units following their quick paths around tall buildings and hovering toward their goals, factories counting the frames of the dozers computer players queue, objects destroyed at the frame's end, money crates paying out and sites cleared for construction, units moved out of the way of the computer players' first structures, wheeled vehicles driving and turning around their locomotors' pivots, the water grid's flat surface, and wave guides disabling themselves, the pathfinding layers of walls and landmark bridges with their towers, every map's zones, objects placed on their layers and units standing on them, checkpoint gates opening for allies, computer players' pilots going to their bases, and the closest enemy and ally searches' filters, fire weapon updates shooting and their damage's armor, last attackers and fear, the computer players' dozers placing their structures on flattened ground and taking their build tasks, dozers and workers moved aside and units going part of the way along clear lines, objects killed, with their destroying die modules, killers' scores checked, and objects resting on the ground or mob members losing their mobs dying, point defense lasers firing at their targets, healers woken by damage, and poison dosing what it infects, units off the map going off it taking quick paths, slow deaths sinking, flinging and running their phases, with the AI's dead state, mines scooting, draining and detonating with what hurts them, missile launchers' doors, and dying objects firing their weapons, damaged objects firing their reaction and continuous weapons, and hijackers without a goal leaving vehicles alone, flammable objects set alight by flame damage, burning and hurting until they go out, garrisons hearing of damage, falling objects landing, bouncing and taking falling damage, with friction on moving objects, idle Spectre gunships, computer players' alert units turning their moves into attack moves, slaves leaving their spawners onto bridges, allies moving out of the way of paths, collisions and units leaving factories, hurt computer soldiers heading into heal pads, searches and path following across bridge layers, computer players buying sciences, winged units circling, the supply gathering cycle (supply truck and worker machines, the players' resource managers, dock queues, `AI_DOCK`), asking for a path again and stopping a moving object, assault transport members, `LifetimeUpdate`'s kill and stealth with passive riders, the mood target search up to its attack filters, the attack filters, line of sight over terrain and obstacles included, a dozer's whole build task and a player's power, a jet's parking place on a flight deck and its return to a dead airfield, a mob member's catching up and wandering, auto healing, and a followed path's legs, a train's stops at stations and a winged aircraft's destination, a unit's attack on a mood target, for weapons off a turret, turrets aiming at and firing on their victims, units going after their victims, units turning to aim, stealth detection, limited target pitch and clipped path starts, shells flying on Bezier paths, delayed damage and weapon scatter, stopping hovering objects and crushing, missiles with thrust locomotors, moves to objects and temporary moves, projectile streams, damage state callbacks, object creation lists and spinning physics, a human player's supply search through the shroud, a Chinook's dock, the points and experience of a kill and a projectile clearing a garrison, a move that found no path and a waypoint path reaching its waypoint, crush deaths, CreateObjectDie, production refunds and stealth while firing, a dead object's crates and a dead transport's riders, a networked weapon's request for assistance, a train's last car at the end of its line, a bored dozer's search for repairs and mines, a factory finishing a unit, a pilot's ejection, toppling's death, falling onto what is immobile and a supply center's stealth, a jet's landing, taxiing, reload and takeoff at an airfield, an attack move's mood target, a deletion update, a train running over what it hits, a disarming shot, a spawner's death and its slaves', an OCL at the map's edge, a module's weapon emptying its clip, clearing a waypoint path, entry or dock, delivered payloads, parachutes, and a rider's exit state, flares and missile diversion, tilted transforms and heal pads' deaths, the script engine's core behind a switch, script conditions on objects, teams, players and areas, with
which 170
stock maps run their first frames.
Next, the AI players' dozers placing structures and their work orders,
moving idle units apart (the other locomotors' moves along
their paths, following paths past their legs, and the
searches across bridges' layers, and the walls' and landmark
bridges' layers), crushing an object to death,
the supply trucks' and
workers' forced wanting state, a
tunnel's exit, the art's animated bones (the first animation
frame, which initial transport riders and parking places need),
physics for moving objects, the mood target
search, physics for objects moving across the ground,
then the other module updates in the order the maps need
them (healing a transport's hurt riders,
`FireWeaponUpdate`), and the rest of `startNewGame` and the
frame around them, so a new game can run idle frames and be compared.
`onStructureProduced` reattaches a hole-created replacement to its build
list entry by equivalent template and `reconstructing_id`
(`reference/community-AIPlayer.cpp` lines 150-174), as a fallback after a
direct object-ID match. A rebuild hole now spawns its worker when its wait
runs out: the worker is made on the hole's team at the hole, builds a free
`UNDER_CONSTRUCTION | RECONSTRUCTING` replacement (or resumes the existing
one), takes attackers and sticky bombs over before the hole is masked, and
is removed with the hole when the replacement completes. A killed
`RECONSTRUCTING` building now finds its producer hole, restarts that hole's
rebuild process and transfers attackers back (`reference/ea-Object.cpp` lines
4642-4670); a missing producer is a no-op and a producer without rebuild
behavior still receives the attackers. Black Lotus's
`SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` runs through `SpecialAbilityUpdate`'s
preparation, abort and trigger paths, defecting the target to the controller's
default team at the trigger (a garrisoned target ejects its riders instead),
detonating a booby trap first and restarting the power's recharge; the defected
object and its parked units carry `UNDETECTED_DEFECTOR` for the one-frame
detection time, which `Object::getRelationship` reads and the object's
`ObjectDefectionHelper` timer clears. A populated `GarrisonContain` now follows
`OpenContain::onDie`: the configured share of each rider's greatest health,
then `GarrisonContain::removeAllContained` (its kill override is the base's
empty one), without exposing stealth riders. Capturing a transport now follows
`TransportContain::onCapture` (and `RiderChangeContain`'s extension): a sniped
transport ejects everyone at once, otherwise each rider is ordered out through
its AI over updates; a rider leaving a bike transfers veterancy, clears the
entry's weapon set and status, and scuttles the riderless bike. Capturing a
tunnel moves it between `TunnelTracker` registrations, retargeting or caving in
the old system's riders and registering it with its new owner, even when it was
the old owner's last tunnel. A special-power module created
without a player now uses its own timer fields for shared powers, falling back
exactly as `isReady`, `getPercentReady` and `getReadyFrame` do, and seeds a
shared paused power's player frame at the frame it paused. The client's laser,
flashing, EVA and audio remain unported. The next gaps are a garrison's rally
point and healing, selling a tunnel, and the client capture and defection
visuals.
Round 006 ports the demo trap's detonation (its temporary weapon fired at
itself, then the kill and `detonated` flag), the jet's slow death (the
ground/deck height death and the airborne roll, crash and final blow-up), the
railroad's non-locomotive and waiting/coasting early exits with the impact
flags set only after an actual hit, stealth's `TAKING_DAMAGE` condition, the
parachute release and death physics wake, and flight-deck cleanup promotion
with the promoted jet's `REASSIGN_PARKING` taxi path. No new milestone is
claimed; the limitations above remain.
Rounds 007 and 018 port more of the frame's modules without claiming a new
milestone: `FireSpreadUpdate` with its `FROM_CENTER_3D` closest query and
embers, the strategy center's battle-plan unpack/activate/pack machine with
command-option selection and special-power recharging, an airfield's parking
capacity gate in `queueCreateUnit`, `MaxHealthUpgrade`, script
`START_POSITION_IS`, `UNIT_GUARD_FOR_FRAMECOUNT` (and `TEAM_GUARD_FOR_FRAMECOUNT`
idling its members as `doTeamIdleForFramecount`), `ToppleUpdate`'s
kill-at-start, a unit-build button's real queue path (the production id is
requested before the queue checks, so a refusal consumes it), the flyer's
dock-entry recenter, a parachute container from an object creation list,
garrison clearance by a `GarrisonHitKillCount` projectile, the initial burst
of a produced `SpawnBehavior` spawner through its producer's exit, `BoneFX`'s
`stopAllBoneFX`, `MaxHealthUpgrade`, `DynamicShroudClearingRangeUpdate`'s
creation-time native range (including under-construction bounding circles),
bridge deck occupants on death, deposit's first-`AutoDepositUpdate` capture
bonus, cleanup hazard's veteran weapon set, and the special abilities that
place sticky charges (TNT, timed, booby trap and remote), with the charge's
fleeing after placement and remote detonation. Two community-only behaviour
fixes (HordeUpdate's dead-member filter and poison kill attribution) are not
adopted: the contract keeps the retail quirks and leaves gameplay fixes to a
future ruleset. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Rounds 020 and 024 port more of the AI and the frame without claiming a new
milestone: dozer and worker repair with the sole-healing-benefactor checks and
the idle-dozer pick, `CLIMBER` movement, the idle mood's attack gate and
passive retaliation, deploy-style attack-follow, wander backtracking, a
delivery's `FireWeapon` and the combat-drop fallback beside a building; script
status clearing and `MOVE_TOWARDS_NEAREST_OBJECT_TYPE`, team creation through
`create_team`, the per-game player reset, terrain craters, garrison clearing, `HealContain`'s entry, update and
death, `FireWeaponCollide`, `DamDie` and `TechBuildingBehavior`'s death, a
parachute rider's hunt or rally point, the rider stealth rules, the AI
supply-center recount, wall-piece removal, blocked-path patching and the
layer-aware attack view. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 021 ports more of the AI and the frame without claiming a new milestone:
a fixed-position attack's goal and contact path (a victim lost after its
attack path is queued no longer stops the frame), mobile portable-structure
riders' waiting `CHASE_TARGET` and a Helix rider's fire permission, a
Chinook's reinforcement evacuation with its head-off-map return, a team's
container riders (including a tunnel's or cave's shared list), minefield
placement's highest-layer gate and structure check with mine clearers'
immunity, `OCLSpecialPower` at a location, at an object and with no target,
and the inactive overcharge and spy-vision capture callbacks. The position
aim and fire states, a non-contact victimless attack search, a turret's
position aim, location special-power buttons, a Helix portable structure's
entry and automatic attack, and active overcharge and spy vision remain
unported. The remaining limitations are the ones listed in `COMPATIBILITY.md`
and the handoff below.
Round 022 ports more of the AI, the frame and scripting without claiming a new milestone:
a garrison's riders ordered out when it is really damaged and a pilot's
`KILL_PILOT` death, infantry capture through `SpecialAbilityUpdate`,
`PassengersInTurret` fire points, `TEAM_KILL`/`TEAM_DELETE` container
evacuation, `FireOCLAfterWeaponCooldownUpdate`, the neutron blast's and flight
deck's die callbacks, `CostModifierUpgrade`'s on-delete refund, a player's
clipped move goal with its dozer task cancellation, the mood search's spawner
and disguise weapon rules and its occupied-garrison damage estimate, the
skirmish AI's enemy acquisition and supply-center rejection, visible payloads
and dive strafing, the partition's container and disguise filters, the scripted
exit actions, a player's combat-drop gate, `NAMED_HAS_FREE_CONTAINER_SLOTS`, a
reinforcement joining a busy team, and a train's riders disembarking. The
remaining limitations are the ones listed in `COMPATIBILITY.md` and the handoff
below.
Round 023 ports more of command buttons and the AI's attack search without claiming a new milestone:
a command button's untargeted and location `SPECIAL_POWER` dispatch (a script
forces the power, anyone else passes `SpecialPowerStore::canUseSpecialPower`)
and `Pathfinder::findAttackPath`'s victimless form with the position aim and
fire states. A non-contact weapon's queued path to a position still stops by
name, a ground unit needing line of sight still stops in the approach's
position view check, an immobile unit's position attack ends idle,
`chase::ai_attack_position` is not wired to an order, and a turret's position
aim and an enclosing garrison's position fire point remain unported. The
remaining limitations are the ones listed in `COMPATIBILITY.md` and the
handoff below.
Round 024 ports more of the AI, collisions and scripting without claiming a new milestone:
`SlavedUpdate`'s guard, scout, attack and repair branches (the arm's states,
the master-relative pinned z and drone spotting), a triggered power's
`SpecialPowerViewObject` at its location, an infantry taking over an unmanned
vehicle it ignores on collision, `NAMED_ATTACK_TEAM`, `EXIT_SPECIFIC_BUILDING`
and `UNIT_DESTROY_ALL_CONTAINED`, a player's worker path command cancelling its
task with the mine-clearing box drop, and a guard's enter and hijacker
inner-target searches. The view object's global name is not yet published
outside tests. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 025 ports more of weapons, object creation lists and special powers without claiming a new milestone:
a `CreateObject` nugget's `InvulnerableTime` through
`Object::goInvulnerable` (the private `UNDETECTED_DEFECTOR` status and its
`ObjectDefectionHelper` timer, so stock ejected pilots are hidden for 2000 ms),
a weapon's `ScatterTarget`/`ScatterTargetScalar` pattern (`m_scatterTargetsUnused`:
one random unused entry per shot, the point moved to the ground without a victim,
and the table rebuilt as the clip reloads or auto-reloads), and a
`CashHackSpecialPower` at an object (the base trigger and recharge, then the first
matching `UpgradeMoneyAmount` or `MoneyAmount` stolen from the target's player).
The remaining limitations are the ones listed in `COMPATIBILITY.md` and the
handoff below.
Round 026 ports more of the frame, AI, collision and scripting without claiming a new milestone:
a garrison rider ordered out leaves through `GarrisonContain::exitObjectViaDoor`
(no exit bones, door countdown or path cycling; the default burst starts an
enclosing rider at the building's center and shifts a cliff-bunker rider by its
major radius), a really damaged `SupplyWarehouseCripplingBehavior` cripples its
warehouse dock and self-heals while non-healing damage wakes
`BaseRegenerateUpdate` after its delay, a computer player's `LINEBUILD` entry
builds instantly at its point with the dozer as producer, a flight deck's
parking rule gives up or keeps a jet's space, purges a pending entry or any
pending command on a deck ordered to idle, and records the deck's designated
command, a car bomb or hijacker collides without an AI, a delivered
`GenerateMinefieldBehavior` takes the delivery's move-to position, a Chinook
keeps a move-and-evacuate order given during a flight or combat drop pending
until idle, and a member's death runs its team prototype's
`teamOnUnitDestroyedScript`. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 027 ports more of the AI and scripting without claiming a new milestone:
a hacker's ordinary commands and a railed transport's AI and script commands
through the base AI dispatch (a player stop still clears the railed transport's
machine), `CommandButtonHuntUpdate`'s special-power and enter hunts, the
continue-attack range retarget after a victim is cleared, a mob member's own
mood target and self-tasking mark,
`TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE`, and the per-player memory
that keeps a fogged enemy building fogged (a map-border switch keeps the seen
flags rather than restoring a ghost snapshot). The remaining limitations are
the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 028 ports bridge attack points, `StructureCollapseUpdate` and the
internet-hack contain's death, the EMP minefield upgrade, garrison and
off-ground door exits, structure on-delete cleanup (power plant upgrades,
missiles), Black Lotus cash stealing and construction and sold model
conditions, again without claiming a new milestone.
Round 029 ports more of the AI, flight decks, crates and scripting without
claiming a new milestone: build-list units through the no-constructor branch
with their entry scripts, a jet's base dock path, a flight deck's taxi and
best-parking states with returning-jet space reservation (fixed-wing deck
runways still stop by name), aircraft goals without a current locomotor, an
`Attack` object creation list's secondary position (an immobile source still
idles before firing), the salvage, unit and three sabotage crates, subdual's
special-power, rider and slave propagation, water locomotors' ground-movement
answer, a demo trap's live weapon slot, non-parachute reinforcement containers,
a stealthed slaver's grant, no-target command-button power validity, team
priority and nearest-capture scripts, and a railroad's end of line and
contain-agnostic disembark. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 030 ports team generic script hooks for computer players, a
`VICTORY_NOBUILDINGS` elimination pass with the player presence queries and
`Player::killPlayer`, queue-head cancellation of a disallowed production
unit, the victimless fixed-position attack path, `StructureToppleUpdate`'s die
side and `UpgradeDie`, parking-place exit accessors, the team status,
skill-point and supply-truck script actions, the science and command-button
script conditions, deploy-style position-attack range, garrison position fire
points, directional radius damage, and the Helix napalm bomb with persistent
preparation, again without claiming a new milestone.
Round 031 ports more of the skirmish setup, AI, aircraft, containers and
minefields without claiming a new milestone: skirmish side preparation and
standard scripts (staged), script qualification and the staged player
setup, skirmish build-list adoption and its base adjustment, the skirmish
power-plant choice (no production caller yet), temporary attack moves,
missile garrison clearance, the four locomotor height behaviors, aircraft
paths that ignore a combat drop's target (the drop's first path still jogs),
Chinook passenger attacks, rappel layers over rubble bridges,
heal-pad ejection on defection, rectangular box minefields, and stealth over
open-container riders. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 032 ports more of victory conditions, skirmish scripting, production,
airfields, powers and replays without claiming a new milestone: no-units and
single-alliance victory, skirmish approach-path actions, supply and
captured-unit skirmish conditions, a supply-truck template order check (the
reverse scan already matches the retail head-first list; no code change),
power-brownout radar, position-attack line of sight, position fire buttons,
`Pathfinder::findBrokenBridge`, the Defector power, parking-place production
exits, the remaining upgrade effects and a replay header/command reader with
the replay command queue. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 035 ports more of pathfinding, partition state and projectile movement
without claiming a new milestone: the partition cell's shroud and coordinate
CRC and the pathfinder's state CRC (retail 1.04's wall loop hashing the wall
count 128 times because its array read aliases that count, and the queue
matching only while its head is 0), and a projectile's precise height on the
last segment of a followed path or waypoint path. Neither CRC has a frame-level
caller yet. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 033 ports more of aircraft, spawners, bodies, containers, powers and
scripting without claiming a new milestone: an `FS_AIRFIELD` projectile
collision waived when its intended victim holds a parking space there, a
spawner's `CanReclaimOrphans` path (retail's dead reclaim loop always makes a
new object), a moving crusher's first-touch zero-amount crush through a hive
body, a transport delivery's `SpecialPowerCompletionDie` completion for the
first formation member only, the Missile Defender laser-guided missiles
ability, a stinger infantry's subdued-slaver attack disable, a persistent
pre-delivery dive state, a flight deck's on-demand `buildInfo` on space
reservation, `OpenContain::onCollide` ejecting other players' riders before
capacity, hive damage passed to a non-transport container's riders, and an
opt-in headless skirmish gate that reports its first stop and currently finds
the map's civilian wrongly made a skirmish AI. The remaining limitations are
the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 034 ports the skirmish AI critical path without claiming a new
milestone: automatic and priority build-list state with priority insertion
and `buildSpecificAIBuilding`, the `AISkirmishPlayer` counters, base-defense
angles and `processBaseBuilding` (rebuild holes, dozer resume, power-plant
choice and one build per pass), base-defense and supply-center placement,
the build assistant's null-builder legality and construction-zone wiggle,
the sell list and `sellEverythingUnderTheSun`, skirmish special-power
firing, the sequential command-button waits, the remaining skirmish action
dispatch, initial network buildings and units, `ParticleUplinkCannonUpdate`,
the staged side-to-player script mapping, and skirmish team owners. The real
`Tournament Desert` headless skirmish advances 60,000 frames without a stop;
the AI destroys the idle human base at frame 9651 (first AI attack 9165,
`_LAUNCH_ATTACK1` 5457, end frame 9650) and `VICTORY_NOBUILDINGS` defeats
player0, not yet compared with a retail trace. The earlier trace moved
because `blockedBy` now treats a unit as moving when its locomotor goal is
not `NONE`. The remaining
limitations are the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 036 ports more of the frame, combat and determinism without claiming a
new milestone: an immobile in-range position attack enters the aim and fires
(the stock Scud Storm's nine-shot clip), the EMP pulse's disable attack and
particle draws (frame dispatch still pending), height-die and neutron-missile
updates wired into module, frame and weapon dispatch with the stock neutron
launch, the unpause special-power upgrade, command-button attacks on object
positions, border-only and footprint minefields, the combat-drop default
container removal, squish-collide TNT and defector guards, and the light-CRC
building blocks for objects, players and the game-logic seed. The remaining
limitations are the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 037 ports more of aircraft, structures and capture without claiming a
new milestone: a guard's aircraft/airfield entry gate (the follow-on enter
still stops by name), the Chinook containment gate for supplying, Chinook
repair-airfield landing and healing (the `AICMD_GET_REPAIRED` dispatch is not
yet wired), jet and flying Chinook face orders, a garrison's
apparent-controller recalculation when a contained rider's detection changes,
`StructureToppleUpdate`'s falling update and frame dispatch, and a skirmish
AI's asynchronous sale of a captured faction structure (a pure power plant is
not a faction structure). The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 038 ports more of special abilities, containers, aircraft, creation
lists and tooling without claiming a new milestone: the hacker's building
disable and Black Lotus's vehicle disable with the finite `DISABLED_HACKED`
frame, the bunker buster's update arm and
garrison/tunnel bust (caves keep their riders), garrison `HealObjects` and
`MobileGarrison`, transport regeneration through an activated Overlord's
redirected contain, parking-place spawn exits and reservations,
`findBrokenBridge`'s invalid-id repair result, flight-deck runway
reservations with the jet takeoff and landing states, a `LIKE_EXISTING`
structure's terrain flatten and pathfinder footprint, inactive-body healing
as a no-op, and a reusable headless skirmish scenario core that loads the
game archives before the base game's. The remaining limitations are the ones
listed in `COMPATIBILITY.md` and the handoff below.
Round 039 ports more of skirmish, containers, AI, special powers and damage
without claiming a new milestone: a skirmish gate parameterized by human and
AI faction and by map, with setup coverage for five stock maps; assault
transports taking move-to-position, move-to-object and follow-path orders with
the retail non-AI reset (attack-move remains unported; attack-object and idle
still take the generic paths without it); team garrisoning of an Internet
Center through `getContainMax`/`getContainCount`; `DOZER_CONSTRUCT` at a
position through `BuildAssistant::buildObjectNow` (a dozer takes its construct
task, other constructors instantiate it at once with a structure staying under
construction); the neutron
missile's slow-death blast and scorch rings with their die and update
dispatch; a turret's aim and fire at a fixed position, including linked
all-slot fire that keeps an undetected defector hidden; an attack-wave
regression test for the stock skirmish scripts; the retail rejection of dozer
bridge repair; the `StatusDamageHelper` and object-status side effects (the
`STATUS` damage arm itself still stops); bridge-layer reclassification
returning its cell infos with Winding River entry-path coverage;
missile-launcher doors and the Baikonur detonation; `ObjectCreationUpgrade` and
`WeaponBonusUpgrade`; and garrison `InitialRoster` creation. The remaining
limitations are the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 040 ports more of weapons, AI, crates and aircraft without claiming a
new milestone: leech-range weapons and their object-CRC byte; the out-of-ammo
weapon damage estimate; power-plant sabotage's timed outage through
`Player::update` and the power-plant, internet-center, military-factory and
supply-dropzone sabotage crates; `SUPPLY_SOURCE_ATTACKED` and the power script
conditions reading an active sabotage; `FS_AIRFIELD` combat drops; smart-bomb
target homing and its frame dispatch; the manual particle-cannon retargeting
helper; and `AISkirmishPlayer::checkBridges` as a building block with its
waypoint and dozer repair path. The remaining limitations are the ones listed
in `COMPATIBILITY.md` and the handoff below.
Round 041 ports more of campaigns, saves and serialization without claiming a
new milestone: `CampaignManager` runtime selection (`set_campaign`,
`set_campaign_and_mission`, `goto_next_mission`, mission numbering, victory
and rank points); the campaign start assembly in `start_campaign_game`
(observer, validation, team-factory reset, `PlayerList::new_game`, the
side-to-player script engine and `VICTORY_NOBUILDINGS`); challenge
locked-general filtering in `place_challenge_network_buildings`; the challenge
`ThePlayer`/`teamThePlayer` script aliases and enemy fallback; the engine-core
`XferSave`/`XferLoad` field, block, string and STL primitives; the save-game
container with `GameState`, `GameStateMap` and `SkirmishGameInfo`/`Money`; and
`TeamFactory`, `PartitionManager` and `TunnelTracker` xfer. The campaign start
is still not called by production `startNewGame`, and no real `.sav` corpus is
present, so whole-save compatibility is not proven. The remaining limitations
are the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 042 ports more of movement, attacks and creation lists without claiming
a new milestone: a jet entering an airfield through `JetAIUpdate::privateEnter`
and `doLandingCommand` (parking reservation, the old airfield's space given up,
the producer handover and a helipad unit's landing spot); assault transports
entering heal pads and moving out of the way; a player's, continue-range and
airborne attacks on a position, with `getMinimumAttackRange`'s quarter-cell
rationalization and the player-source legality of
`getAbleToAttackSpecificObject`; jets and Chinooks told to face something; and
object creation lists' spread formations, delayed delivery starts and
containers other than parachutes. An assault transport's attack move and a
missile's approach still stop by name. The remaining limitations are the ones
listed in `COMPATIBILITY.md` and the handoff below.
Round 043 ports more of skirmish script actions, weapons, crates, special
powers and damage without claiming a new milestone: `SKIRMISH_FOLLOW_APPROACH_PATH`
now runs `AISkirmishPlayer::check_bridges` over the waypoint chain, and
`NAMED_FIRE_SPECIAL_POWER_AT_NAMED`, `TEAM_GUARD_SUPPLY_CENTER` and
`NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH` dispatch through the
real script engine; deploying and disarming shots for weapon sets, module
weapons and temporary weapons, a module's weapon launching its projectile,
the no-interface projectile placement and a firing object's special-power
completion; hijackers and car bombs for a player without a default team (the
neutral-player stand-in) and hijacking a target without an AI; special powers
at a location or using waypoints, `FireWeaponPower` ordering every turret, an
OCL delivered by its owner object, and body damage callbacks; spawners leaving
through their contain without rider-exit side effects; campaign conditions
(including `HAS_FINISHED_VIDEO`, deliberately true headless) and challenge
relationships. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Round 044 ports more of container death, bridge repair, passenger fire and
physics without claiming a new milestone: `OpenContain`/`MobNexusContain`
`onDie` (damage share, rider removal, nexus exit traits and scatter) and
maker-owned crate teams; an AI player's structure-repair queue, its
once-a-second `updateBridgeRepair` with the queued-dozer production handoff
(only a supply-truck-AI dozer on a non-gatherer order takes it), and
`checkBridges` routing into it; a subdued garrison denying passenger fire,
Internet Center riders exiting and being removed as a transport's, and
`processDamageToContained` across every ported container list;
assault-transport members from any container with the pointless attack
idling it and its riders; railed transports without a path end; and
slope-aligned physics with the integer-RNG shock spin. `can_repair_object`
still refuses bridge and bridge-tower repair, and a plain
`OpenContain`/`MobNexusContain` still keeps no contain list, so deleting one
with riders while its die mux does not apply stops by name. The remaining
limitations are the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 045 ports more of the frame loop, projectiles, slow death, special
abilities, stealth and command buttons without claiming a new milestone:
`EMPUpdate` now updates in the frame loop (its start-fade disable attack and
death at the life frame), while `OpenContain`, `MobNexusContain`,
`ProneUpdate`, `FloatUpdate` away from water and a moving `WaveGuideUpdate`
kept explicit stops; projectile interfaces answer `projectileGetLauncherID`
(`INVALID_ID` before launch, and a lost launcher gives the damage no source),
a dumb projectile asks its detonation weapon's collide mask and stops by name
when there is none, and projectile collisions bypass the generic collision
force; all twelve `SpecialPowerType`s named by `SpecialAbilityUpdate`'s
switches are ported, with the booby-trap, timed-charge and remote-charge
hidden-target aborts; the `UseRiderStealth` fallback to the object's own delay
and reveal order when its first rider has no `StealthUpdate`; the battle bus's
first-death integer shock spin; and the `SELL` and no-target `FIRE_WEAPON`
command buttons (hack buttons were still stops then). The remaining limitations
are the ones listed in `COMPATIBILITY.md` and the handoff below.
Round 046 ports more of movement, weapons, delivery, animation and carrier
runways without claiming a new milestone: an `OBJECT_STATUS_IMMOBILE`
move-to, attack-move-to, enter, follow-path or follow-waypoint-path and an
empty follow path fail to `AI_IDLE` (other internal-move states still stop
by name), `AI_DEAD`'s exit is a no-op, locked reinforcement transports ignore
base orders, and an assault transport runs the base attack-move and follow
states; a projectile's approach keeps its locomotor's precise height until
it exits, in both the object and fixed-position forms, and an `AI_HUNT`
computer now chases airborne aircraft; a delivered visible neutron missile
fires in place and destroys itself on its first update; `FireWeaponCollide`
fires a persistent self-reloading weapon with assistance and barrel rotation,
fires nothing without a `CollideWeapon` (where the original crashes), and
fake-building sabotage deals maximum health as unresistable, detonated
damage; compressed and morph animations pose with the retail `WWMath`
`Fast_Slerp` tables; and a short carrier runway row uses the carrier's
transform (a port choice where the original reads past the list). The
remaining limitations are the ones listed in `COMPATIBILITY.md` and the
handoff below.
Round 047 ports more of nuclear missiles, delivery tracking, object creation,
spawners, weapons and damage without claiming a new milestone:
`NeutronMissileUpdate`'s launch, attach, flight, detonation and slow-death
handoff, with its flight state created with the module and treated as an
invariant; `DeliverPayload` gives each payload entry's first payload and put-in
container in the first formation member the primary as
`SpecialPowerCompletionDie` creator and later ones `INVALID_ID`; a
`CreateObject` nugget's
`ContainInsideSourceObject` contains what the source accepts and destroys the
rest, `DiesOnBadLand` reads its own layer's cell, and the `Floating`
disposition was an explicit stop; a spawner with no exit retries later, a
spawner's open-contain exit cycles `ExitStart01`/`ExitEnd01` onward, a missing
or unknown spawn template is invalid data, and a slave going prone was not yet
ported; a weapon's unknown `ProjectileObject` fires as one without a
projectile, and a historic bonus with no live source fires nothing and clears
its list while the triggering blow lands; the 26 stock damage modules' state
and healing callbacks are audited, with `HelixContain`'s still stopping and
status damage still unported; and opt-in `campaign_headless_gate.rs` and
`skirmish_headless_gate.rs` gates add campaign and General's Challenge maps,
difficulty, frame and `IRON_DUNES_AI_FACTIONS` free-for-all coverage. The
remaining limitations are the ones listed in `COMPATIBILITY.md` and the
handoff below.
Round 048 ports more of pathfinding, collision, victory, module state and
Helix containment without claiming a new milestone: the ground-path width
check reads each cell's own layer and keeps a bridge entry node (a six-wide
group path at a four-wide entry), movement-terrain checks and
`fixInvalidPosition` use the object's layer, and `blockedBy` treats a unit
as moving when its locomotor goal is not `NONE`; victory tracking returns
outside a multiplayer game (`RecorderClass::isMultiplayer` false for
single-player and shell, plus a local slot or observer), and a new
`start_challenge_game` keeps the map's authored teams so an opponent's
`originalOwner` resolves to that opponent; `GrantStealthBehavior`,
`WeaponBonusUpdate` with its temporary helper, `OverchargeBehavior` and
`ProneUpdate` update through the frame loop with state in `ModuleState`; a
Helix designates a carried portable structure, moves it with itself,
returns it from `friend_getRider`, kills it on death and clears the
designation on removal. The accepted `Tournament Desert` America
12,000-frame trace has `_LAUNCH_ATTACK1` at 5457, first AI attack at 9165,
the human command center destroyed at 9651 and end frame 9650 (from the
`blockedBy` change); the China and GLA runs first attack at 7239 and 9927
with no end, and Golden Oasis ends in victory at 8052. Making a Helix
`PayloadTemplateName` still stops by name. The remaining limitations are
the ones listed in `COMPATIBILITY.md` and the handoff below.
Rounds 049 and 051 port more of scripts, terrain, garrisons and geometry
without claiming a new milestone: `WATER_CHANGE_HEIGHT` and
`WATER_CHANGE_HEIGHT_OVER_TIME` set whole-unit water-area heights or the
grid transform, reclassify the pathfinder map in place and damage what a
rising table floods, with `TerrainLogic::update` stepping queued tables after
the script engine; `LOCALDEFEAT`, `PLAYER_REPAIR_NAMED_STRUCTURE` and
`NAMED_SET_EVAC_LEFT_OR_RIGHT` dispatch, the last storing a garrison's evac
disposition so its riders leave from a random pocket to one side;
`DynamicGeometryInfoUpdate` and its firestorm subclass grow, reverse and
burn through the frame loop, clearing `MD_USA03`'s frame-735 stop; and a
Helix's carried portable structure follows its damage state.
`CAMERA_MOD_FREEZE_TIME` stops by name, since its logic freeze needs the
view's camera-path timing. The remaining limitations are the ones listed in
`COMPATIBILITY.md` and the handoff below.
Rounds 050 and 052 finish wave 050's damage, AI and containment pieces
without claiming a new milestone: `DAMAGE_STATUS` sets the weapon's status
for its duration through each object's `StatusDamageHelper`; an assault
transport's deploying shot names its designated target, and
`AssaultTransportAIUpdate` sends healthy members out to attack it, calls
wounded ones back to be healed, resets on outside commands and hands its
order to its members when it dies; a hijacker rides in an ejecting vehicle
through `HijackerUpdate` and is ejected, by parachute when airborne, when
the vehicle dies; a Helix makes its `PayloadTemplateName`s; and a bike's
new rider replaces the old one by instant evacuation. The `MD_USA01`,
`MD_CHI01` and `MD_GLA01` gates ran 9,000 frames with no stop. The
remaining limitations are the ones listed in `COMPATIBILITY.md` and the
handoff below.
Round 053 ports more of spy vision, floating, containment, jets, movement,
bodies, physics and special abilities without claiming a new milestone:
`SpyVisionUpdate` activates from its special power or a `NeedsUpgrade`
upgrade, marks targets as spied so a moving target carries the reveal,
handles capture, deletion and a disabled edge, and internet-center sabotage
disables every center's update; `FloatUpdate` snaps an enabled object to the
water height at its point and uses zero with no water handle;
`addOrRemoveObjFromWorld` recursively moves only the contained objects a
container does not enclose, and a combat bike and its hero rider exchange
the secondary weapon's next-shot stats; a deck-height jet from a land
airfield fails its hangar taxi to idle while its parking taxi remains an
explicit stop for EA's uninitialised point, and the locomotor position move
uses the upstream default for `LOCO_OTHER`; a flight deck handles its own
move command, a failed enter runs its state exit and a failed move out of
the way clears its temporary state; `TransitionDamageFX` aims at the
state-changing hit's source, `ProneUpdate` goes prone from its slaver's
damage, physics' `getMass()` sums every contained item's mass, and
`SpecialAbilityUpdate` removes charges that do not persist when their owner
dies; a hack button without `HackInternetAIUpdate` clears the machine
instead of stopping, a delivery craft's riders wait or leave per
`getAiFreeToExit`, a combat drop without a rope template proceeds, leech
range skips the attack state's range and view checks
and is cleared on attack exit, and the two `TEAM_WAIT_FOR_NOT_CONTAINED_*`
actions are release no-ops where retail only debug-crashes. The `GC_`
challenge gate now follows retail's single-occupied-slot challenge start
instead of `prepare_for_mp_or_skirmish`. All 15 `MD_` campaign maps and all
9 `GC_` maps run 9,000 frames with no stop at normal difficulty;
`MD_CHI04`'s idle defeat and `MD_GLA04`'s idle victory are authored
map-script outcomes. A four-player free-for-all with US, China and GLA AIs
runs 20,000 frames with no stop on Golden Oasis, Fallen Empire and Homeland
Alliance. The assault transport's initial payload joins as a new member only
for a frame-0 registration, matching retail's update-heap order.
`CAMERA_MOD_FREEZE_TIME` and a vertical bridge plane remain explicit stops.
Round 054 ports more of the AI, update modules, water and aircraft without
claiming a new milestone: `HackInternetAIUpdate`'s unpacking, hacking and
packing states with their varied durations, fast contained cash delay,
veterancy cash fall-through and pending-command pack/replay, including the
Internet Center's automatic hack and the idle order on subdual and re-hack
order on recovery; `LeafletDropBehavior`'s one-shot flag, delayed
sleep and disable attack on update and death; `TensileFormationUpdate`'s
disabled-until-damaged links in the partition's record-low iterator order,
slope inertia and 300-frame rubble collapse; `WaveGuideUpdate`'s
`WaveGuide1` path, 64-point front and retail absolute-point flooding, bridge
replacement and deletion, with the logic-side water grid now taking the
wave's velocity and the bridge layers renumbered after a deletion;
`SpectreGunshipDeploymentUpdate`'s intended-power walk and gunship creation
and `SpectreGunshipUpdate`'s insertion, orbit, gattling and howitzer fire
and departure; and jet and Chinook face orders kept pending through
take-off, landing, a combat drop or a parked jet's and grounded Chinook's
take-off, then replayed through the derived `aiDoCommand`. The remaining
limitations are the ones listed in `COMPATIBILITY.md` and the handoff below.
The 2026-11-16/17 wave closed the 1.04 corpus (Golden now matches to its
end) and both earlier ShockWave leads (w1, w2), and added crafted batches 6,
7, 8 and 9 for stock and batches 12, 13 and 14 for ShockWave. Its fixes are
COMPATIBILITY notes 357-398: guard orders that clear a retaliating machine, the AI's two guard
target slots, a busy ally that blocks a building site, a state change that
cancels its update's sleep, an Overlord rider's enclosure check, retail's
term order in `FROM_CENTER_3D` distances and turret fire points, an enter
whose move fails, a delivery jet's strafe point, a tunnel guard that never
refreshes its nemesis while firing (which completes the stock crafted set),
a forward speed squared on the x87 stack, a scuttled
bike that refuses new riders, an Overlord rider's fire point at x87
precision, a Chinook-AI carrier that idles its rider first, a transport rider's
position aim that asks its container for range, a sneak attack start that
dies subdued, the burning, continuous-fire and other model conditions a
model-condition audit found missing (they choose fire bones and trigger
redeploys), an airfield's parking spaces rebuilt on load and a spy vision
upgrade kept across saves, nested area searches that share one
visited flag, an upgrade button that a busy production queue
refuses, campaign and challenge starts (difficulty bonuses, the
starting shroud, an observer re-revealed by a border switch, removable fluff
below High detail, power from AI buildings made at once), rider lookups through the rider
index (which also fixed a large slowdown and a snapshot-load bug), and LAN
stages 3-6 and an opt-in mesh (stage 7) with two
false-desync fixes on leaving and quitting and a quit the packet router
passes on. Replays run about twice as fast (x2's 40,000 frames in 25
minutes with a CRC every frame) because loops over every object slot ever
made now walk only the live ones, and `replay --save-at`/`--resume-from`
checkpoints let a hunt rerun only the frames near a divergence;
`tools/save_roundtrip.sh` checks that a save and load continues the game
exactly. Message types with no case in retail's release dispatcher now pass
as they do there. The client gained the
superweapon and aircraft-crash effects, streak trails, jet contrails, status
icons, supply boxes, retail's particle visibility rule, and the headless
retail screenshot comparison, and it now creates an object's particle
systems only once the object is drawn in view, as retail does,
attaches creation-list particle systems, and plays body damage fire, smoke
and DamageFX. Its HUD now matches retail's late-game frames (the general's
rank bar, superweapon timers, "unit under attack" messages, shortcut
borders, deselecting units that enter a building or die), the Load Replay,
Credits and replay-list screens work, and `iron-dunes-viewer asset-sweep`
lists every model, texture and particle system the INI names but the files
lack.

Matching the retail name key count (2,265 after the
Object directory) also needs the keys allocated outside these files in
between:
the audio settings, the community `syncNameKeyID` names, the function
lexicon and the module factory. Decide separately whether zlib
(one base-game map, `ZL5`) is worth a dependency-free inflate. Keep assets outside
version control; never write into the install.

The 2026-11-17/18 batch (c101) completed the stock crafted set at 67 of 67
(crafted batch 10 now matches: a failed attack-follow path enters its
sub-machine's idle on entry and exit, and a Chinook's transport update prunes
dead wanters, which a save keeps). Crafted batch 11's eight stock replays are
written; their oracle runs are pending. ShockWave crafted replays stay at 26 of 30 (27 after c103).
Stock mission parity went from 0 to 18 of 45 maps matching for 300 frames
(6 of 11 through 3,000) after a map's Locomotor and Science overrides were
read in place and a landmark bridge's corners were summed in 1.04's order;
MD_USA01 now first differs at frame 181 (it was 4), MD_GLA01 matches through
300 frames and MD_USA03_END and MD_USA03_END1 load. Replays run faster again
(rider lookups through the rider index, AI groups found by binary search and
indexed name, weapon and pitch lookups; the worst late ShockWave window fell
from about 120-140 CPU seconds to 53 per 1,600 frames, with every-frame CRC
streams byte-identical). The client's audio reaches retail's request counts for
defector ticks, detector pings, stealth, ejecting pilots, parachutes,
production voices, special-ability sounds and promotions in ShockWave a7; the
listener and range culling of ambient loops is the main open audio gap.
COMPATIBILITY notes 399-404 record the departures.

The 2026-11-18 batch (c102) read a script's 257th and later counters and flags
as slot 0, made a dead transport ignore move-and-evacuate, loaded W3D files
from Data/English/Art/W3D first, and dispatched the pre-game retaliation
message of a `-file` mission start; a cleared wander, repulsor flight or exact
path now runs only its exit, a changed current locomotor has its group
recompute its speed, and HAS_FINISHED_SPEECH and HAS_FINISHED_AUDIO wait for
the event's length. ShockWave crafted stays at 26 of 30: batch 15's a3, a4
and a6 first differ later (6412 to 22341, 4521 to 20939, 7581 to 11131), and
a1, a5, a7 and a8 match. Stock crafted batch 11 has 6 of 8 matching. ShockWave
missions: 14 of 16 match through 300 frames, and 10 through 3,000 frames or
retail's end (GC_Stealth, GC_DemolitionGeneral and GC_LaserGeneral now
match); MD_USA02 first differs at 402, MD_GLA03 at 679, MD_GLAMINI at 766,
MD_USAMINI at 544 and Training01 at 164. The client's audio listener is
now documented (the oracle hears from the origin), helicopter crash,
disable, radar and stealth sounds reach it, crushers topple trees, a bunker
buster plays its crash-through FX, and rally and waypoint nodes draw
retail's models. COMPATIBILITY notes 405-416 record the departures. Gate:
3,303 release tests, 109 replays in the sweep, 0 corpus mismatches.

The 2026-11-18 batch (c103) made an attack's exit clear the AI machine's goal
object (a tunnel guard that gave up an attack forgot its tunnel; found by
ShockWave a6 and stock p1) and made Object::setTeam give a dead or observing
player's team the neutral one (stock p3). ShockWave crafted is now 27 of 30:
a6 matches, and a3 (22341), a4 (20939) and a2 (18601) remain; a3 differs only
in the pathfinder's cumulative cell count. Stock crafted batch 11 has 7 of 8
matching: p3 matches and p1 first differs at 22283 (a supply Chinook still
carries a passenger when retail has none). The client's tree buffer now sounds
ToppleFX and BounceFX in audio-render, watch3d and play (play one logic frame
late), and crates record their pickup, ExecuteFX and sabotage sounds. COMPATIBILITY
notes 417-419 record the departures. Gate: 3,308 release tests, 104 replays in
the sweep, 0 corpus mismatches.

The 2026-11-18 batch (c104) moved stock mission parity from 18 to 43 of 45
maps matching for 300 frames, and 17 of the 28 maps run for 3,000 frames now
match. The flight deck keeps designated orders and launches waves, deck jets
hover at the runway prep, a stored force attack stays one, a permanent
waypoint reveal reads its name from the right parameter, the local player's
retaliation post reaches the command list once input is enabled, NAMED_EXIT_ALL
lands a Chinook first, the pathfinder's extent is the active boundary's, a
template equals its map.ini override, a squad attack picks only living
victims, and a Chinook counts a rider deleted on its way in until its
container prunes it. Stock crafted batch 12 has 4 of the 7 replays with retail
CRCs matching, and ShockWave batch 16 has 2 of 4 (29 of 34 in all). The client
releases quiet 3D sounds, keeps dying units' sounds, plays logic-side flashes
and draws particle systems with no Priority (ShockWave's ERA tank-struck smoke
and sparks). COMPATIBILITY notes 420-432 record the departures. Gate: 3,324
release tests, 120 replays in the sweep, 0 corpus mismatches.

The 2026-11-18 batch (c105) completed stock crafted batch 11 (75 of 75 in
batches 1-11): a docking supply truck wants again only when it is available for
supplying, so a Chinook still carrying a rider stays docked (p1). A player's
attack move clips its goal into the map (batch 12 r4), the logic reads the
newest map.ini AIData override (MD_CHI02 matches through 3,000 frames), and a
structure's footprint reads its cached height above its own layer (ShockWave
a3, and a2 with it). ShockWave crafted is 34 of 38 with batch 16's eight
replays, and stock batch 12 is 5 of 8. The client's asset sweep now covers
textures, terrain, audio, particles, roads, mapped images, maps and W3D chunks;
linear offset texture mappers scroll, and Zlib-wrapped maps (Woodcrest Circle)
load. COMPATIBILITY notes 433-437 record the departures. Gate: 3,333 release
tests, 120 replays in the sweep, 0 corpus mismatches.

The 2026-11-18 batch (c106) brought every stock mission map to a match
through 3,000 frames: an exact waypoint path's own move goal stays zero (a
script-deleted follower's costly path request fills the queue as retail's
does), a parachute counts its rider so PLAYER_KILL drops it before the chute,
a chute keeps its rider above the rider's own layer, and a map's rank level
limit is at least 1. Stock crafted batch 12 matches 8 of 8 (83 of 83 in all): a
dying jet circles while its cached height is above the terrain, a
parachute's damping reads the rider's own layer, and a climbing infantryman's
probe divides by the root. The client honours W3D texture infos (mip levels,
NO_LOD, clamps), draws the grid and edge texture mappers, and scrolls tank
treads as units drive and turn. COMPATIBILITY notes 438-446 record the
departures. Gate: 3,347 release tests, 120 replays in the sweep, 0 corpus
mismatches.

The 2026-11-18 batch (c107) completed ShockWave crafted batch 15 and most of
batch 16: a hive's slave given the hive's damage takes its shock wave, a
turret rider's turn keeps retail's +0.0 matrix entries (a4, 45,000 frames),
a V1 strike's bomb is fired as a missile, braking holds only a projectile's
height, and a unit turned away by a full transport keeps heading for it (b1,
b4). A computer player's sleeping unit ignores hunt and attack orders
(ShockWave Training01 matches to retail's end). ShockWave crafted is 42 of the
43 with retail CRCs, with batch 17 started; stock crafted batch 13 has 6 of 7.
The client fades a 3D sound's volume over its range as 1.04 does, so a
Chinook's ambient loop is requested on retail's frames. The install tests
count Woodcrest Circle. COMPATIBILITY notes 447-451 record the departures.
Gate: 3,354 release tests, 136 replays in the sweep, 0 corpus mismatches.

The 2026-11-18 batches c108 and c109 (gated together) brought every stock
and ShockWave mission map to a match through 10,000 frames: a brownout an
object's own power brings in its constructor pauses none of its special powers
(MD_CHI05_Intro's particle cannon), and a computer player's sleeping unit
ignores hunt, guard, attack, exit, rappel and tunnel-guard orders. A game's
difficulty now reaches its computer players, and the mission check starts at
any difficulty or as a General's Challenge. ShockWave crafted is 52 of 54 with
batches 17 and 18; stock crafted batch 13 is 6 of 8. The client draws
firestorms (particle systems, FX list and scorch), shows a China command
center's radar tower, plays no FX for an object on no partition cell, and the
retail screenshot tool keeps retail's particles at full detail under Wine.
`tools/ci_local.sh` now locks its target dir after two overlapping runs broke
a gate. COMPATIBILITY notes 452-459 record the departures. Gate: 3,362
release tests, 144 replays in the sweep, 0 corpus mismatches.

Release lane (stage 7): `tools/package.sh` embeds a version (the workspace
version and the commit, printed for `--version`) and writes
`iron-dunes-<version>-{linux,windows.exe}` with `SHA256SUMS`. Two clean
builds are byte-identical (paths remapped, no PE link time). `--no-pack`
builds programs that hold no game files: with no `IRON_DUNES_INSTALL` they
search the Steam libraries and, on Windows, the retail registry key. The
Windows package under Proton's Wine passes `context-test`, takes headless
shell and game screenshots, and gives every-frame CRCs identical to the Linux
build on a 1.04 corpus replay (8,027 frames). RELEASING.md describes cutting a
release.

The 2026-11-18 batch (c110-c111) made every stock crafted replay match (99 of
99): a sphere sliced just past its edge touches a box, as retail's x87
compares take a NaN radius as inside (s7), and launch offsets, parking places,
spawn points and combat-drop bones go to world space on the x87 as
convertBonePosToWorldPos does, rounding only at the store (s8). A path cost
that runs out of cell infos leaves its open and closed lists, as checkPathCost
does (ShockWave b7 moves from 19856 to 21525). ShockWave crafted batch 19 and
stock batch 14 (surrender, transfer, observer and 90,000-frame games) match
with no change. A turret-pivot rule that fixed ShockWave c4 broke y1 and was
reverted; the right rule is being found. PERF3 and PERF4 made replays about
1.5-3x faster with every CRC unchanged (the gate went from about 2h20 to 33
min), packages are versioned and reproducible, and the Windows package
matches the Linux build's CRCs under wine. Long LAN bot games (2-8 peers,
lossy links, rejoins) showed no desync. COMPATIBILITY notes 460-462 record the
departures. Gate: 3,370 release tests, 160 replays in the sweep, 0 corpus
mismatches.

The 2026-11-18 batch (c113) made LAN rejoin load a survivor's snapshot (note
468): the rejoiner checks length, hash and logic CRC, falls back to replaying
the log if a check fails, and the longest stall in the soak fell from 8.9, 27
and 46 s to about 3 s. It also fixed the supply recount for Easy and Hard AIs
(note 467) and the client's scorch buffers (note 466).

The 2026-11-18 batch (c112) brought ShockWave crafted to 61 of 62: a turret
rider with no launch transform turns about the last draw module's turret
position, and power plant rods set POWER_PLANT_UPGRADING and
POWER_PLANT_UPGRADED on the drawable, so an armour-upgraded Emperor's rider
uses its upgraded model's turret bone (batch 18 c4 matches, and batch 13 y1
keeps matching). The map's scorch objects now lay their marks, and the LAN
soak accepts a game that ended in an agreed victory. COMPATIBILITY notes
463-465 record the departures. Gate: 3,376 release tests, 160 replays in the
sweep, 0 corpus mismatches.

The 2026-11-18 batch (c114) was a client and release batch. A 32-scene retail
screenshot survey (22 stock, 10 ShockWave; SSIM with the HUD masked) scored
most scenes at or above 0.92. Infantry are now lit by the global lights
scaled by InfantryLight<time>Scale (note 469), and snow and rain fall on maps
whose map.ini enables weather (note 470). The two ShockWave scenes far below
the rest (wy3 0.278, wb4 0.260) were the screenshot harness's start camera:
with the oracle's logged pivot the eye stands MaxCameraHeight above it, and
they now score 0.953 and 0.904 (note 474). A 20-screen shell survey scored
most screens 0.98-0.996 and led to the main-menu transitions, Skirmish.ini,
the options detail combo, the score screen and the load screens (notes
471-473). The first run is now the game: the bare program plays, a missing
install says where it looked, a panic writes a crash report, and
docs/TESTING.md is the playtester checklist (note 475). A deleted object's
slot gives its modules and debris back to the allocator, which cut a
ShockWave 20,000-frame logic run's peak memory from 1,476 to 896 MB without
changing any CRC. The long client soak ran a stock 8-player observer game for
66.7 game-minutes (119,991 frames) with no panic and memory levelling at
about 870 MB, and six skirmishes saved, loaded and exited back to the main
menu without build-up. ShockWave memory growth remains: dead object slots are
never reused (458,623 slots at frame 20,000 with 1,952 live, 1,008 bytes
each), and a ShockWave observer game grew to 6 GB in 35 minutes before the
fix; slot reuse or boxing the cold fields is being worked on and needs a
parity sweep. Still open from the survey: big additive explosion cores are
dimmer than retail's, white sticks at a building under construction (n2) and
the Scorpion's muzzle flash orientation (m3).

The 2026-11-18 batch (c115) halved the memory of long ShockWave games
(PERF5's block-slot object list: 910 MB to 450 MB at frame 20000, every CRC
bit-identical), and posed the fire effects, lasers and bone particles of
turreted units at the turret's angle, so the glow sits at the muzzle (CL54;
screenshot comparison now renders SHOT_LAG = 1 frame early, note 477). The
client's load screen (stage-driven progress, waits for the resolved game),
score screen reveal, WindowTransitions styles, map select (user maps,
previews, 0.862 to 0.951) and SkirmishStats.ini honors came in (CL55-CL56;
notes 478-481), with the load screen scored 0.147 to 0.758. LAN rejoin got
three fixes (LAN3, LAN4; notes 476, 482, 483): the survivor holds a rejoin
until it is stuck on no count of the dead process, the survivors agree the
rejoin point (the router-death rejoin desync is gone: 0 of 60 in the harness,
from 12-34 of 60), and snapshots are sent DEFLATE-compressed under protocol v3
(4-7 MB as 0.3-0.55 MB). Rejoin stalls in long games are about 6-9 s on a VPN
and 17-21 s on the lossy 256 kbit/s link, down from 20-113 s.

c116 (audio parity, PERF6, shell timing; notes 484-487): audio parity came in
four windows. Sound-request differences against retail's `addAudioEvent` log
fell from 1208 to 371 on a stock 8-player game and from 4112 to 2739 on a
corpus window (most of the rest is a headless-listener artifact:
MigAmbientLoop, plus map ambients started at `--from`). The sounds added are
the truck powerslide and landing sounds, the hacker's per-unit pack, unpack
and cash-ping sounds, the nuke cannon's deploy and undeploy, rapid-fire and
supplies-depleted voices, the bunker buster's detonation FX, the missile
silo's door FX and audio, and the superweapon-launched EVA lines; the
turret's continuous-fire frame is now a saved field in retail's slot (saves
change, CRCs do not). PERF6 (FNV hashing, a flat ID table, in-place rider
scans, 48-byte path cells and the sleepy heap's single priority read) won
back PERF5's cost: frames run about 1% faster than before PERF5 and memory
is about 442 MB, with no observable change. The shell's scripted clicks now go
down and come up four passes later as retail's do, and the credits wait for
the main menu's shutdown transition (credits screen 0.888 to 0.929 SSIM).

The first end-to-end mixed games with retail (LAN6) ran the retail
oracle and the port on a private two-host network, headless
(`tools/lan_retail_mixed.sh`). Retail hosting with the port joining already
worked: the port chose the Retail profile, and the 31 CRC frames of a
3,125-frame game agreed on both sides. A port host refused a retail joiner
with retail's "mismatch" join failure, since its build checksum check took
retail's checksums for a different Iron Dunes build. A joiner without a
capability block now skips that check, and the reverse game played 3,131
frames with all 31 CRC frames agreeing. The Steam Game.dat cannot run without
Steam, so the oracle stands in for it; docs/TESTING.md has the two-machine
recipe for the real exe.

c117 (LAN5, PERF7, PERF8, in-game HUD; notes 488-491): LAN5 lets a rejoiner
download the snapshot while its map loads and choose between the snapshot and
re-simulating the log by measured times (rejoin protocol 4). Early-game
rejoins on lossy links now stall 3.6-4.2 s, down from LAN4's 8.9-11.7 s; long
games keep LAN4's times (35 of 35 soak rows ok, no desyncs). PERF7 (the line
walk's cell memo, the sleepy heap's priority copies, interface bits for
contain and collide modules) and PERF8 (target scans visit only the occupied
cells, in the radius offsets' order) together run about 7-12% fewer cycles on
ShockWave 8-player, with CRCs, saves and save/resume round trips bit-identical.
The in-game HUD survey scored 12 shots at 0.994-1.000 HUD SSIM, ShockWave 1.000
with the classic-cameo profile, and fixed unbuildable build buttons (now hidden),
the missing veterancy chevron on the portrait, radar indicator colours and the
CONTROLBARARROW transition.

c118 (patchPath, build buttons, tooltips, PERF9; notes 492-493): a patch
that runs out of cell infos now leaves its start cell open, as retail's
`patchPath` does (the open item in note 460 is closed). The logic's
`command_availability` hides build buttons by the exact getBuildable test,
replacing the viewer approximation of note 489. Tooltips are
ControlBarPopupDescription.wnd as populateBuildTooltipLayout fills it, with
the TOOLTIPDELAY wait, the hotkey colour, no build time and the replay rule
for push buttons, and the bar's own windows have theirs. The in-game HUD
now scores 0.998-1.000 against retail on the base, powers, diplomacy,
tooltip and quit screens. PERF9 is about 5% faster on both 8-player cases
and bit-identical (target/tmp/forkPERF9-results.md).

c119 (pathfinder: stale open lists and the cell info pool; notes 494-495):
two fixes to how a search that runs out of cell infos affects the next one.
An open list joined to an abandoned search's cells is now walked as
`putOnSortedOpenList` walks it, and cell infos now come from a fixed pool
that stale open-list links can reach, with the community build's insertion
and closed-list guards. ShockWave b7 now first differs at 21541 (was
21525), and the port no longer panics at frame 23069 in it: a panic that
players could have hit in long ShockWave games. The community build's
crash-fixed pathfinder fallback (`s_useFixedPathfinding`) is ported
(c120). Stock crafted batch 15 adds 8 replays, all matching
retail: every stock general against a new 1v1 opponent, and a 90,000-frame
Tank v Laser game (107 of 107).

c120 (pathfinder failover and stealth detectors; notes 496-497): the
pathfinder now switches to the community build's crash-fixed pathfinding
where retail would dereference a cell without an info, as the oracle does,
and does not panic where both would crash. The world snapshot chunk is
version 3; older saves load but may lose per-cell obstacle bits. ShockWave
b7 now matches to its end (35000), so batches 5-19 are 62 of 62. A stealth
detector now finds objects through the partition's cells, so one registered
this frame waits for the next look. ShockWave crafted batch 20 (8 replays)
has 7 matching to the end, and e3 matches to frame 34743.

c121 (pathfinder speed and audio gaps; note 498): the pathfinder's line walk
remembers each ground cell's verdict for a search and the info pool reads its
free list's next link early. A late 8-player ShockWave game (frames 20000 to
21000) runs about 7% faster, bit-identical (every-frame CRCs and saves
unchanged); a stock 8-player window is neutral. Debris draws now play their
FXFinal on landing (ShockWave TechnicalBodyfall 11/11 against retail),
minefields play their generation FX and neutron missiles their activation FX
as logic events (ExplosionClusterMine, ExplosionNeutron now match). The
pathfinder failover message shows in game, and the control bar is dirtied when
any player's building completes.

c122 (MD_USA02 and client audio/UI; notes 191, 499-501): a command that clears
a Chinook's head-off-map leg keeps its RIDER8 status, and a wander's next leg
starts its move. Stock and ShockWave MD_USA02 now match to retail's end (were
15595 and 15568), and MD_USA04 matches to 30002. Counting conditions resolve
their templates without building a list per call. Shell text draws bold
fonts bold and centres static text by block (load screen SSIM 0.964 to
0.994), disguised enemies show their disguise in portrait and tooltip, and
the radar hears each hit in damage order (stock t7 RedGuardVoiceBaseAttack
1/1). audio-render now runs the client draws windowed (ShockWave c6
RocketBuggyLand 4/4, RocketBuggyPowerslide 28/28). Gate: 3,482 release
tests pass, the 10 corpus replays are unchanged, the matrix has 62 runs
without a stop plus the known Hovercraft map error. The crafted sweep adds
ShockWave batch 21 f5, f6 and f8 matching to the end and f7 first differing
at 4387; no earlier first mismatch anywhere.

c123 (ShockWave batch 20 e3, batch 21 f3 and f7; notes 502-504): a stunned
object killed by its bounce dies with the matrix handleBounce rolled it to
(ShockWave batch 20 e3 now matches to its end, so batch 20 is 8 of 8). A
slope-sticking object over a wall stands on the wall, and a collision asks a
landed Chinook's idleness as of now: f3's first mismatch moves from 10578 to
34028 and f7 matches to its end (batch 21 is 7 of 8). A port-only secret
unit, Tectonyx, comes to a game on thirty quick clicks at one spot (note 504,
a deliberate departure; replays without a summon are unchanged). Gate: 3,492
release tests pass, the 10 corpus replays are unchanged, the matrix has 62
runs without a stop plus the known Hovercraft map error. The crafted sweep
(184 replays) improves e3, f3 and f7 as above and has no earlier first
mismatch anywhere.

c124 (PERF11, NP20): f32 sines, cosines and arctangents are evaluated in f64
first and the x87 series runs only where the f64 value is within 2^-36 of an
f32 rounding boundary (under 1 angle in 100), `X87SinCosExt` products are
decided the same way, and a supply search asks a truck's availability once
(PERF11: every-frame CRC streams identical on 26 replays; Golden took 0.84x
and babai 0.70x of the previous time, measured on a loaded machine,
target/tmp/forkPERF11-results.md). NP20: an attack path for a position checks
the view of that position, not the machine's goal (a restoration of the
source's behaviour, added to the attack-path note). Correction: Normal
MD_ShellMap's mismatch at 27014 had already been fixed by SW44 in c123, so on
c124 all 40 Normal missions with an oracle match through 30000 (34 stock, 6
ShockWave); the 7 Normal maps without an oracle (General's Challenge maps)
now have oracles and match to their end. Gate: 3,497 release tests pass (3,483 debug), the 10 corpus replays are unchanged, the matrix has 62 runs without a stop plus the known Hovercraft map error. The crafted sweep (184 replays) is identical to the c123 results.

c125 (SW44b, KAIJU3; notes 504 and 505): a parachute puts its chute and rider
bones in the world in `Thing::convertBonePosToWorldPos`'s own summation order
(Transform_Vector inlined with a different add order, each step rounded to f32),
so ShockWave batch 21 f3 matches to its end and batch 21 is 8 of 8 (batches 5-21:
78 of 78). Tectonyx, the port-only secret unit, gets its own model and
textures (11 new files, built into the program through the VFS overlay,
never touching retail names) and an atomic breath: a laser weapon with an 800 ms
wind-up that ends in a mini nuke. Gate: 3,508 release tests pass (3,494 debug),
the 10 corpus replays are unchanged, the matrix has 62 runs without a stop plus
the known Hovercraft map error. The crafted sweep (184 replays) differs from c124
only in sw21craft f3 (34028 -> match).

c126 (KAIJU4; note 504, Stage 3): Tectonyx, the port-only secret unit, breathes
for three seconds in three widening stages (pulse, surge, finale) that chain
through the historic-damage bonus into the mini nuke, rises out of the ground
before it can act (91 held frames, with retail's dirt and rubble effects), and
keeps fighting with Rangers beside the tanks (its breath is now the primary
weapon). Its content is version 2, so its LAN capability moves from bit 4 to
bit 5 and bit 4 stays unused. Gate: 3,511 release tests pass, the 10 corpus
replays are unchanged, the matrix has 62 runs without a stop plus the known
Hovercraft map error. The crafted sweep (184 replays) is identical to c125.

c127 (SW45, NP22; note 506): every bone that `Thing::convertBonePosToWorldPos`
puts in the world (garrison stations and fire points, exit and rope bones,
dock, BoneFX and TransitionDamageFX positions, helicopter blades, delivered
payloads, helipad and flight-deck bones) now sums in that function's own order,
as the parachute did in c125; only a tilted object can differ, so no replay
moves (sticky bomb and wave guide use other transforms and are unverified).
NP22: on Normal all 45 stock and 7 ShockWave missions (52) match retail to the
mission's end or to frame 60,000, including the 7 General's Challenge maps that
had no oracle; Hard and Easy through 3,000 stay 45 of 45. Gate: 3,512 release
tests pass (3,498 debug), the 10 corpus replays are unchanged, the matrix has 62
runs without a stop plus the known Hovercraft map error. The crafted sweep (184
replays) is identical to c126.

c128 (CL65, PERF12; notes 507, 508): the client draws a disguised object (a
bomb truck disguised as a dozer, say) as its disguise, as retail's
`changeVisualDisguise` does, in the disguise's player's colour for an active
enemy viewer and in its own colour for everyone else; the control bar's
tooltip repopulates on more of the logic's `markUIDirty` calls (addScience,
onCapture, the local player's upgrades, a destroyed special-power object). Two
new render-vs-logic checks and a scripted disguise run cover it. PERF12: angle
differences and rotation products take a decided f64 path when it rounds as the
series does, and the sleepy loop no longer allocates module names; results are
identical (every-frame CRCs of the 10 corpus replays and 8 ShockWave runs
unchanged), the 1.04 corpus takes about 0.92x the user time. Gate: 3,518
release tests pass (3,503 debug), the 10 corpus replays are unchanged, the
matrix has 62 runs without a stop plus the known Hovercraft map error. The
crafted sweep (184 replays) is identical to c127.

c129 (AU5, CL66, SW46; notes 509, 510): a looping ambient waiting out its delay
holds no 3D channel (retail's request list), so map ambients no longer fill the
sample cap and refuse every other drawable's ambient; a damage FX list sounds for
a victim destroyed in the same frame. Stock t7 deathvalley windowed audio
requests differ from retail by 19 (was 357), ShockWave c6 headless 15 (was 28);
one BuildingDamage is still a frame early (shroud tested at frame end). Client
visual sweep: propaganda towers play their pulse rings each scan (logged as an FX
event, no CRC change) and ground-aligned particles (poison and radiation puddles,
shockwave rings) draw at retail's size. ShockWave batch 22 (8 hilly maps) matches
retail 8 of 8 with no change needed, so 86 ShockWave crafted replays in batches
5-22 match. Gate: 3,521 release tests pass (3,506 debug), the 10 corpus replays
are unchanged, the matrix has 62 runs without a stop plus the known Hovercraft
map error. The crafted sweep (192 replays) has 8 new sw22craft entries, all
matching.

c130 (CL67, AU6, CL68, SW47; notes 511-514): client visual sweep, second pass.
Model draws hide their HEADLIGHT sub-objects except at night (the pale fans
around China supply trucks); a stealth detector's IR ping makes its ping and
beacon particle systems; the ShockWave and stock `.wak` shoreline waves draw
(W3DWaterTracks; Tournament A beach SSIM 0.859 to 0.927; waves advance per
logic frame, not per drawn frame). Audio: a stealthed firer's fire sound is its
controller's, the logic's FX lists and IR pings test last frame's shroud, and a
sticky bomb ticks; stock t7 deathvalley windowed audio requests differ from
retail by 7 (was 19). SW47 found the sticky-bomb tilt and the wave guide
unreachable in shipped maps (note 513). ShockWave batch 23 (the bot's unit
abilities and forced armies) matches retail 7 of 8; g5 (Demolition v Air Force)
diverges at 18121, a pathfinder search for a ground unit's ability approach to
a helicopter, under investigation, so 93 of 94 ShockWave crafted replays in
batches 5-23 match. Gate: 3,528 release tests pass (3,512 debug), the 10
corpus replays are unchanged, the matrix has 62 runs without a stop plus the
known Hovercraft map error. The crafted sweep (200 replays) has 8 new sw23craft
entries: 7 match, g5 at 18121.

c131 (SW48, NP23; notes 515-516): the last open ShockWave crafted replay and
the Hard and Easy missions. A unit going busy now forgets its state machine's
goal object, position and path (AIStateMachine::clear), so a Saboteur that began
unpacking at a helicopter no longer walks to it when a construction moves it
aside; sw23craft g5 matches to its end (21993 frames), so all 94 ShockWave
crafted replays in batches 5-23 match. An object's stealth is its last
StealthUpdate module (the Stealth General's rebels and Stinger soldiers carry
two), which fixes MD_CHI05_Intro on Hard (11103) and Easy (10975); Hard and Easy
now match for all 45 stock maps and all 7 ShockWave maps to the mission's end or
frame 30000 (was 3000). Gate: 3,530 release tests pass (3,514 debug), the 10
corpus replays are unchanged, the matrix has 62 runs without a stop plus the
known Hovercraft map error. The crafted sweep (200 replays) is unchanged except
sw23craft g5, 18121 to match.

c132 (PKG1, CL69, CL70; notes 517-519): the first playtest on a real Windows PC
and the bugs it found. A packaged program whose copy was cut short (a USB
stick) used to find no pack and silently play the installed stock game; it now
stops with a message giving its size against a whole copy's (port-only, note
517). A full airfield greys its plane build buttons as retail's
getCommandAvailability does, and low power no longer says "insufficient funds"
(only EVA message 0 uses the low-power test; note 519). The standing water
draws through retail's sparkle and noise pixel shader, in the game and the
replay view (note 518; Tournament A beach SSIM 0.927 to 0.949). Client and
packaging only, so no checksum moves. Gate: 3,536 release tests pass (3,520
debug), the 10 corpus replays are unchanged, the matrix has 62 runs without a
stop plus the known Hovercraft map error. The crafted sweep (200 replays) is
unchanged.

c133 (CL71, CL72; notes 520-521): the playtest's draw bugs. A rider its
container shows (the Overlord's Gattling cannon, propaganda tower and bunker, the
Sentinel's upper cannon) is drawn on the container, as W3DDependencyModelDraw
does (note 520). A SMUD particle system is a smudge and draws no particles, which
removes the Microwave Tank's white squares (note 521). Client only, so no
checksum moves. The crafted sweep (200 replays) is unchanged.

c134 (CL74-CL78; notes 522-526): more from the first playtest. The General's
promotion buttons and the special-power shortcut buttons show name, description
and cost tooltips (522). A second game drew the previous game's textures, since
the renderer's sprite and decal bind groups were keyed by a per-game texture
number and never dropped: square shadows, a Guard blob and white blocky
explosions are fixed, and the water sparkle groups are forgotten with them (523).
A fire-weapon button that takes a position or an object tests NEED_TARGET_POS
first, as GUICommandTranslator does, so about 40 ShockWave ground attacks and the
Sentry Drone scanner fire at the ground clicked (524). The Particle Uplink
Cannon's connector bone is searched across all its models and falls back to the
cannon's position, so its beams no longer cross the map (525). The game starts in
borderless fullscreen as retail does, `-win` or `--windowed` asks for a window
and Alt+Enter switches and is remembered (526, port-only). Client only, so no
checksum moves. Gate: 3,548 release tests pass (3,530 debug), the 10 corpus
replays are unchanged, the matrix has 62 runs without a stop plus the known
Hovercraft map error. The crafted sweep (200 replays) is unchanged.

c135 (PERF13; note 527): busy 8-player ShockWave games. AI approach-path searches
(`SKIRMISH_MOVE_TO_APPROACH_PATH`) recomputed each cell's clear width many times
over, 40-85 ms in one action; a per-search cache (never saved, checked against a
fresh walk in debug builds) gives identical results, and on the 20000-frame
twilight FFA8 replay the frames over 33 ms fell from 30 to 15 (max 170 to 77 ms).
The LAN loop's frame-rate sample was two samples (client, logic), reporting about
twice the rate the machine could sustain, so the frame rate never adapted to a
slow peer; each sample is now client plus logic as one `GameEngine::update` is
(`lan-soak --client-cost 1:45`: the rate adapts to 22-24 instead of staying at 30,
restarts 800 to 315, no command waits). New `IRON_DUNES_FRAME_PROFILE` and
`draw-check` client timing. Gate: 3,548 release tests pass (3,530 debug), the 10
corpus replays are unchanged, the matrix has 62 runs without a stop plus the
known Hovercraft map error. The crafted sweep (200 replays) is unchanged.

c136 (CL73, PERF14; notes 528, 529): the skirmish score screen's Tactical Analysis
box now shows the academy's advice. `AcademyStats` is ported (`logic/academy.rs`,
recorded at the retail call sites, no CRC or save change) and one tip is drawn as
`calculateAcademyAdvice` picks it; LAN keeps the box empty and replays and
campaigns hide it, as retail. Ground path searches are about 35% cheaper with
identical results (a fast step along the line to the goal, free-list links in a
separate array cleared on save and load; 2017 ms to 1315 ms in searches over 3,000
cells on the twilight FFA8 replay). Gate: 3,554 release tests pass (3,536 debug),
the 10 corpus replays are unchanged, the matrix has 62 runs without a stop plus the
known Hovercraft map error. The crafted sweep (200 replays) is unchanged, and
`save_roundtrip.sh` (reload and load at frames 3000 and 8000 of the Derky 2v2
replay) is exact.

c137 (KAIJU5-7; note 530): Tectonyx, the port-only secret unit, is now a creature
with its own command set (a targeted Atomic Breath, Tectonic Stomp, Roar and
Burrow, plus Attack Move, Guard and Stop), its own cameos, 12 generated sounds
and Stomp and Roar animations. It stays selectable while burrowed (only
untargetable). Its content is version 3, so the LAN capability is now bit 6
(`CAP_KAIJU = 1 << 6`); every peer must run this build to summon. Gate: 3,560
release tests pass (3,542 debug), the 10 corpus replays are unchanged, the matrix
has 62 runs without a stop plus the known Hovercraft map error. The crafted sweep
(200 replays) is identical to the baseline.

1.0.0 (release candidate, cut from c138; CL79 and PERF15, notes 531-532): the
workspace version is now 1.0.0 and docs/RELEASE_NOTES.md holds the release notes
(what the evidence says, changes since the first playtest, known issues; the
`SHA256SUMS` lines are added when the programs are built, RELEASING.md step 6).
Projected decals sample only their top mip, a texture no file gives is retail's
`MissingTexture` and the window presents opaque. The skirmish AI's group ground
path search checks its goal line cell by cell as retail does (identical results; on
the twilight FFA8 replay the worst logic frame is 31 ms and none passes 33 ms).
The supervisor tags it as v1.0.0 once its programs are built and checked. Gate: 3,563 release tests
pass (3,545 debug), the 10 corpus replays are unchanged, the matrix has 62 runs
without a stop plus the known Hovercraft map error. The crafted sweep (200
replays) is identical to the baseline.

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
