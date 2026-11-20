# Replays and command dispatch

The replay file format, the command list and how each logic message is
dispatched. The notes here start the numbered series that every other topic
file continues.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

## Sources and scope


Sources: `Recorder.cpp`, `Recorder.h`, `MessageStream.h`,
`GameNetwork/NetworkDefs.h`, `GameLogicDispatch.cpp`, `GameLogic.cpp`,
`Player.cpp`, `Squad.cpp`, `AIGroup.cpp`, the production exits,
`FiringTracker.cpp`, `Weapon.cpp`, `WeaponSet.cpp` and `ActiveBody.cpp` from
both pinned trees. The port reads replay headers and command streams, starts
the recorded game from its slots, schedules and dispatches its commands, and
compares the recorded logic CRCs; replay recording and header version/CRC
validation are not ported.

## Numbered notes

### Note 1

The file is the Win32 serialization, not a host-native one: little-endian,
`time_t` 4 bytes, C++ `Bool` 1 byte, `wchar_t` 2 bytes,
`Int`/`Real`/`UnsignedInt`/`ObjectID`/`DrawableID` 4 bytes,
`SYSTEMTIME` 16 bytes, `Coord3D` 12, `ICoord2D` 8 and `IRegion2D` 16.
The community tree makes the 4-byte time explicit (`replay_time_t`)
because newer compilers use a 64-bit `time_t`; the port uses `i32`.

### Note 2

`MAX_SLOTS` is eight, not nine: `NetworkDefs.h` has `MAX_PLAYER = 7` and
`MAX_SLOTS = MAX_PLAYER + 1`. A header therefore stores eight one-byte
`playerDiscons` flags. The comment "1-8 are for players, 9 is a broadcast
con" describes connection numbers, not slot-array entries. The local player
index is accepted from -1 through 7; `atoi` parsing means trailing
non-digits are ignored and an empty string becomes 0.

### Note 3

Header fields in order: `GENREP`, start and end `time_t`, frame duration
`UnsignedInt`, desync and quit-early `Bool`, eight disconnect `Bool`s,
NUL-terminated UTF-16LE replay name, 16-byte `SYSTEMTIME`, UTF-16LE
version string, UTF-16LE build-time string, version number, EXE CRC, INI
CRC, NUL-terminated ASCII game-options string, NUL-terminated ASCII local
player index, then four `Int`s: difficulty, original game mode, rank
points and maximum FPS.

### Note 4

Commands follow as frame (`UnsignedInt`), type (`GameMessage::Type`,
32-bit), player index (`Int`), `UnsignedByte` descriptor count, each
descriptor `(UnsignedByte argument data type, UnsignedByte count)`, then
the values in descriptor order. The port keeps every command, so marker
message types 1000 (`MSG_BEGIN_NETWORK_MESSAGES`) and 27
(`MSG_CLEAR_GAME_DATA`) are present too; `append_frame_commands` keeps
both out of playback (finding 7).

### Note 5

The original `readUnicodeString`/`readAsciiString` can write past their
1,024-element buffers on an unterminated string, and truncated reads can
leave partial values. This port stops at 1,023 units/bytes before the NUL
and returns `InvalidData`, and returns `UnexpectedEof` for a truncated
header or argument. Unknown argument data types that would consume a value
also return `InvalidData`. Valid retail files are unaffected.

### Note 6

`crates/formats/src/game_info.rs` ports `ParseAsciiStringToGameInfo`
(`GameNetwork/GameInfo.cpp:1006-1490`): the eight `GameSlot`s with
retail defaults, human, AI, open and closed states, and the `US`, `M`
(two-hex content mask and portable map path), `MC`, `MS`, `SD`, `C`, `SR`,
`SC` and `O` keys. The AI duplicate-start-position check keeps retail's
bug of comparing the new slot with itself, so duplicates are accepted.
`ReplayHeader::game_info` carries the result (`None` where retail would
reject it), and `parse_replay_strict` rejects as retail does.
`crates/logic/src/replay_slots.rs` ports `checkForDuplicateColors`,
`populateRandomSideAndColor` (including the `seed % 7` wasted draws and
`random(0, 1000) % count`) and `populateRandomStartPosition` (including
the observer slot's inverted free-spot test) from
`reference/ea-GameLogic.cpp:682-1082`. `start_replay_game` (finding 13)
uses both. Header version, EXE CRC and INI CRC matching against the
installation, and replay recording, remain unported. The tests use
the git-ignored 1.04 corpus under `reference/checkouts/GeneralsReplays-src`
when it is present.
6a. Replay maps resolve through `portableMapPathToRealMapPath`
(`SaveGame/GameState.cpp:867-930`): `Maps\` stays under the game's maps,
and `UserData\Maps\` maps to an opt-in, read-only user-data root in
`crates/formats/src/vfs.rs`. `crates/game-data/src/map_cache.rs` scans
loose user maps as `MapCache::loadUserMaps` does
(`reference/ea-MapUtil.cpp:532-742`), keyed by the lowercased full path,
with the player count taken from contiguous `Player_<n>_Start`
waypoints. `crates/logic/src/map_ini.rs` ports `GameLogic::loadMapINI`
(`reference/ea-GameLogic.cpp:2420-2448`): `map.ini`, then `solo.ini`,
with `INI_LOAD_CREATE_OVERRIDES`. Override kinds the game-data loaders
cannot create still stop with an explicit unsupported error. A `map.str`
beside the map is parsed like `GameTextManager::initMapStringFile`
(`reference/ea-GameText.cpp:821-859`, `:1161-1260`): labels, quoted and
multiline strings, escapes, `END`, the wave token and retail's ignored
parse failure. `LoadedMapIni.map_strings` carries the table;
`GameText::set_map_strings` installs it, and `GameText::fetch` then
consults it after the CSF table (`:1285-1290`); the corpus
map `[RANK] Arctic Arena ZH v1` loads its `Object` overrides and map.str.
6b. `crates/logic/src/ai/group.rs` keeps `TheAI`'s group list on
`ObjectList`: ids come from `++m_nextGroupID` starting at 1 and are never
reused, `AIGroup::add` moves an object out of its previous group (an
emptied group is destroyed), and `m_memberListSize` is kept separately
from the member list, as `AIGroup.cpp:170-231` does. Script team actions,
sequential scripts, reinforcements and the skirmish AI's per-update
move-as-group group are created through it at retail's points and, like
retail, never destroyed; a destroyed object leaves its group
(`reference/ea-Object.cpp:650-651`). `crates/logic/src/ai_crc.rs` writes
the `MARKER:AIGroup` blocks. The dispatcher's per-message transient
groups and the per-player selection are now ported (finding 8), removing
the dispatcher's group-id difference from retail.

### Note 7

`crates/logic/src/command_list.rs` ports `GameMessageList::appendMessage`
(tail append), `CommandList::reset`, `containsMessageOfType`,
`RecorderClass::cullBadCommands` and `updatePlayback`'s per-frame advance.
The pinned `MessageStream.h` numbers are `MSG_BEGIN_NETWORK_MESSAGES` 1000,
`MSG_DO_MOVETO` 1068, `MSG_DO_STOP` 1074, `MSG_SET_REPLAY_CAMERA` 1092,
`MSG_LOGIC_CRC` 1095 and `MSG_END_NETWORK_MESSAGES` 1999.
`cull_bad_commands` removes kinds strictly inside `(1000, 1999)` except
`MSG_LOGIC_CRC`, so 1092, 1093 and 1094 are culled while 1000, 1095,
1999, 27 and 28 survive. `append_frame_commands` appends only records
whose frame equals the current frame, skips 1000 and 27, leaves later
records queued, and does not replay records for frames already passed.
`CommandList::signature` is a Rust-only deterministic `XferCrc` digest,
with a one-byte Boolean. `dispatch::process_command_list` walks the list
FIFO through the per-message dispatcher (finding 8);
`frame::update_frame` appends the current frame's records at
`TheRecorder->UPDATE()`'s point, dispatches, then resets, and a computed
`MSG_LOGIC_CRC` is appended for the next frame, matching
`MessageStream::propagateMessages`'s one-frame delay.
`crates/port-tools/src/replay.rs` adapts `formats::replay::ReplayCommand`
to `GameMessage` and schedules each by its recorded frame.

### Note 8

`crates/logic/src/dispatch/selection.rs` ports
`GameLogic::logicMessageDispatcher`'s prologue and epilogue
(`GameLogicDispatch.cpp:362-402,2008-2014`): for an in-game network
message (1000-1999) other than `MSG_LOGIC_CRC` 1095 and
`MSG_SET_REPLAY_CAMERA` 1092, one transient `AIGroup` is created from the
issuing player's current selection (`Squad::getLiveObjects` prunes dead
IDs and filters `Object::isSelectable`, then `AIGroup::add`'s
AI/structure/always-selectable test), destroyed when empty or when
`AIGroup::removeAnyObjectsNotOwnedByPlayer` empties it, and destroyed
after the switch, so every such message consumes a group id.
`ObjectList::selections` holds each of 16 players' current selection and
ten hotkey squads; a fresh `ObjectList` starts empty and
`reset_selections` exists for a reused list. `Squad` keeps ordered IDs
without de-duplication, removes the first occurrence, and prunes dead
IDs. 1001/1002, 1003, 1004 and 1006-1035 port
`selectObject`/`deselectObject` and
`Player::processCreateTeamGameMessage`/`processSelectTeamGameMessage`/
`processAddTeamGameMessage`; arguments are read as the original's raw
union, so a `Boolean(false)` in an `ObjectID` position reads as
`INVALID_ID` and is skipped. 1058 (`MSG_AREA_SELECTION`) has no switch
case and 1005 (`MSG_SELECTED_GROUP_COMMAND`) is an empty case, so both
only run the prologue and epilogue. Selection and deselection sounds,
drawables and the stats collector stay client-only
(`GameLogicDispatch.cpp:1533-1603,1854-1926`;
`reference/ea-GameLogic.cpp:2619-2710`;
`reference/ea-Player.cpp:407-418,3661-3823`; `Squad.cpp:58-123,168-195`;
`AIGroup.cpp:170-234,259-286`).

### Note 9

`crates/logic/src/dispatch/orders.rs` ports the unit-order cases of
`GameLogicDispatch.cpp:500-1300`: weapon fire 1037-1039, special powers
1040-1042 (1041's angle reaches `OCLSpecialPower`), exit 1053, evacuate
1054 with its command source, combat drops 1056-1057, attack object
1059, force attack object 1060 through the forced attack state, force
attack ground 1061, get repaired 1062, repair 1064, resume construction
1065, enter 1066, dock 1067, move 1068 and salvage 1087, attack-move
1069, add waypoint 1071 through `AIUpdateInterface::aiFollowPathAppend`'s
append/convert/dedupe, guard position 1072, stop 1074 with its
combat-stealth mood delay, scatter 1075's moving center and far-to-near
order, internet hack 1076, switch weapons 1079, override destination
1086 (which falls through into 1059 by re-reading argument 0 as an
`ObjectID`), and mine-clearing 1096. Temporary weapon locks are released
where retail does, and group orders walk the prologue's transient group
through the `AIGroup::group*` wrappers in `crates/logic/src/ai/group.rs`.
`MSG_CREATE_FORMATION` 1094 remains an explicit `Unsupported` because
`AI::getNextFormationID` and per-object formation id/offset state are not
ported; `groupMoveToPosition`'s tighten branch (no `GlobalData`
exposure) and formation branch (no formation state) are unported, 1057
with a missing target stops rather than reproducing retail's NULL
dereference, 1041's `objectInWay` is unread, and
`ActionManager::canDoSpecialPower*` readiness and shroud gates remain
unported. The forced-attack mark is carried in the attack
state's `victim_team` high bit rather than a separate field, so
turret-target validation and pending `AiCommand::AttackObject` replay do
not retain it, and a forced same-owner stealthed or forced disguised
target still takes the normal stealth filter.
`order_all_passengers_to_exit` now carries the command source from
`groupEvacuate` and `privateEvacuate`; the other retail callers keep
`CMD_FROM_AI` (`reference/ea-AIUpdate.cpp:2691-2692,3351-3380,3445-3460,3894-3930`;
`reference/ea-AIStates.cpp:286-305,980-991`; `AIGroup.cpp:1552-1755,2124-2201,2432-2468`;
`reference/ea-OCLSpecialPower.cpp:153-216`).

### Note 10

`crates/logic/src/dispatch/economy.rs` ports the build, economy and
beacon cases (`GameLogicDispatch.cpp:137-211,504-516,1288-1498,1606-1824,1977-1998`):
queue unit 1047 and cancel unit 1048 (a first selected object with no
production module clears only the dispatcher handle, leaking the
transient group as retail's early return does), dozer construct 1049
through the template-based `BuildAssistant::buildObjectNow`, queue
upgrade 1045 and cancel upgrade 1046 with refund and `removeUpgrade` for
player upgrades only, cancel construct 1051 with its refund unless
`RECONSTRUCTING` then kill, sell 1052 in member order, overcharge
toggle 1078, purchase science 1044, set rally point 1043, place beacon
1089 and remove beacon 1090 (which builds its own selection group,
destroys the player's matching beacons and leaks a non-empty group as
retail does), and self-destruct 1093 with mutual-ally asset transfer.
`MSG_SET_RALLY_POINT` performs the `BasicHumanLocomotor` quick-path
rejection before storing the point on the first exit interface in
behavior order: `DefaultProductionExitUpdate`,
`QueueProductionExitUpdate`, `SupplyCenterProductionExitUpdate` and
`ParkingPlaceBehavior` keep it; flight-deck and spawn-point exits ignore
it. Default exits follow the natural point and, when one is set, the
locomotor-adjusted rally point; queue exits start from the snapped
natural point and, with a rally point, use the adjusted rally point in
place of the doubling; supply exits follow the transformed natural point
and then the rally point when one is set; produced-at-helipad units move
directly to the rally point with the parking space as fallback; all use
`CMD_FROM_AI` and a single `FollowPath` entry. `MSG_PLACE_BEACON` clamps to the active extent,
applies the defeat gate and `ObjectList::max_beacons_per_player` (set
from `MultiplayerSettings`, default 3). `MSG_DOZER_CONSTRUCT_LINE` 1050
builds a line of structures through `buildObjectLineNow` (see note 291)
(`reference/ea-DefaultProductionExitUpdate.cpp:65-178`;
`reference/ea-QueueProductionExitUpdate.cpp:71-167`;
`reference/ea-SupplyCenterProductionExitUpdate.cpp:65-154`;
`reference/ea-ParkingPlaceBehavior.cpp:743-878`;
`AIGroup.cpp:2791-2843,3068-3102`;
`reference/ea-ProductionUpdate.cpp:332-381`).

### Note 11

`crates/logic/src/dispatch/misc.rs` ports `MSG_LOGIC_CRC` 1095 through
`CRCInfo`'s FIFO (`Recorder.cpp:927-1016`): a computed message
(`fromPlayback = true`) is queued, a recorded one pops the oldest value
and compares it only when it is the replay's local slot (matched by the
`player<n>` name, or with no local slot), and a mismatch is recorded for
the driver while the game keeps running as retail does. The computed
value is posted after dispatch for the next frame, matching
`MessageStream::propagateMessages`'s one-frame delay. 1097 sets
`Player::retaliation_mode_enabled` from argument 0's player and argument
1's Boolean (`GameLogicDispatch.cpp:627-641`); 1091 (`MSG_MESSAGE`) is a
logic no-op because only the client draws its caption (`:1755-1785`);
`MSG_CLEAR_GAME_DATA` 27 is skipped by playback
(`Recorder.cpp:1245-1254`) and remains an explicit `Unsupported` naming
the unported `GameLogic::clearGameData` if it is dispatched anyway
(`GameLogicDispatch.cpp:452-467`).

### Note 12

`crates/logic/src/frame.rs` ports the replay hook around one
`GameLogic::update` (`reference/ea-GameLogic.cpp:3624-3693,3795`):
`FrameHooks` carries the command list, the playback schedule, the CRC
interval (`LogicCrc`) and the map.ini `AIData` override links.
`update_frame` runs the script engine, the freeze check and terrain
water, computes the light CRC at `m_frame % CRCInterval == 0` after
`TerrainLogic::UPDATE` and before the sleepy modules, records it in
`dispatch::misc`, then appends the current frame's recorded commands,
dispatches them FIFO and resets the list; the computed
`MSG_LOGIC_CRC(Integer, Boolean(true))` is appended after the reset for
the next frame, matching retail's `propagateMessages` delay. After the
dispatch the frame continues through the existing sleepy-module,
pathfinder, AI-player, sell, partition, destroy, delayed-damage,
victory, disabledness and frame-advance steps. The driver
computes frame 0's CRC too but discards it: retail's `startNewGame` runs
inside frame 0 after that frame's CRC point, and the first recorded
interval is the one computed on the first interval frame (100 for these
replays).

### Note 13

`crates/logic/src/replay_start.rs` ports
`RecorderClass::playbackFile`/`GameLogic::startNewGame`'s recorder path:
`InitRandom(SD)` first (`Recorder.cpp:1156`), duplicate-color cleanup,
`seed % 7` and `random(0, 1000) % count` random side/color draws, random
start positions including the observer slot's inverted free-spot test
(`reference/ea-GameLogic.cpp:1214-1253`), then one dictionary per
occupied slot (at most eight) with `playerName`, `playerIsHuman`,
display name, faction (a negative template becomes `FactionObserver`),
allies/enemies by team, day/night color, `multiplayerStartIndex`,
`multiplayerIsLocal`, and `playerIsSkirmish` on every slot and
`skirmishDifficulty` on AI slots when any slot is AI
(`:1325-1455`; `GameInfo.cpp:1355-1364`). Skirmish side preparation
runs, the replay observer is added, sides validate, the team factory
resets and `PlayerList::new_game` runs (`:1460-1510`), the mode becomes
`GAME_REPLAY` (`:1200-1206`), the script engine is created and given the
header difficulty, `MultiplayerScripts.scb`'s scripts (26 in the stock
file) are inserted at side 0's head when more than one team is present
(no delay re-roll; `:1503-1560`), `VICTORY_NOBUILDINGS` is set
(`:1629-1630`), and the helper switches the local player to
`ReplayObserver` (`:2247-2254`). The driver then restores the recorded
local slot for the map, network-start, partition and
`PlayerList::newMap` steps and switches back to the observer before the
frame loop.
`Player::initFromDict` consumes `skirmishDifficulty` for the AI
(`reference/ea-Player.cpp:908-917,1551-1558`). The driver supplies
`superweapon_restriction` and `max_beacons_per_player` from the game info
and `MultiplayerSettings`, map.ini `AIData` override links are retained
by `GameData` and passed to the CRC (`reference/ea-AI.cpp:383-410,1001-1027`),
and recorder multiplayer forces trees and fluff-to-prop
(`reference/ea-GameLogic.cpp:1770-1778`). Stops: header version/EXE/INI
CRC matching remain unported, and `GameSlot` carries no preorder flag, so
the replay dictionaries never set `playerIsPreorder`.

### Note 17

Replay start applies `startNewGame`'s initial shroud: a permanent
reveal for `ReplayObserver` (`reference/ea-GameLogic.cpp:1727-1728`),
then for each occupied slot a permanent reveal for observer templates
or, with `MultiplayerSettings` `UseShroud = No`, `revealMapForPlayer`
(`:1731-1756`). `--crc-dump` writes retail-oracle per-row partition
digests (`PartitionManager cells <first>-<last>: %8.8X`). With this,
`!Golden Replay #1` reproduces its recorded frame-100 CRC `D95AD196`,
the first corpus `MSG_LOGIC_CRC` matched.

### Note 286

**`MSG_DO_FORCEMOVETO` (1070) is a group move.**
`GameLogicDispatch.cpp:788-800` has its own case with the body of
`MSG_DO_MOVETO` (`:804-817`): release temporary weapon locks, then
`groupMoveToPosition(&dest, false, CMD_FROM_PLAYER)`. The community
source (`onDoForcemoveto`) is the same. There is no locomotor or
ignore-obstacle flag on the logic side. The "force" exists only in the
client, which drops the picked object so the click is evaluated as a
position (`CommandXlat.cpp:1453-1459`, `:886-889`). The port adds 1070
to the move arm. Test: the same order sent as 1070 and as 1068 leaves
identical machines and, 60 frames on, identical positions.

### Note 287

**`MSG_DO_GUARD_OBJECT` (1073) guards the object through the existing
guard machine.** `GameLogicDispatch.cpp:847-860`: an id that finds no
object ends the case; otherwise `groupGuardObject(obj, mode,
CMD_FROM_PLAYER)` (`AIGroup.cpp:2522-2537`) calls `aiGuardObject` on
every member with an AI, in list order. `privateGuardObject`
(`AIUpdate.cpp:4092-4111`) ignores an immobile or disabled unit and a
projectile, then clears the machine and enters `AI_GUARD`. The guard
machine's object variant was already ported for scripts
(`GuardTarget::Object` in `ai/guard.rs`); nothing in it changed. New
`ai_guard_object` applies `isAllowedToRespondToAiCommands` and the
railed transport's player filter before `ai_guard`. Tests: both members
guard the object with the message's mode; a unit with
`ForbidPlayerCommands` keeps its state; an unknown id is consumed and
changes nothing; after 90 frames a guard has closed on the guarded
object and is still guarding.

### Note 288

**`MSG_GET_HEALED` (1063) enters an allied heal pad.**
`GameLogicDispatch.cpp:1122-1136`: an id that finds no object ends the
case; otherwise `groupGetHealed` (`AIGroup.cpp:2352-2363`) calls
`aiGetHealed` on every member with an AI. `privateGetHealed`
(`AIUpdate.cpp:3735-3745`) returns unless
`ActionManager::canGetHealedAt` allows, then issues `aiEnter(healDepot,
cmdSource)`, a command of its own. `can_get_healed_at` follows
`ActionManager.cpp:331-379` in order: ally, pad alive, neither under
construction, pad not sold, INFANTRY, HEAL_PAD, not fogged for a
human's unit unless a script asks, and health below maximum. New
`AiCommand::GetHealed`, so a jet, Chinook or hacker that keeps a
command for later replays it through `private_get_healed`. The idle
heal search (`AutoFindHealingUpdate`) keeps its existing
`ai_get_healed` entry untouched. Tests: of a hurt rifleman, a whole
one, a hurt vehicle and a hurt unit that forbids player commands, only
the first enters, walks in and gains health. A non-heal-pad contain, an
enemy's pad, a sold pad and a dead pad are refused, as is an unknown id
or an empty selection. A fogged pad is refused for the player and
accepted for a script.

### Note 289

**MSG_DO_GUARD_POSITION: units that take no player commands ignore
it.** `ai_guard` now refuses player-sourced commands as upstream does:
a dead object does nothing; an object whose AIUpdate has
`ForbidPlayerCommands` ignores a guard command from the player
(`AIUpdate.cpp:2610-2615`, `isAllowedToRespondToAiCommands`); a
RailedTransportAIUpdate object ignores every player command except
EXECUTE_RAILED_TRANSPORT and EVACUATE
(`RailedTransportAIUpdate.cpp:263-267`). Script, AI and internal
sources are unaffected. Test:
`guard_position_is_refused_by_units_that_take_no_player_commands`.

### Note 291

MSG_DOZER_CONSTRUCT_LINE builds a line of structures.
`GameLogic::logicMessageDispatcher` shares the MSG_DOZER_CONSTRUCT case
with MSG_DOZER_CONSTRUCT_LINE (GameLogicDispatch.cpp:1388-1421): the
constructor is the selection's single object, argument 0 the template,
1 the start, 2 the angle, and for the line argument 3 the end, which
goes to `BuildAssistant::buildObjectLineNow(constructor, place, &loc,
&locEnd, angle, constructor->getControllingPlayer())`; the
PlaceBuilding sound is the client's. `buildObjectLineNow`
(reference/ea-BuildAssistant.cpp:454-478) asks `buildTiledLocations`
(:1114-1218) for places `2 * MajorRadius` apart, `REAL_TO_INT(length /
size) + 1` of them capped at `TheGlobalData->m_maxLineBuildObjects`
(stock 50), with the 2D vector's `Coord3D::length` and `normalize`. The
start is used as given; each later place is `v * (size * i) + start` on
the ground and must pass `isLocationLegalToBuild(USE_QUICK_PATHFIND |
TERRAIN_RESTRICTIONS | CLEAR_PATH | NO_OBJECT_OVERLAP |
SHROUD_REVEALED, builder, NULL player)`, the first failure ending the
line. All places are computed before any is built; each is then built
by `buildObjectNow` with the same constructor.
`isLocationLegalToBuild`'s SHROUD_REVEALED test (:924-939) runs right
after the map-extent test: the cell must be CELLSHROUD_CLEAR for the
builder's controlling player (index -1, so shrouded, without a
builder). A NULL player skips the skirmish AI's extra room in
`isLocationClearOfObjects`. Before: the dispatcher stopped with
"MSG_DOZER_CONSTRUCT_LINE (1050): BuildAssistant::buildObjectLineNow is
not ported"; `is_location_legal_to_build` had no SHROUD_REVEALED option
and needed a player; the instant branch of `buildObjectNow` assumed an
AI player (`expect("a computer player")`), where retail asks `if (m_ai)
m_ai->onStructureProduced(...)`. Now:
crates/logic/src/dispatch/economy.rs handles 1050;
`ai_player::build_object_line_now` and
`build_assistant::build_tiled_locations` port the two functions;
`MinefieldGlobals::max_line_build_objects` carries the global;
`is_location_legal_to_build` takes an optional player and has
`SHROUD_REVEALED` (0x10) and `USE_QUICK_PATHFIND` (0x08, no effect, as
in retail, whose CLEAR_PATH always asks `isQuickPathAvailable`).
Reachability: no stock CommandSet holds a LINEBUILD button
(Command_ConstructAmericaWall, Command_ConstructChinaConcreteWall and
Command_ConstructGLABurningBarricade exist only in CommandButton.ini),
so with stock data `isPossibleToMakeUnit` refuses every place and the
message has no logic effect; a modded command set or the port's own
client gets walls. The length and division are plain f32; their x87
evaluation was not audited against the binary. Tests:
crates/logic/tests/structures_economy/dozer_construct_line.rs (tiling to the end, the cap,
an immobile block ending the line, shroud leaving only the start, a
dozer without the button building nothing).

### Note 408

A `-file` mission start dispatches one pre-game retaliation
message.
`MSG_NEW_GAME` is dispatched by a `GameLogic::update` whose
`AI::update` still runs `PlayerList::update` on the pre-game list. That
list's local player 0, on logic frame 0, sees
`m_clientRetaliationModeEnabled` (TRUE by default,
`GlobalData.cpp:1084`) differ from its logical mode (FALSE,
`Player.cpp:533`) and appends `MSG_ENABLE_RETALIATION_MODE(0, TRUE)`
(`Player.cpp:740-756`). The message reaches the first in-game frame's
command list as player 0's. Its dispatch prologue creates player 0's
empty selection group and destroys it at once
(`GameLogicDispatch.cpp:364-381`), which spends an AIGroup id and turns
on the new player 0's retaliation. Retail evidence from rng-build
hooks: the post at 0x548884 logs "RP 0 player 0 local 0" before the
map's players exist, and createGroup is called from the dispatcher at
0x649659. The map's local player posts again every 30 frames, but none
of those reach a solo `-file` game's command list in 62 frames.
`mission-crcs` now queues that message before frame 0
(`pre_game_retaliation_message`), for `-file` starts only. A
shell-started campaign is unverified. Network and replay games already
carry their recorded 1097 messages. The live client never posts 1097;
that gap is separate.

### Note 424

The local player's retaliation post reaches the command list once input is enabled.
`Player::update` of the local player posts MSG_ENABLE_RETALIATION_MODE on
frames that are multiples of 30 while the mode is off.
`CommandTranslator` destroys non-system messages only while input is
disabled (`CommandXlat.cpp:2345-2350`), so the headless loop follows
DISABLE_INPUT and ENABLE_INPUT and posts after a played frame. This
replaces the old claim that these posts never reach a solo command list
(MD_USA02 1652 -> 3000, MD_GLAMINI 766 -> 3000, Training01 164 -> 300).
