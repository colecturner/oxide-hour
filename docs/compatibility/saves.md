# Save games

The .sav block layout and each block's xfer, and how the logic snapshot saves
and loads.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

## Findings on save-game files

Sources: `Xfer.h`, `Xfer.cpp`, `XferSave.cpp` and `XferLoad.cpp`;
`GameState.cpp`, `GameStateMap.cpp`, `GameInfo.cpp` and `Money.cpp`;
`GameState.h`, `GameLogic.h` and `NetworkDefs.h`; `Team.cpp`,
`PartitionManager.cpp` and `TunnelTracker.cpp` from both pinned trees. The
port reads and writes the Xfer primitives and the save container, and
serializes `GameState`, `GameStateMap`, `SkirmishGameInfo`, `Money`, the
team factory, the partition and a tunnel tracker; the live game-state
layer, the remaining object, player-list and campaign blocks and the
loading side effects are not ported.

1. `XferSave`/`XferLoad` use the retail Win32 widths: `Real`,
   `Int`, `UnsignedInt`, `ObjectID` and `DrawableID` four bytes,
   `Short`/`UnsignedShort` two, `Byte`/`UnsignedByte`/`Bool` one and
   `Int64` eight, all little-endian and field by field, so Rust struct
   padding never reaches the file. A block is a four-byte size
   backpatched when it ends; the size excludes its own four bytes.
   `skip` moves the cursor; a negative size is rejected rather than
   seeking backwards. ASCII and Unicode strings carry one length byte;
   loading stops at a stored NUL, and a save-side string above 255 units
   is rejected before the length byte, matching retail's check. A loaded
   `Bool` is true for any nonzero byte. `xferSnapshot` asks the snapshot
   to transfer its fields but does not queue `loadPostProcess`; that
   registry belongs to the caller.
2. A save file is a sequence of blocks followed by `SG_EOF`. Each block is
   an ASCII name, a four-byte little-endian payload size that excludes the
   size field itself, and the payload. Loading stops at `SG_EOF` and skips
   an unknown block by its size; a known block name must match exactly. A
   mission save keeps only `CHUNK_GameState` and `CHUNK_Campaign`.
3. `GameState::xfer` version 2 writes the four-byte save-file type, the
   mission map name, eight `UnsignedShort` `SYSTEMTIME` words, the Unicode
   description, the ASCII map label and campaign side, and the mission
   number. Retail fills the date and campaign/label fields from the host
   clock and live globals; the port takes those values from the caller.
4. Portable map names use Windows backslashes and are lowercased in full,
   including the `Save\`, `Maps\` and `UserData\Maps\` prefixes. The save
   directory carries its trailing backslash; the map directories do not.
   An empty directory disables that mapping and leaves the input lowercased
   unchanged.
5. `GameStateMap::xfer` version 2 stores the portable save and pristine
   names, the game mode, a nested block with the raw `.map` bytes, the
   object and drawable ID counters, and `SkirmishGameInfo` only in
   `GAME_SKIRMISH`. Extraction, ID-counter restoration, map-name
   rewriting, `startNewGame` and the loading flag are not ported.
6. `SkirmishGameInfo::xfer` version 4 stores eight fixed slots and always
   reads eight even if the serialized count differs. Version 3 consumes
   an obsolete bool after `superweaponRestriction`; versions below 3
   default the restriction to zero and the starting cash to the supplied
   default. `Money` is version 1 followed by an `UnsignedInt`. Slot
   application remains unported.
7. `TeamFactory::xfer` version 1 writes the unique team ID, then the
   prototypes in the `m_prototypes` name-key map's order rather than
   `TeamFactory::prototypes` creation order; a duplicate team name is not
   entered in that map and is not written. Each prototype (version 2)
   writes its owner's player index, its attack-priority name, the
   production-condition flag, the template's production priority and its
   teams newest first. Each team (version 1) writes its ID, member object
   IDs newest first, then its state and flags, common-attack-target and
   waypoint IDs, the 16 generic-script attempt flags and the team/player
   relation overrides. Member IDs become object indexes in
   `Team::load_post_process`, after all objects load, and set the member
   list directly; a missing ID is an error. Waypoint 0 is none only when
   the terrain has no waypoint 0;
   other IDs map through the terrain's waypoints. `m_enteredOrExited` and
   the generic-script flags live on `ObjectList`, not `Team`, and are
   transferred through it. Relation maps are written in ascending key
   order even though retail's `std::hash_map` order is unspecified; load
   accepts any order, so byte-identical relation-map output is not
   guaranteed. The production-condition script is not saved and is looked
   up again lazily. The unique team and prototype ID counters are
   restored past the highest loaded IDs, but prototype IDs themselves are
   never renumbered: the sides must be reloaded with the factory reset
   before the block is read. Missing instance teams are created on load
   and the prototype's instance list is replaced with the file's
   newest-first order.
8. `PartitionCell::xfer` and `PartitionManager::xfer` write the retail
   version-1 cell and version-2 manager blocks. The manager writes its
   cell size, which must match exactly on load, its total cell count,
   which must equal the cell array's length, every cell's 16
   `ShroudLevel`s as one contiguous 64-byte block in x-major allocation
   order, and, from version 2, the pending undo-shroud queue in
   front-to-back order. Each queued `SightingInfo` is its version-1
   record: location, how far, a two-byte `PlayerMaskType` and its data.
   Saving does not rotate the queue; loading clears and repopulates it,
   then marks the shroud stale for the client to refresh. Threats, cash,
   object intersections, cached ground heights, dirty lists and object
   partition data are not in the snapshot.
9. A tunnel tracker saves in retail 1.04's version 1
   `RETAIL_COMPATIBLE_XFER_SAVE` layout: the outer version byte,
   `xferSTLObjectIDList` (its own version and `UnsignedShort` count) over
   `tunnel_ids`, an `Int` contain count, that many contain object IDs,
   and a trailing `UnsignedInt` tunnel count. Saving writes
   `tunnel_ids.len()` as the count and translates the port's `contained`
   object indexes to their IDs; `cur_nemesis` and `nemesis_timestamp` are
   not serialized, so loading leaves the destination's values untouched.
   Loading keeps the contain IDs in `TunnelTrackerPending` because
   `CHUNK_Players` precedes `CHUNK_GameLogic`;
   `tunnel_tracker_load_post_process` then resolves them through
   `ObjectList` in file order and reports `InvalidData` for a missing
   object without partially rebuilding `contained`. The community
   version 2 layout, which drops the trailing tunnel count and adds
   `needsFullHealTimeUpdate`, is not written or accepted.
10. Not ported: `GameStateMap`'s map extraction and game restart side
    effects, skirmish slot application, mission-load `InitRandom(0)` and
    new-game message, the remaining save blocks (`CampaignManager`,
    `PlayerList`, etc.), the community path-containment guard, and the
    science, kind-of, upgrade-mask and map-name helper transfers. The
    tests are synthetic; no real `.sav` corpus is present, so whole-save
    compatibility is not proven.

## Numbered notes

### Note 332

`GameLogic::xfer` version 10 is ported as `game_logic_xfer.rs`, for the
save and load block of the logic. In order it writes the frame, the
objects through an ObjectsXfer hook (the journal stays the fallback
until Object::xfer lands), the campaign snapshot, CaveSystem v1,
scoring (v2), polygon triggers (v3: count check, id, PolygonTrigger
v1), the rank level limit (v5), the sell list (v6), buildable overrides
(v7, name-sorted and ended by an empty name), the three client bools,
the hulk override and control bar overrides (v8, key '0'+slot then the
set name), rank points (v9) and the superweapon restriction (v10).
`game_logic_load_post_process` resolves the cave trackers' contained
IDs. Deviations: the client flags are written as their reset value
TRUE; the trigger bounds are written computed with needsUpdate false;
the pathfinder's newMap is not called on load because the port's
triggers never move; an empty cave slot is saved as an empty tracker
where retail crashes; a loaded tracker's nemesis resets, as in retail.
Tests: unit tests on the cave system and the sell list, and
`crates/port-tools/tests/game_logic_xfer.rs`, which saves the block of
a bot skirmish at frame 3000 and of the 12-11-35 replay at frame 20000,
scrambles it, loads it back, checks that a re-save gives the same
bytes, and runs 3100 more frames with CRCs equal to the untouched run.

### Note 335

The logic's game state saves and loads through
`oxide_hour_logic::snapshot::{save, save_reporting, load}` over
`GameState { list, ctx, triggers, waypoints, campaign,
rank_points_to_add }`, with
`oxide_hour_tools::logic_snapshot::LogicSnapshot` (`capture`,
`restore`, `crc`) as the adapter for LAN desync recovery. The blocks
use retail's layouts where retail has one: TeamFactory, Players (v8),
GameLogic (v10, with `Object::xfer` v9 and every module class's xfer),
ScriptEngine (v5), SidesList and the partition manager. State the port
keeps that retail does not save travels in port-only blocks
(IronDunesSlab, IronDunesObjects, IronDunesLogic, IronDunesPlayers,
IronDunesScripts, IronDunesWorld: random state, update schedules, the
sleepy heap, partition cells, the pathfinder, AI groups, delayed
damage). A fresh load clears the list as `prepareLogicForObjectLoad`
does and rebuilds each object at its saved slot, so a game whose
objects diverged loads too. Fields retail has but the port does not
model are written as retail's constructor leaves them, and hash-map
contents are written sorted. Verified by CRC-identical frames for 3000+
frames after a load in game_logic_xfer.rs (an in-place skirmish, the
12-11-35 corpus replay at frame 20000, a GLA campaign mission, and a
load into another game). The placement survey's expected counts moved
by 3051 from unported to ported: PreorderCreate, SupplyWarehouseCreate
and VeterancyGainCreate derive from CreateModule with no members of
their own (`reference/checkouts/ea/GeneralsMD/.../PreorderCreate.h`,
`SupplyWarehouseCreate.h`, `ea-VeterancyGainCreate.h`), so
CreateModule's `m_needToRunOnBuildComplete` is their whole state, which
the port now keeps. The survey's total of 637,964 is unchanged.

### Note 339

New saves are retail's .sav block layout with the logic snapshot's
blocks as top-level blocks, in this order: GameState, Campaign,
GameStateMap, IronDunesSlab, TeamFactory, Players, GameLogic,
ScriptEngine, SidesList, TacticalView (retail v1), Partition,
IronDunesObjects, IronDunesLogic, IronDunesPlayers, IronDunesScripts,
IronDunesWorld and IronDunesStart (the serialized game start). A load
starts the saved game and then loads the blocks through the fresh-load
path; the camera comes from TacticalView and drawables are rebuilt from
the loaded objects. Old journal saves (CHUNK_IronDunesJournal) still
load by replay; new saves carry no journal. Lowered terrain heights,
script water heights and grid water motion travel in the world block
(v2), and a debris object's art travels in the object extras (v2);
without them a load into a game short of the save diverged about 700
frames later. The port reports how a retail save and a port save load
in each other, and campaign and skirmish saves give per-frame identical
CRCs for 3100 frames after a load (save_load.rs).

### Note 387

A save keeps whether `SpyVisionUpdate`'s upgrade has already fired.
Retail's `SpyVisionUpdate::xfer` writes only the update module and
its four fields (`SpyVisionUpdate.cpp:248-270`), not its
`UpgradeMux`, and nothing on a load rebuilds `m_upgradeExecuted`.
So after a retail load, the next upgrade the player completes fires
a `NeedsUpgrade` module again (`upgradeImplementation`'s
`!isAlreadyUpgraded()` is true once more). That second activation
counts every enemy unit as spied a second time, so each of them
looks again for the spying player. In Golden, all of player 3's
enemies re-looked at frame 70715 after any load before it (the
partition's shroud then differs across the map). The port carries
the mux in the module's extras, as it already did for `FXListDie`,
the only other `UpgradeMux` class whose `xfer` leaves it out. A
load therefore continues as the game it came from, which the LAN
resync relies on. A save from before this change has an empty
extras block for the module. The object extras loader now skips any
empty module extras block on a load, and that module keeps what its
own load left. Test:
`w53_spy_vision::a_save_keeps_that_the_upgrade_already_fired`.

### Note 485

Turret continuous-fire frame is a saved field.
TurretAI's m_continuousFireExpirationFrame starts at -1, becomes
now + 3 with each shot, and holds the turning sound. The port read
m_enableSweepUntil for the hold and wrote a constant 0 in
TurretAI::xfer. It is now a real field
(`Turret::continuous_fire_expiration`), written in retail's slot,
and the port extras carry it. Saves change; CRCs and replay results
do not. An earlier save of this build no longer loads, as with any
layout change.

### Note 535

Retail never saves a player's `AcademyStats`: `Player::xfer` version 8 has no `m_academyStats`, and nothing calls
`AcademyStats::xfer`. A retail load starts a new game first:
`GameLogic::startNewGame` calls `ThePlayerList->newGame()`
(`GameLogic.cpp:1492`) for a load too, and `Player::init` runs
`getAcademyStats()->init( this )` (`Player.cpp:529`). So after a load the
stats are fresh and count only what happens from then on.

The port loads in place, into the running game. Before this fix it kept
whatever stats the receiving game had, so a snapshot loaded into another
game (the save test, LAN recovery) carried the wrong game's counts. Now
`xfer_player` resets each loaded player's stats to `AcademyStats::new`
(the port's `init`) after reading the player. The stats feed only the
score screen's Tactical Analysis tip; `AcademyStats::crc` is empty, so no
CRC changes. The save format is unchanged. See also [note 528](shell.md#note-528).
