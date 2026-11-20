# Scripts, teams and the campaign

The script engine, teams, players, victory conditions, difficulty and single-
player starts.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 26

Script conditions count objects through
`Player::countObjectsByThingTemplate`, whose `ignoreUnderConstruction`
defaults to `TRUE` (`Player.h:473`, `Team.cpp:1617-1641`), so
`PLAYER_HAS_OBJECT_COMPARISON` and `BUILT_BY_PLAYER` never count an
unfinished structure, and `PLAYER_LOST_OBJECT_TYPE` also passes
`ignoreDead` (`ScriptConditions.cpp:904-928`, `:1778-1852`, `:2710`).
Counting a structure the skirmish AI had only just placed fired its
follow-up scripts early. With it Kana matches its recorded CRCs through
frame 400, `00-03-45` and `18-13-02` through 300, `05-01-50`,
`12-11-35` and `15-07-24` through 400, and `00-41-30` through 500.

### Note 27

`TeamPrototype::evaluateProductionCondition` accepts the script only
for the controlling player's difficulty (`reference/ea-Team.cpp:1128-1178`).
`SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE` filters with
`PartitionFilterPlayerAffiliation(player, ALLOW_ALLIES, false)`, which
rejects allied and own objects and accepts neutral and enemy ones
(`ScriptConditions.cpp:2257-2290`, `PartitionManager.cpp:5090-5119`); the
port required an allied tech building. With both, the skirmish AI's
team choices match the oracle's `isAGoodIdeaToBuildTeam` log through
frame 1100 of `00-31-22`, which matches its recorded CRCs through 1000.

### Note 33

`Player::onStructureConstructionComplete` first calls
`ScriptEngine::notifyOfObjectCreationOrDestruction`
(`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/RTS/Player.cpp:1668-1672`),
so object-count conditions cached while the structure was under
construction are evaluated again once it completes. With it the GLA
tech-building scripts fire on time and `00-41-30` matches its recorded
CRCs through frame 1000.

### Note 52

`TeamFactory::createInactiveTeam` runs a team's production action
before the team is active and with no calling team
(`ea-Team.cpp` 335-365, `ea-ScriptEngine.cpp` 7075-7087). A singleton
that is still inactive cannot be found by name then
(`ScriptEngine::getTeamNamed`, 5975-5982), so that first run creates no
`AIGroup`; `AIPlayer::buildSpecificAITeam` runs the action again with
the team (`ea-AIPlayer.cpp` 2513-2525). `12-11-35` matches its recorded
CRCs through frame 2700.

### Note 90

`AIPlayer::checkQueuedTeams` and `checkReadyTeams` restart their
`DLINK_ITERATOR` after moving or removing a team
(`iter = iterate_TeamBuildQueue()`), and the `for` loop's `advance()`
then skips the new head, which waits a frame. In 15-07-24, frame 2234,
a team finishing moves to the ready queue and the garrison team behind
it skips its production action, so its infantry's path requests start
a frame later. The full per-frame logic CRCs in the oracle's debug log
("Appended Playback CRC") hash the pathfinder queue, which showed it.

### Note 114

`ScriptEngine::setTimer` and `adjustTimer` turn seconds into frames
as (seconds × `LOGICFRAMES_PER_MSEC_REAL`) × 1000, each product a
float (`0x57c990`, `0x57cb70`), before the almost-one ceiling. A
97-second timer is then 2910 frames rather than the 2911 of
97000 × 0.03. 00-03-45's "GLA Random Initial Expansion4" expired a
frame late, which moved the GLA AI's expansion checks one frame and
shifted a supply stash's random approach angle at frame 4170; the
replay now matches its recorded CRCs through frame 4300.

### Note 149

`VictoryConditions::cachePlayerPtrs` fixes the players it checks at
the start, so a player who self-destructs is still found defeated
later. A defeat after frame 1 reveals the whole map to that player
for good (`revealMapForPlayerPermanently`), which the partition CRC
sees (Kana, frame 5931).

### Note 201

`Team::updateState` sets a new team's destroyed threshold as
`m_destroyThreshold = m_curUnits - (m_curUnits *
pInfo->m_destroyedThreshold)` (`reference/ea-Team.cpp:1830`,
`reference/community-Team.cpp:1828`). The `Int` minus the `Real`
product is a `Real`, truncated only as it is stored in the `Int`. The
port truncated the product first and subtracted it from the count, so
a fractional product raised the threshold by one: for two units at
0.75, retail's `(Int)0.5` is 0 and the port's `2 - (Int)1.5` was 1, so
`teamOnDestroyedScript` ran when the first of the two died, not the
last. In 00-31-22, China's "3RD Wave Tanks F" team (two units,
threshold 0.75) lost a tank at frame 11213. Its destroyed script,
the subroutine `China CT - Buildable3`, cleared `_CT1_EXISTS3`, and at
11234 the AI player found `China CT - Air 1` a good idea and drew
`selectTeamToBuild`'s choice (`AIPlayer.cpp:1736`). Retail's RNG log
has that draw at 11294 instead, and its object CRCs matched the
port's on every frame from 11200 to 11305 (rng oracle), so only the
script's timing differed. The threshold is now the truncated
difference. 00-31-22's first recorded mismatch moves from 11300 to
14500; the other replays are unchanged.

### Note 214

`doTeamStop`, `doTeamStartSequentialScript` and
`doTeamIdleForFramecount` build a group from the team and idle it
with `AIGroup::groupIdle(CMD_FROM_SCRIPT)` (`ScriptActions.cpp:4568-4576`,
`:4783-4790` and `:4888-4897` in the EA checkout). Besides `aiIdle` on
each member, `groupIdle` stops the riders of a member with no AI and
always tells a spawner's slaves to go idle (`orderSlavesToGoIdle`,
`AIGroup.cpp:2051-2106`, `SpawnBehavior.cpp:362-376`). Each idle enters
`AIIdleState`, which draws its countdown offset
(`AIStates.cpp:1335`). The port idled only the team's members. In
05-01-50 a script stopped the angry mob nexus 2252's team and then
started its sequential script at frame 14403. Retail idled the ten
members, 2253-2262, four times each: the idle-hook oracle logs 40
idles, and the rng oracle shows 61 draws in that frame. The port idled
them twice each and drew 41, so the seed diverged from frame 14404
even though every object still matched. The three actions now go
through `group_idle`. 05-01-50's first recorded mismatch moves from
14500 to 14600; the other replays are unchanged.

### Note 249

The `MULTIPLAYER_ALLIED_VICTORY`, `MULTIPLAYER_ALLIED_DEFEAT` and
`MULTIPLAYER_PLAYER_DEFEAT` script conditions ask `TheVictoryConditions`
(EA `VictoryConditions.cpp`): `isLocalAlliedVictory`,
`isLocalAlliedDefeat` (`hasBeenDefeated` of the local slot's player, or
`m_singleAllianceRemaining` for an observer), and `isLocalDefeat &&
!isLocalAlliedDefeat`. `m_localPlayerDefeated` is set by the local
elimination check at the end of `VictoryConditions::update`; a local
slot that is not a victory player makes the machine an observer. The
port had stubbed all three to false. In 05-01-50 retail's multiplayer
scripts run VICTORY/DEFEAT at frame 19669, starting the 120-frame end
game timer, after which `ScriptEngine::update` returns before scripts
and team states; the port kept running them, and at 19684 team 107's
on-create guard made an extra draw. 05-01-50 now matches all 23161
frames and 197 CRC checks.

### Note 301

TeamInQueue::~TeamInQueue activates its team (AIPlayer.cpp:3533-3534).
Ported for the reinforcement entry that checkReadyTeams deletes, and
for checkQueuedTeams' disband when the team is the player's default
team. d5: an unbuilt reinforcement entry for "GLA Behavior: Guard
Tunnel2" started that team at 9057 (OnCreate at 9058 ->
TEAM_GUARD_IN_TUNNEL_NETWORK). The port waited for the 60 s timeout
(9146). First divergence 9058 -> 10620. Test: reinforcement_join_team
`a_reinforcement_entry_activates_its_team_when_deleted`.

### Note 345

The script engine's `Team::isIdle`, the object idle check and
`AIGroup::isIdle` call the virtual `isIdle` as of the call.
`ChinookAIUpdate::isIdle` asks its container's
`hasObjectsWantingToEnterOrExit` then
(reference/ea-ChinookAIUpdate.cpp:979-996). The port's
`team_is_idle`, `object_ai_is_idle` (script_engine.rs) and
`group_is_idle` (ai/group.rs) read the flag cached at the Chinook's
last update, so riders an AI player idled after that update kept a
landed transport busy for one more frame. In ShockWave oracle replay
s1-homeland-ffa4 at 7205, team 33's LittleBird blocked its sequential
script for a frame, which then ran its next order a frame late. All
three now use `crate::ai::is_idle_now`.

### Note 394

A campaign start reveals no player.
`startNewGame` reveals `ReplayObserver` permanently, then walks the
game info's slots (`reference/ea-GameLogic.cpp:1727-1756`). A
campaign game has no game info, so its local player starts
shrouded. The port's single-player start revealed the local player
permanently; now it reveals the observer and, for a challenge, the
game info's slot when multiplayer shroud is off.

### Note 395

A border switch re-reveals the observer.
`doBorderSwitch` undoes `ReplayObserver`'s permanent reveal before
`setActiveBoundary` and makes it again after
(`reference/ea-ScriptActions.cpp:4929-4960`). The port only
switched the boundary, so after MD_USA01's opening switch the
observer was shrouded wherever the restore stopped. That was every
partition row's digest at frame 1. Test: `fogged_building.rs`
`a_map_border_switch_reveals_the_new_map_for_the_observer`. The
test harness also kept a fresh name-key generator, so no player
name resolved; it now keeps the generator its players were made
with.

### Note 397

Single player difficulty bonuses are applied when an object is
made.
`Object::initObject` calls `setReceivingDifficultyBonus(TRUE)` when
the script engine wants difficulty bonuses
(`reference/ea-Object.cpp:545-548`). The flag starts FALSE in the
constructor (`:220`), so the setter always reaches
`Player::friend_applyDifficultyBonusesForObject`
(`reference/ea-Player.cpp:3370-3402`). In a single player game that
scales the max health by
`<Human|AI>SoloPlayerHealthBonus_<difficulty>`, preserving the
ratio and skipping a factor of 1. It then sets the controller's
`SOLO_<HUMAN|AI>_<EASY|NORMAL|HARD>` weapon bonus condition (bits
16-21). The difficulty is the AI's own, or the script engine's
global difficulty for a player without an AI. The port used to set
the flag without applying anything. Every campaign and challenge
map then diverged at frame 1, because retail's AI objects carry
`m_weaponBonusCondition 00100000` (SOLO_AI_NORMAL) in the
per-object CRC. The port now follows retail's order: the flag
starts false, and the setter runs after the upgrade modules and
before the battle plan bonuses. The `OBJECT_ALLOW_BONUSES` script
action (`doEnableOrDisableObjectDifficultyBonuses`,
`reference/ea-ScriptActions.cpp:6363-6374`) uses the same setter on
every live object in the original's list order (newest first).
Multiplayer and skirmish games are unchanged, because the apply
step needs `GAME_SINGLE_PLAYER`. Test:
`crates/logic/tests/scripts/solo_difficulty_bonus.rs`.

### Note 403

A map's Science blocks override the stored science.
`ScienceStore::friend_parseScienceDefinition` under
`INI_LOAD_CREATE_OVERRIDES` (`reference/ea-Science.cpp:194-217`)
handles a known science by copying its final override, root
sciences included. It reads the block into that copy and calls
`addRootSciences` again, and every lookup reads the copy
(`getFinalOverride`). An unknown science is added to the store, as
at startup. The port loads its stores afresh for each game, so it
updates the stored science in place or appends the new one. A
second definition at startup is still `INI_INVALID_DATA`.
MD_USA03_END and MD_USA03_END1 redefine the America sciences in
`map.ini`. They now load; before, they stopped with "unsupported
map INI part".

### Note 405

A script counter or flag past the 255th shares slot 0.
`ScriptEngine::allocateCounter` and `allocateFlag`
(`reference/ea-ScriptEngine.cpp`) hand out slots 1 to MAX_COUNTERS-1
and return slot 0 once those are full. The timer countdown starts at
slot 1, so slot 0 is never decremented. The port grew its vectors
without bound; ShockWave defcon FFA6 names 257 counters, so its
`Catch0` timer expired in the port and fired scripts retail never runs.
Later names now share `spare_counter` and `spare_flag`, which the
snapshot saves as slot 0. sw15craft a3-defcon-ffa6 first mismatch 6412
-> 22341.

### Note 411

HAS_FINISHED_SPEECH and HAS_FINISHED_AUDIO wait for the event's
length.
`ScriptEngine::isSpeechComplete` and `isAudioComplete`
(`ScriptEngine.cpp:7292-7360`) keep each event asked about with the
frame it ends: this frame plus `REAL_TO_UNSIGNEDINT(getAudioLengthMS /
MSEC_PER_LOGICFRAME_REAL)`, however long ago the sound began. Asked on
or after that frame it is complete and forgotten. The lists are saved
in `ScriptEngine::xfer`. The port answered true at once;
`HAS_FINISHED_VIDEO` stays true. On GC_Stealth the lose script's
`HAS_FINISHED_SPEECH Taunts_Stealth095` (141 frames) is first asked on
frame 92, so retail reaches DEFEAT on 233, where the port defeated on
92. `getAudioLengthMS` is read by the host
(`iron_dunes_tools::audio_length`): a WAVE's `data` bytes times 1000
over its average bytes per second, whole milliseconds (for IMA ADPCM
the block count, not the `fact` sample count); an MP3's decoded
samples; the attack, sound and decay files' lengths summed.

Departure: a non-logical event's random sound, attack or decay index
comes from the audio random stream, which the logic cannot follow, so
the port takes the first. With no host (unit tests) every length is 0,
the old behaviour. GC_Stealth now matches all 354 retail frames;
GC_DemolitionGeneral and GC_LaserGeneral match through retail's end.

### Note 418

Object::setTeam neutralises a team of an inactive player.
If the team's controlling player is an observer or dead
(`!isPlayerActive()`), `Object::setTeam` swaps in the neutral player's
default team (`ea-Object.cpp:830-839`). Script teams recruiting a dead
player's units thus make them neutral. `capture::set_team` now
redirects (stock p3-beartown-hard-ffa4, 27013 → match). Test:
`joining_a_dead_players_team_makes_the_object_neutral`.

### Note 423

MAP_REVEAL_PERMANENTLY_AT_WAYPOINT reads (waypoint, radius, player, name).
The reveal's name is parameter 3 (`ScriptActions.cpp:6015, 7435`); the
port took it from parameter 0 (MD_USA02 1290 -> 1652). Test:
`script_reveal_permanent.rs`.

### Note 435

The logic reads the newest map.ini AIData override.
`AI::newOverride` makes each map.ini AIData block a copy of the link
ahead of it, parsed over, at the head of `m_aiData`, so every
`TheAI->getAiData()` read after the map loads sees the map's values.
The port parsed the overrides only for the logic CRC and gave the
logic the AIData.ini block. MD_CHI02's map.ini gives its GLA side
gatherers 2/4/6 and skill sets led by SCIENCE_MarauderTank, so the AI
can build "BG01 Base Defenders 02" (MD_CHI02 2170 -> 3000). The CRC
still writes the chain newest first, ending with the loaded block,
which the frame hook, snapshots and section CRCs take as `ai_base`.
Test: `campaign_game::a_map_ini_ai_data_block_is_the_ai_data_the_logic_reads`.

### Note 441

A map's rank level limit is at least 1.
`GameLogic::setRankLevelLimit` raises a limit below 1 to 1
(`GameLogic.h:230`). MD_ShellMap's script sets 0; retail then caps
skill points at rank 1's 0 (hooked addSkillPoints at 296: value 25,
level cap 1, point cap 0), where the port left them uncapped (+26).
MD_ShellMap 297 -> 3000. Test:
`pool_script_actions::a_rank_level_limit_below_one_is_one`.

### Note 458

A game's difficulty reaches its computer players.
`prepareNewGame` hands MSG_NEW_GAME's difficulty to
setGlobalDifficulty before startNewGame makes the players, so the
port sets `PlayerList::global_difficulty` from the game (headless
single player, `replay_start`). The AIPlayer constructor copies it
(ea-AIPlayer.cpp:104), a skirmish side's skirmishDifficulty
replaces it (ea-Player.cpp:909), and `get_player_difficulty` falls
back to the global (ea-Player.cpp:1551-1558). Now
difficulty-dependent: AIAttackSquadState::chooseVictim
(ea-AIStates.cpp:5928-6022; the controlling player's difficulty,
HARD for a CMD_FROM_PLAYER order, NORMAL when
ChooseVictimAlwaysUsesNormal is set; EASY draws
GameLogicRandomValue(0, n-1) over the live selectable members,
NORMAL keeps the closest-on-squad filter, HARD takes the first live
member); setTeamTargetObject, which returns at once on EASY
(ea-Team.cpp:1503-1515); checkForSupplyCenter's gatherer count from
the easy, normal or hard entry (ea-AIPlayer.cpp:195-215); and team
production conditions, which use the owner's difficulty. Oracle
tooling: mission_oracle.sh gains IRON_DUNES_MISSION_DIFFICULTY and
a stock-build-only IRON_DUNES_CHALLENGE_GENERAL cave; its oracle
runs since 467, and the eight challenge maps match through 3002 in
that context. The shell
menu's TheChallengeGenerals difficulty and the client FPS argument
are not modelled.
