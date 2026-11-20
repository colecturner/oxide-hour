# Tools and harness

The replay tool, retail reference traces, the RNG log, screenshot comparison
and scripted shell clicks.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 14

`crates/port-tools/src/replay.rs` and `main.rs` implement
`oxide-hour-tools replay <file.rep>`: it reads `IRON_DUNES_INSTALL`, an
optional `IRON_DUNES_REPLAY_CORPUS` user-map root and
`IRON_DUNES_REPLAY_FRAMES`, loads `Maps\MapCache.ini` and loose user
maps, `map.ini`, the REFPACK map, the logical map, terrain and height
map, starts the game with `start_replay_game`, places map objects and
network starts, runs the initial partition update and
`PlayerList::newMap`, then advances `frame::update_frame`.
`formats::replay::ReplayCommand`s become `GameMessage`s scheduled by
their recorded frame. The strict milestone comparison takes the k-th
distinct recorded `MSG_LOGIC_CRC` group and compares it with the CRC
computed on frame `100*k`, never the record's delivery frame; a mismatch
prints the per-section digests and stops. The current Kana 2v2 result
(`11-25-57_2v2_Kana_HardAI_Erbolat_Hulk.rep`, 1,125 commands) is 101
frames (0 through 100) with no stop and a first CRC mismatch; the last
measured run gives computed frame 100 `715BE48C` against the recorded
delivery frame 111 player 4 `52616B65`. Diagnostic frame 0 is
`B421E3DF`; the frame-100 sections are Objects `D1EAA360`,
GameLogicRandomSeed `7761892E`, PartitionManager `8EC5739F`, PlayerList
`B0CA6C18` and AI `8FE28841`. The divergence is
expected in the object, seed, partition or post-start simulation state
rather than the audited start path; a reference trace that localises the
first differing section is still needed. Replay recording and header
version/CRC validation remain unported.

### Note 15

Retail reference traces: `tools/retail_crc_trace.sh` replays a `.rep`
with the community `vc6-releaselog` build linked against the static VC6
runtime (Wine's `msvcrt.dll` changes floating-point results, so the DLL
build mismatches retail) and writes `-SaveDebugCRCPerFrame` frames;
`replay --crc-dump <dir>` writes the port's frames in the same format and
`tools/crc_trace_diff.py` compares them. All 10 corpus traces reproduce
their recorded CRCs. Start-of-game parity fixes from these traces:
`Data\INI\ChallengeMode.ini` is loaded at startup
(`ChallengeGenerals::init`, `reference/ea-ChallengeGenerals.cpp:60-65`),
so locked generals (the boss general) leave the random-faction pool and
`populateRandomSideAndColor` draws the retail templates and colors;
`GameSlot::setState` keeps the stock GUI labels (`Open`, `Easy Army`,
`Medium Army`, `Hard Army`, `Closed`) as the slot name, which feeds
`playerDisplayName`; recorder-multiplayer `startNewGame` selects each
active player's first `KINDOF_COMMANDCENTER` through `selectObject`,
consuming one temporary `AIGroup` id per player
(`reference/ea-GameLogic.cpp:2289-2305,2373-2381,2619-2666`); and
`Object` construction ends with `updateWeaponSet`, so units carry their
weapons at the first CRC. With these, the Kana frame-100 object list
(327 objects, templates, owners and weapons) matches retail; the
remaining differences are `getTransformMatrix()` bits on 195 objects
(static map objects included), one construction health, the random
seed, and the partition, player-list and AI sections downstream of them.

### Note 16

Per-draw RNG parity: the oracle built with `DEBUG_RANDOM_LOGIC` logs
every logic draw with its caller, `replay --rng-log` writes the port's
draws in the same format and `tools/rng_trace_diff.py` aligns them.
Fixes from it: `AIStateMachine`'s constructor makes three
`AIAttackMoveStateMachine` sub-machines (`AI_ATTACK_MOVE_TO` and both
`AI_ATTACKFOLLOW_WAYPOINT_PATH_*`), each entering `AI_IDLE` and drawing
its own idle offset before the main machine's
(`reference/ea-AIStates.cpp:690-696,1328,3518-3519,4373-4374`);
`MSG_SET_RALLY_POINT` builds a temporary `LocomotorSet` with a
`BasicHumanLocomotor` (three constructor draws) before its path check;
and `Object::setWeaponSetFlag`/`clearWeaponSetFlag` reload the weapon
set immediately, so a dozer building or repairing frees its
mine-clearing weapon (`reference/ea-Object.cpp:3054-3073`,
`reference/ea-DozerAIUpdate.cpp:779,786`). All 10 corpus replays now
match retail draw for draw and in `RandomSeed` through frame 100;
`!Golden Replay #1` matches every object field there, leaving the
partition (shroud) section, and the other replays also differ in
moving-unit transforms.

### Note 392

Mission parity check without replays.
Retail records no single-player game: `RecorderClass::updateRecord`
skips `MSG_NEW_GAME` when the mode is `GAME_SINGLE_PLAYER`
(`reference/ea-Recorder.cpp:487`, "replays have been cut for
them"). Playback is a multiplayer session whenever a slot is
occupied (`isMultiplayer`, `:1589-1600`), so `startNewGame` always
runs `prepareForMP_or_Skirmish`
(`reference/ea-GameLogic.cpp:1313-1316`) and a mission map becomes
a skirmish. A challenge also needs a current campaign, which
playback never has (`ea-ScriptEngine.cpp:5805`,
`ea-GameLogic.cpp:2097-2144`). So the check starts the map instead,
as the debug-only `-file` does: `GameEngine::init` appends
`MSG_NEW_GAME(GAME_SINGLE_PLAYER, DIFFICULTY_NORMAL, 0)` and calls
`InitRandom(0)`, with no campaign (community
`GameEngine.cpp:693-714`). `tools/mission_oracle.sh` patches a
debug oracle build (`tools/mission_oracle/mkmission.py` finds
`parseReplay`'s hook by its bytes in the rng and or16 builds) so
`-replay <map>` writes `m_initialFile`. With `-ReplayCRCInterval 1`
the solo game logs every frame's CRC (community
`GameLogic.cpp:3762-3789`). Two retail runs agree for 300 frames.
`oxide-hour-tools mission-crcs <map> <frames> [--high-lod]` is the
port's side; `IRON_DUNES_MISSION_DUMP=dir:from:until` writes
`DebugFrame` dumps, and `IRON_DUNES_CRC_TRANSFORMS=vel` logs
physics velocity as `generalszh-or16-vel.exe` does.

### Note 412

audio-render hears from retail's replay start camera by default.
The retail oracle runs `-headless`, so no view sets the audio listener
and it stays at the world origin. `audio-render --headless` hears from
the origin to compare against it. Without the flag, the listener is
retail's replay start camera (`retail_start_view`, as `watch3d
--retail-view`), which is what a player watching the replay hears. With
the origin listener, ShockWave a7 frames 3000-14983 differ from retail
by 20 requests in total (45632 before).

### Note 474

The harness camera stands MaxCameraHeight above the pivot.
Harness only. `watch3d --retail-view --at X,Y,Z` models the
screenshot oracle, a GeneralsGameCode build, in which
getCameraOffsetZ is m_pos.z + MaxCameraHeight and setZoomToDefault
zooms to getMaxZoom: the eye stands MaxCameraHeight above the
logged pivot. Retail 1.04 keeps its pivot at the start's ground
level, at most 120, with the eye at the highest nearby terrain
sample plus MaxCameraHeight above zero. The two differ only on
starts above 120 (ShockWave's Urban maps, 156.25): wy3 0.278 ->
0.953 and wb4 0.260 -> 0.904. Without Z the 1.04 camera is kept. No
game camera changes.

### Note 477

Harness: the screenshot comparison renders one frame early.
Harness only. tools/compare_retail.sh renders the port at the
retail shot's frame minus SHOT_LAG (default 1), because the
screenshot oracle copies its back buffer when it logs the frame's
CRC, before that frame's update runs. The output keeps the name
port-FRAME.png. The --play path is unchanged. Mean score gain over
the 32 scenes: +0.004.

### Note 487

Scripted shell clicks go down and up four passes apart.
A `--shell-script` click goes down at its pass and up
CLICK_UP_PASSES (4) later, as retail's screenshot script sends it,
and a push button acts on the up. Score-screen and in-game menu
clicks are unchanged. buttonCredits keeps the main menu up while
its MainMenuDefaultMenu reverse runs and starts CreditsMenuInit
when the transitions finish, taking no clicks meanwhile. Retail's
credits text still runs 4 passes behind, probably from its pass
counter advancing during the loads; this affects only the shot
harness. Client only.
