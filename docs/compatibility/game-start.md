# Starting a game and making objects

What `startNewGame` does, in order, and how objects are created and
initialised.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

## Findings on starting a new game

`PlayerList::newGame`, `Player::init` and `initFromDict`,
`Handicap::readFromDict` and `TeamFactory::initFromSides` with
`TeamTemplateInfo` and `TeamPrototype` are ported from both trees
(`reference/logic.json`); the parts a new game sets are kept, with each
player's rank and sciences, and objects, energy, AI, scores and the user
interface are not.

1. Order: `GameLogic::startNewGame` loads the terrain logic (waypoints
   snapped to the previous terrain), validates the sides, resets the team
   factory (ids from 1 again) and then runs `newGame`, before the terrain
   logic's `newMap`. Teams' homes therefore take waypoint heights from
   before `newMap`.
2. The player list: 16 players, each reset as neutral (white, named "",
   allied with itself, other relationships kept), one in use. A named
   side takes the next player; the neutral side is skipped. A player
   whose faction is unknown stays neutral-like apart from its name.
   Template money of 0 becomes the game info's starting cash, or
   `GameData`'s `DefaultStartingCash` without a game info (a campaign);
   `playerStartMoney` is then deposited as unsigned. Colors are or-ed with
   `0xff000000`; a night color defaults to the day color. A template's
   handicap is never parsed, so it starts at 1, then `HANDICAP_<type>_<thing>`
   reals override it. `initFromDict` clears the relationships. `init`
   first resets the per-game state: `skillPointsModifier` to 1.0 and
   `attackedFrame` to 0, `radarDisabled` false with the radar counts
   zeroed, `cashBountyPercent` to 0.0 and `unitsShouldHunt` to false. It
   ends with `resetRank`: rank 1, purchase points from the template's
   `IntrinsicSciencePurchasePoints` and rank 1, and `resetSciences`,
   which copies the template's `IntrinsicSciences` as listed (duplicates
   kept) and then adds each science rank 1 grants that is not yet known.
   It then clears `sciencesDisabled`, `sciencesHidden` and the
   special-power ready timers. Sciences added through `add_science` are
   noted for `PLAYER_ACQUIRED_SCIENCE` once scripts run; those a player
   starts with are not. `Player::init` also zeroes the battle-plan counters
   and `m_logicalRetaliationModeEnabled` (`reference/ea-Player.cpp:322-327,533`);
   both are modelled.
2a. The light CRC's player part (`crates/logic/src/team/player_crc.rs`)
   adds the player count as an `Int`, then each player below the count in
   order, including the neutral player 0. Each player adds a one-byte
   `Bool` for `m_battlePlanBonuses != NULL`, then `m_skillPoints` and
   `m_sciencePurchasePoints` as `Int`s. When `m_battlePlanBonuses` is
   allocated, its fields follow the presence byte in `Player::crc`'s order
   (`reference/ea-Player.cpp:3971-3992`), not struct order: armor and sight
   `Real`s, the bombardment, hold-the-line and search-and-destroy `Int`s,
   then the valid and invalid `KindOfMaskType`s. In CRC mode each mask is
   a one-byte `xferVersion` of 1, then `xferUser(this, sizeof(this))`: the
   size of the pointer, so the 32-bit retail build hashes only the low 32
   mask bits. Retail allocates the bonuses on the first plan and never
   frees them, so after the last plan packs the presence byte stays 1 with
   neutral fields. Plan changes, new objects, new projectiles and team changes
   apply or remove the bonuses on objects (body damage scalar, sight and
   shroud range, `WEAPONBONUSCONDITION_BATTLEPLAN_*`), and a plan change
   paralyzes the valid members. An active bombardment center idles and
   recenters its turret before packing and stays active until the turret is
   in its natural position; a center without an AI never packs, as in
   `reference/ea-BattlePlanUpdate.cpp:364-392`.
   `Object::setWeaponBonusCondition`/`clearWeaponBonusCondition` change a
   bonus bit and, when it actually changed, run
   `WeaponSet::weaponSetOnWeaponBonusChange`
   (`reference/ea-Object.cpp:4674-4697`): each occupied slot's
   `Weapon::onWeaponBonusChange` recomputes its bonus and restarts a
   reloading clip's or between-shots weapon's delay
   (`reference/ea-Weapon.cpp:1959-1998`,
   `reference/ea-WeaponSet.cpp:417-427`). Money,
   upgrades, sciences, `m_skillPointsModifier` and the other `Player::xfer`
   fields are deliberately not included, as in retail 1.04. The frame hook
   invokes the whole light CRC at the recorded interval (replay finding 12).
2b. Campaign start (`game_logic::start_campaign_game`): adds the replay
   observer side and its team, validates the sides, resets the team
   factory and runs `PlayerList::new_game`, then creates the script engine
   with `script_engine::new_map_for_players` and sets
   `VICTORY_NOBUILDINGS`. It deliberately does not run skirmish side
   preparation, inject slot sides, load terrain, run `PlayerList::new_map`
   or add challenge relationships; the caller does those around it. The
   campaign branch is a helper only: production `startNewGame` does not
   call it yet.
2c. Game mode and victory tracking: `PlayerList` carries retail's
   `GameMode`, whether `TheNetwork` and `TheSkirmishGameInfo` exist, and
   the local slot number. `start_campaign_game` and `start_challenge_game`
   run the single-player branch and set `GAME_SINGLE_PLAYER`; staged
   skirmish sides set `GAME_SKIRMISH` in `new_game` unless the caller
   chose LAN or Internet. `PlayerList::victory_is_tracked` mirrors
   `RecorderClass::isMultiplayer` (false for `GAME_SINGLE_PLAYER` and
   `GAME_SHELL`; otherwise a network or skirmish game info is required)
   and requires a local slot or an observer, and `update_victory` returns
   at once when it is false. Recorder replay slot data is modelled by
   `start_replay_game` (replay finding 13).
3. Player type: `Player::initFromDict` uses the saved skirmish sides
   staged by `game_logic::prepare_skirmish_game_sides`. An occupied slot's
   side with `playerIsSkirmish` true becomes a skirmish computer only when
   one of those saved sides has its player template; with none it is
   forced human, as on a direct `PlayerList::new_game` without skirmish
   preparation. A side without the mark is human when `playerIsHuman` is
   true, else a campaign computer. `prepare_skirmish_game_sides` saves the
   sides, teams and slot dictionaries, and `PlayerList::new_game` runs the
   branch after the caller's `SidesList::validate_sides`; the full
   `startNewGame` is still not integrated, and `start_campaign_game` and
   `start_challenge_game` cover only their single-player branches. Human
   players are preorder when
   `playerIsPreorder` is true. `NewGameContext::force_skirmish_ai` still
   gives every computer a skirmish AI (`AIData`'s `ForceSkirmishAI` is not
   read here); the skirmish helper does not set it.
4. The local player: the last side with `multiplayerIsLocal` true, else,
   without a network, the first human. Failing both, the player at index
   1 is made human and local when there are two sides or more: the list
   is indexed by side count, so that can be a player not in use. In
   practice the observer (below) is human, so a map without a human side
   gives control to the observer: 88 stock maps do.
5. Teams: each team's owner is found by name among the players in use
   (the neutral player otherwise). Names are keyed in the original's order:
   owner, the template's keys, then the team name. A prototype with a name
   already entered is kept in its owner's list but not entered in the
   factory, so lookups find the first. A unit slot counts when its
   maximum is above 0 and its type exists. The home is the last waypoint
   with the name. Missing `teamIsAIRecruitable` is false, and missing
   `teamAggressiveness` is `AI_NORMAL`. Each singleton gets an inactive
   team as its prototype is made (retail activates it; a map-load
   singleton stays inactive here). A team created with
   `teamExecutesActionsOnCreate` records its production condition;
   `create_team` activates the team, and `ai_team::create_inactive_team`
   runs the matching script when the object list has a script engine,
   while map-load creation only records it. A team that is
   not a singleton gets a team when `findTeam` first asks for it.
6. Relationships and default teams, by side: each listed enemy and ally
   found by name (tokens split on spaces, tabs and line breaks), then
   allied with itself and, except for the neutral player, neutral to the
   neutral player. Each player's default team is `team<name>`, activated.
7. The observer: `startNewGame` adds a human `ReplayObserver` side to
   every game (the condition limiting it to replays is commented out),
   after any multiplayer sides and before `validateSides`: the
   `FactionObserver` template (the faction is left out if there is
   none), the first multiplayer color by day and night, start index 0,
   not multiplayer-local, with no allies or enemies, and its singleton
   team `teamReplayObserver`. A full sides list drops the side but keeps
   the team. The original crashes without a multiplayer color. The
   observer template makes the player an observer and dead.
7a. Skirmish sides: `SidesList::prepare_for_mp_or_skirmish` saves every
   side and team, clears the live teams, and removes non-`FactionCivilian`
   sides while more than one remains, keeping the last. It reports whether
   no saved non-civilian side has a script or group.
   `game_logic::prepare_skirmish_game_sides` then, when scripts are needed,
   clears the saved teams and parses and merges the bytes of
   `Data\Scripts\SkirmishScripts.scb` (a missing or malformed file leaves
   them cleared), adds each slot's side and singleton `team<slot>`, and
   stages the saved sides, teams and slot dictionaries. `PlayerList::new_game`
   runs `Player::initFromDict`'s skirmish branch through
   `add_skirmish_player_side` after the caller's `validate_sides`. A
   computer slot takes its skirmish side's scripts, drops the teams it
   owned, copies the skirmish teams with qualified names and script hooks
   and the slot's unqualified owner, adds a qualified default team when
   absent, keeps `playerIsSkirmish`, sets `playerIsHuman` false and its
   start index, and changes only its display name to the qualified name;
   its `m_playerNameKey` stays the slot's unqualified `playerName`. It does
   not set `ForceSkirmishAI`. A human slot, or a skirmish-marked slot with
   no matching skirmish side, is made human and, when a Civilian side
   exists, takes its scripts, which are consumed. `ScriptList::duplicate_and_qualify`
   deep copies and appends the qualifier to script and group names and to
   `SCRIPT`, `TEAM` (except `<This Team>`), `COUNTER`, `FLAG` and
   `SCRIPT_SUBROUTINE` parameters; `SIDE` changes only when its qualified
   spelling equals the template player's qualified name, and then to the
   slot's unqualified `playerName`. The standard file's
   `PlayerScriptsList` lists are matched to the saved sides by `playerName`
   (unknown names dropped), `ScriptsPlayers` version 2 and later reads
   `readDicts`, a name count and the names, each followed by a discarded
   dictionary when `readDicts` is nonzero, and `ScriptTeams` keeps only
   teams owned by a saved side; the merge replaces the saved teams with
   those and gives each list to the first matching side.
   `startNewGame` does not call these helpers yet; `PlayerList::new_game`
   does apply the staged branch, so a skirmish-marked occupied slot whose
   saved side matched becomes the skirmish AI and teams owned by its
   unqualified name resolve to that player, not neutral. A marked side
   with no match is made human. The slot's unqualified `team<slot>` default
   team is removed and not re-added; the qualified default team is added
   when absent. `Player::initFromDict` reads the slot's
   `skirmishDifficulty` into the skirmish AI's difficulty
   (`reference/ea-Player.cpp:908-917,1551-1558`), and
   `Player::getPlayerDifficulty` returns it, or normal where retail reads
   the script engine's global difficulty.
7b. Challenge campaign relationships: `PlayerList::apply_challenge_relationships`
   runs `startNewGame`'s challenge block after `newMap`. With a `ThePlayer`
   player in use, each other player's default team is tested through
   `Player::getRelationship` (a team override first, then the controlling
   player's override, else neutral); every enemy found becomes a mutual enemy
   of the local player in player order, while allies and neutrals are left
   alone and the source player is skipped. Without one, the local player is
   allied with itself and mutual enemies with every player in use except the
   neutral player and the player named `PlyrCivilian`, which are neutral; both
   directions are written in player order. A local player not in use is a
   no-op, where retail asserts and would crash. `GameLogic::startNewGame` is
   not integrated yet.
7c. Challenge start (`game_logic::start_challenge_game`): a challenge's
   only occupied slot is the local human general, so retail does not run
   `prepareForMP_or_Skirmish`. The helper adds the slot's side and
   singleton `team<playerName>` after the map's sides, then the replay
   observer, validation, team reset and `PlayerList::new_game`, and
   creates the script engine with `VICTORY_NOBUILDINGS`; the caller places
   objects and applies the challenge relationships. The map's authored
   sides and unqualified teams therefore stay as loaded, so an opponent's
   `originalOwner` team resolves to that opponent rather than the neutral
   player. It is not wired into production `startNewGame`.
8. Placing map objects (a new game, not a saved one), after the terrain
   logic's `newMap`: objects with a road or bridge point flag, or without
   a template, are skipped. A first pass makes the bridges and the pieces
   to walk on top of walls, on the neutral player's default team. The
   second pass renames `AmericaTankLeopard` and `AmericaVehicleHumVee`
   (`handleNameChange`) and looks their templates up again, then skips
   bridge-like objects, and shrubbery without `UseTrees`. Optimized trees
   become client drawables only; props, and fluff (cleared by building,
   with no fence width) when it is forced to props, go to the terrain
   visual. Everything else is a logic object on the team its
   `originalOwner` names (`validateTeam`: `findTeam`, which creates the
   first team of a prototype that is not a singleton, else the neutral
   default team), which is activated. Each lands at its height plus the
   ground's, its angle normalized again. Fluff is forced to props unless
   the static LOD is high (or custom with volumetric shadows), and always
   in multiplayer recordings, as are trees; these are options here.
   Bridges and logic objects are made as each is reached (so their name
   keys interleave with `validateTeam`'s), take the angle and then the
   position, and the team asked for is activated after its object is
   made. Before the first pass, the terrain logic's `newMap` adds the
   terrain's bridges (`addBridgeToLogic`): each `Bridge` takes its
   corners' bounds and makes a `GenericBridge` object (with no team, so
   the neutral player's default), put at the middle of its first left
   and last right corners, given the first point's map properties, and
   turned toward the to side (its left edge's `Coord2D::toAngle`, an
   arc cosine); its towers are not made. The pathfinder gives each the
   first unused layer above the ground (`addBridge`; the ground once 14
   are taken). The bridges then take their objects' damage states
   (`updateBridgeDamageStates`); one made rubble is an error. The
   pathfinding layer of objects (all stay on the ground, including any
   on a bridge), and registering landmark bridges and wall pieces with
   the terrain and the pathfinder are not ported yet.
8a. Initial network buildings and units (a new game, not a saved one):
   after map-object placement and before the initial partition update and
   `PlayerList::newMap`, each supplied occupied slot resolves
   `Player_<startPos+1>_Start` and `Player_<startPos+1>_Rally` by exact
   name. `placeObjectAtPosition` makes the template on the player's default
   team at the start waypoint's ground height, facing its template's
   `PlacementViewAngle`; its create modules run `onBuildComplete`, its team
   is activated, and its footprint enters the pathfinder. A non-immobile
   object with an AI also takes an adjusted destination, and the caller's
   position moves with it. `onStructureConstructionComplete` remakes the
   footprint, counts the building's power for its controlling player and
   tells the AI (scores, EVA and UI are not logic). A missing start
   waypoint, an empty `StartingBuilding`, or a missing starting-building
   template places nothing; the last is a deliberate port no-op where the
   original asserts and throws. A missing rally waypoint uses the command
   center's position less half its bounding-sphere radius on Y. Up to
   `MAX_MP_STARTING_UNITS` nonempty `StartingUnitN` names are placed there
   with `PartitionManager::findPositionAround` between 0.7 and 1.3
   bounding-sphere radii, one logic random start angle, and a partition
   update before each search; a missing unit template places nothing for
   that unit (also a port no-op where the original asserts and throws).
   An off-map ring candidate is rejected as in `tryPosition`;
   only an off-map search center is returned unchanged. `NetworkStartSlot`
   and `place_network_buildings` expose the ordered loop over occupied
   slots; the caller supplies placeable, non-observer slots.
   `place_challenge_network_buildings` additionally skips a slot whose
   player template names a challenge general whose `StartsEnabled` is
   false, matching the case-insensitive lookup; a template no persona
   names is placeable, and an out-of-range template index is `InvalidData`
   instead of the original's null dereference. Old factions remain the
   caller's filter. The general `GameLogic::startNewGame` call site is not
   wired yet; the headless gate and scenario core call the per-player
   helper, and production does not call the challenge helper.
8b. Script sides and players: `ScriptEngine::new_map_for_players` resolves
   each side's `playerName` through `PlayerList::find_player_with_name_key`.
   This is a deliberate compatibility deviation from retail, which sets
   `m_currentPlayer = ThePlayerList->getNthPlayer(i)` by side index
   (`reference/ea-ScriptEngine.cpp:5577-5580`). Retail puts the neutral
   player at index 0 and skips the neutral side, but a skirmish start leaves
   the live sides as civilian, slot sides, observer and neutral, so side
   and player indexes diverge. The name lookup keeps `<This Player>` and
   player-parameter actions on the side's named player; a side with no
   matching player runs with no current player. Side order, script, action,
   condition and random-draw order are unchanged. `script_engine::new_map`
   keeps retail's side-index mapping for callers whose sides are built in
   player order. The headless gate and scenario core use
   `new_map_for_players`; `game_logic::start_campaign_game` creates the
   campaign branch's engine with it, but production
   `GameLogic::startNewGame` does not call that helper yet, so production
   does not use the side-to-player mapping.
8c. Challenge script names (`ThePlayer`, `teamThePlayer`): when the
   current campaign is a challenge, `ThePlayer` resolves to the local
   player and `teamThePlayer` to that player's default team; the enemy
   fallback skips a human whose player name key is `ThePlayer`. Without
   the flag both stay ordinary names. The fallback keeps the original
   loop's quirk: a skipped `ThePlayer` that is the last player is still
   returned. `new_map_for_campaign` carries the caller's
   `Campaign::is_challenge_campaign`; production does not call it yet.
9. The community tree matches these, except that `createInactiveTeam`
   returns null where EA's throws, and its `newGame` also assigns slot
   indices from the game info.

On a Steam 1.04 installation, a campaign-style new game on every stock map
(after `GameData.ini`, `Science.ini`, `Multiplayer.ini` and
`PlayerTemplate.ini`, with the observer added) makes 1,901 players (365
human) and 7,975 team prototypes, as many as the maps have sides and teams
plus the observer's, with 2,586 teams; every player in use has a default
team. With every startup INI file loaded and fluff left as objects, placement makes 229 bridges,
92,594 trees, 73 props and 91,351 logic objects, every one with a team:
9,323 of them on the neutral player's default team. 139 of the 91,580
objects made are a build variation of the template the map names.
Before them the terrain's 219 bridges each make a `GenericBridge`.

## Findings on making objects

Sources: `ThingFactory::newObject`, the `Object` constructor,
`Object::initObject`, `onVeterancyLevelChanged` and `setTeam`
(`Object.cpp`), `ExperienceTracker`, the create modules,
`Player::becomingTeamMember` and `getProductionVeterancyLevel`, and
`GameLogic`'s object IDs and list, in both pinned trees (see
`reference/logic.json` and `reference/game_data.json`).

1. A template with build variations is replaced by one picked with
   `GameLogicRandomValue(0, count - 1)`; a pick naming no template keeps
   the template asked for.
2. IDs start at 1 (`GameLogic::reset`) and are allocated before the
   modules; the counter wraps as an unsigned int. `registerObject`
   prepends each object to the object list, so the original walks its
   objects newest first.
3. `setTeam`: no team means the neutral player's default team, and so
   does the team of an inactive (observer or dead) player. The object is
   prepended to the team's members, and its original team name is the
   team prototype's name. Joining a team of any player but the neutral
   one looks for an `AutoDepositUpdate` (allocating that name key) in the
   module array, which is allocated but not yet filled: the original
   reads whatever the allocator left there. The port finds no module.
4. Helper modules come before the template's behavior modules, in this
   order: the special model condition helper on every object; the status
   damage and subdual damage helpers unless a module is named
   `InactiveBody` (case-sensitive); the repulsor helper when `AIData`
   enables repulsors and the template is `CAN_BE_REPULSED`; the defection
   helper unless it is `SHRUBBERY`; and the weapon status, firing tracker
   and temporary weapon bonus helpers when any weapon set slot names a
   weapon (`Weapon = PRIMARY None` names none). Each helper's tag is a
   static name key made on first use, as is `PhysicsBehavior` after the
   first behavior module.
5. Vision range and shroud clearing range come from the template, a
   shroud clearing range of -1 (the default) taking the vision range.
   Construction is complete (-1), the layer is the ground, and the
   occlusion delay counts from the current frame.
6. The experience tracker starts at the level the controlling player
   produces the template at (looked up by its name key, which allocates
   it), with that level's required experience; regular otherwise.
   `initObject` turns on difficulty bonuses, which only change single
   player objects.
7. Update scheduling. An update module's priority is its next call frame
   shifted up two bits with its phase below (initial, physics, normal,
   final); the frame is capped at `UPDATE_SLEEP_FOREVER` (0x3fffffff).
   `setWakeFrame(delay)` asks for frame `now + delay`. While the object
   is being made (not yet in the object list) it only stores the frame,
   and does nothing when the frame is unchanged, or when a module awake
   this frame (after frame 0) asks for the next one. The phase stored is
   that of the class whose code is running: C++ dispatches virtual calls
   in a constructor to the class being constructed, so a base class
   constructor stores its own phase. AI modules (`AIUpdateInterface` and
   the 14 registered modules derived from it, including
   `FlightDeckBehavior`) update in the initial phase, `PhysicsBehavior`
   and `RailroadBehavior` in the physics phase, the firing tracker and
   weapon status helper in the final phase, and the rest in the normal
   phase.
8. The helpers: those derived from `ObjectHelper` sleep forever from its
   constructor, in its normal phase; the status damage, subdual damage
   and temporary weapon bonus helpers repeat that, which changes nothing.
   The weapon status helper then wakes next frame in its own final phase.
   The firing tracker, an `UpdateModule` itself, sleeps forever in its
   final phase.
9. Ported behavior constructors, in module order, after the helpers:
   - `AutoHealBehavior`: an initially active one gives itself its upgrade
     (`giveSelfUpgrade`: upgrade FX, removals, then waking next frame) and
     then sleeps `GameLogicRandomValue(1, HealingDelay)` frames; an
     inactive one sleeps forever.
   - `HordeUpdate`: sleeps `GameLogicRandomValue(1, UpdateRate)` frames,
     remembering the current frame as its last refresh.
   - `StealthDetectorUpdate`: enabled unless `InitiallyDisabled`; an
     enabled one sleeps `GameLogicRandomValue(1, DetectionRate)` frames,
     a disabled one forever.
   - `EnemyNearUpdate` and `CheckpointUpdate`: a scan delay of
     `GameLogicRandomValue(0, ScanDelayTime)` and no wake frame; the
     checkpoint also keeps the object's geometry minor radius.
   - `AIUpdateInterface`, the base of every AI module (the derived
     constructors are not ported): first each turret, main then
     alternate. A turret controlling no weapon slot is invalid data. Its
     angle and pitch start natural, and its state machine enters the
     idle state, which schedules the next idle scan
     `GameLogicRandomValue(MinIdleScanInterval, MaxIdleScanInterval)`
     frames on (both default to 9,999,999, an equal range that still
     draws). The object's AI module is not set yet, so the mood check is
     not reset and the state does not sleep. Then `chooseLocomotorSet`
     makes the normal set's locomotors, in order, each drawing
     `GameLogicRandomValueReal(-PI/6, PI/6)` for its wander angle,
     `(PI/40) * (GameLogicRandomValueReal(0.8, 1.2) / WanderLengthFactor)`
     for its increment and `GameLogicRandomValue(0, 1)` for its direction
     (`PI` is `3.14159265359f`; `PI/6` and `PI/40` are the same floats
     whether folded in single or double precision). Limits start at
     `BIGNUM` (99,999), the braking factor at 1, and the donut timer
     75 frames on. The set gathers its locomotors' surfaces and whether
     any is downhill only. The set is chosen when the template's AI data
     has a normal set at all: the parser's emptiness check uses the
     map's `operator[]`, which makes an entry, so a set of only `None` is
     chosen though empty, while no set leaves the set invalid. Last, the
     module wakes next frame in the initial phase (`SLEEPY_AI`).
     Choosing the current locomotor asks the pathfinder about the cell
     at the origin, where the object still is, and is not ported.
   - `MobMemberSlavedUpdate`: waits `GameLogicRandomValue(0, 20)` frames,
     then draws a personal color, red, green and blue each
     `GameLogicRandomValueReal(0.2, 0.4)` (the drawable no longer uses
     it).
   - `ParachuteContain`: pitch and roll rates of
     `GameLogicRandomValueReal(-max, max)` for `PitchRateMax` and
     `RollRateMax`, and the object becomes `PARACHUTING`. Its
     container part is ported: it holds a rider, releases it with
     `ALLOW_TO_FALL` and a zero-force wake, and on death drops it with
     `IS_IN_FREEFALL`. On release, a skirmish AI's rider hunts; another
     player's rider leaves through the exit of the building that
     produced its transport when that exit uses the spawn rally point,
     and otherwise idles, before the water and impassable deaths.
   - `EMPUpdate`: its die and fade frames are the current frame plus
     `Lifetime` and `StartFadeTime`, converted through a float
     (`REAL_TO_UNSIGNEDINT`: truncated, then rounded), so sums beyond
     2^24 lose precision; then a target scale of
     `GameLogicRandomValueReal(TargetScaleMin, TargetScaleMax)`, and the
     object's orientation becomes `GameLogicRandomValueReal(-PI, PI)`,
     normalized. Its update logic (`properties::update_emp`) runs the
     disable attack at `tint_env_play_frame` and kills the pulse at
     `die_frame`, and the frame loop dispatches it. `OpenContain` and
     `MobNexusContain` still stop by name; their update state is not
     modelled. `ProneUpdate` is dispatched (below). The attack treats only
     the fourteen `KINDOFMASK_FS` kinds as faction structures, so
     `FS_POWER` is spared;
     airborne non-`EMP_HARDENED` aircraft are killed. A
     `DisableFXParticleSystem` block consumes the original's logic-random
     footprint, height and initial-delay draws even though the client
     particles are not created. The drawable's scale, tint and color
     flash are client effects.
   - `LifetimeUpdate` and `DeletionUpdate` draw indirectly, through
     `calcSleepDelay`: a delay of `GameLogicRandomValue(MinLifetime,
     MaxLifetime)`, at least 1, which is both the wake delay and the die
     frame. A hulk's lifetime override applies only once a script sets
     it.
   - `StealthUpdate`: never wakes if `GrantedBySpecialPower`, otherwise
     next frame; innate stealth makes the object `CAN_STEALTH`. Its pulse
     phase is a client random value, not drawn from the logic stream.
   - `FireWeaponWhenDamagedBehavior`: an initially active one gives itself
     its upgrade (next frame), then wakes next frame if it has a
     continuous weapon and otherwise never. Its weapons are not modelled.
   - `BaseRegenerateUpdate`: never wakes when `GameData`'s
     `BaseRegenHealthPercentPerSecond` is 0, otherwise next frame.
   - `MinefieldBehavior` wakes next frame and makes the object
     `NO_ATTACK_FROM_AI`; its state (the regeneration and virtual mines
     from its data, and its scoot state and immunity list) is ported, and
     `GenerateMinefieldBehavior`'s (no target, nothing generated), which
     sets no wake frame.
   - Constructors that set only a wake frame. Next frame:
     `BunkerBusterBehavior`, `CountermeasuresBehavior`,
     `ParkingPlaceBehavior`, `PilotFindVehicleUpdate`,
     `PointDefenseLaserUpdate`, `PropagandaTowerBehavior`,
     `SmartBombTargetHomingUpdate`, `TechBuildingBehavior` and
     `WeaponBonusUpdate`. Never: `CommandButtonHuntUpdate`, the default,
     spawn point and supply center production exits, `FireSpreadUpdate`,
     `FlammableUpdate`, `NeutronBlastBehavior`, `PoisonedBehavior`,
     `PowerPlantUpdate`, `RadiusDecalUpdate`, `SpecialAbilityUpdate`,
     `SpyVisionUpdate`, `StickyBombUpdate`, `StructureCollapseUpdate`,
     `SupplyWarehouseCripplingBehavior`,
     `ToppleUpdate` (upright), and `SlowDeathBehavior` with the four
     derived from it (each rejecting a `ProbabilityModifier` below 1).
     Their own state is not modelled, except `SpyVisionUpdate`'s (below).
   - `GrantStealthBehavior` keeps its scan radius, starting at
     `StartRadius`, and wakes next frame; `OverchargeBehavior` starts
     inactive and asleep; `ProneUpdate` starts at zero prone frames and
     updates every frame; `SpyVisionUpdate` starts inactive and asleep,
     keeping its deactivation and disable frames; a
     `TempWeaponBonusHelper` starts with no condition and asleep. Their
     state is in `ModuleState` and is not serialized.
   - Those five modules update through the frame loop: GrantStealth grows
     its radius by `RadiusGrowRate` to `FinalRadius`, grants permanent
     stealth to living allies of its KindOf on the same map status, and
     destroys itself on the final scan; `WeaponBonusUpdate` every
     `BonusDelay` gives matching living allies in range and their contained
     objects its condition for `BonusDuration`, which the helper then
     clears; `OverchargeBehavior` drains its health per frame while active
     and turns off below its threshold, though nothing activates it yet;
     and `ProneUpdate` counts
     down and clears `PRONE` and `NO_ATTACK` at zero, while `goProne`
     sets the countdown to `Int(frames + actual damage dealt *
     DamageToFramesRatio)` and starts the effects on the transition;
     `SpyVisionUpdate` turns its marks off at the deactivation frame, or
     runs the self-powered duration and interval cycle, and wakes again
     from a disable.
    - `StructureToppleUpdate`: sleeps forever while standing; it keeps its
      standing topple state and the building height taken from the
      constructor's geometry until its death starts the fall, after which
      its falling update runs every frame until it sleeps forever.
   - `PhysicsBehavior` wakes next frame in the physics phase
     (`SLEEPY_PHYSICS` is defined).

   A delay below the lower bound makes an empty integer range, which
   returns the upper bound without drawing.
10. `onObjectCreated`, for each module in order once all are made and
    the experience tracker is set, still in the constructor. An AI module
    makes its state machine (each derived machine keeps the base's
    first state, `AI_IDLE`, as its default) and enters the idle state,
    which draws `GameLogicRandomValue(0, IDLE_COUNTDOWN_DELAY)` (60) as
    its sleep offset and resets the mood check of the object's AI module,
    the last one made, to now plus `ForceIdleMSEC`. A `JetAIUpdate` then
    chooses its `SET_TAXIING` locomotors, if named, which clears the set
    and draws for each locomotor again. On the stock maps every AI
    module enters the idle state and no jet has a taxiing set.
11. `registerObject`, at the end of the constructor, before `onCreate`:
    the object joins the front of the object list and the lookup table,
    and each update module, helpers first, is pushed onto the sleepy
    update heap. A module still at frame 0 (it set no wake frame) wakes
    on the current frame, or frame 1 on frame 0, in the phase of the
    module it is. `pushSleepyUpdate` appends and swaps up while the
    parent's priority is greater (strictly), so equal priorities keep
    the order they arrive in, as the original's heap does.
12. After the constructor, `newObject` runs each create module's
    `onCreate`, then `initObject`, which runs the upgrade modules
    (`updateUpgradeModules`): unless under construction or destroyed,
    each upgrade module not yet executed tries the controlling player's
    completed upgrades with the object's. `wouldUpgrade` needs
    activation conditions (`TriggeredBy`) and a non-empty key, all of
    them met with `RequiresAllTriggers` and any otherwise, and no
    `ConflictsWith`; so with no upgrades complete, nothing upgrades.
    Each module computes its masks the first time it is asked, which is
    here for every upgrade module: a name that is no upgrade throws
    (`None` or an empty name dereferences null). Upgrading
    (`giveSelfUpgrade`) plays the upgrade FX (a client effect), removes
    `RemovesUpgrades` from the object (resetting the modules they
    trigger, effects kept), runs `upgradeImplementation`, then marks the
    module executed. Ported implementations: `AutoHealBehavior`,
    `CountermeasuresBehavior` and `FireWeaponWhenDamagedBehavior` wake
    next frame (a listed module's new priority rebalances the heap up,
    then down, the first child winning ties); `CostModifierUpgrade` adds
    a kind-of cost change to the player (an equal one is counted again);
    `RadarUpgrade` adds a radar to the player (its "radar online" sound
    needs a frame after the first) and extends the object's first
    `RadarUpdate`, done at now plus `RadarExtendTime`, a float sum
    truncated; `CommandSetUpgrade` sets the command set override, the
    alternate when `TriggerAlt` is complete for the player or the
    object; `WeaponSetUpgrade` sets the `PLAYER_UPGRADE` weapon set flag
    (the weapon set still loads lazily, where retail's `setWeaponSetFlag`
    updates it at once); `WeaponBonusUpgrade` sets the
    `PLAYER_UPGRADE` weapon bonus condition (bit 5) through the shared
    condition setter, so an actual change rescans the weapon set's reload
    timing;
    `ObjectCreationUpgrade` runs its `UpgradeObject` list through
    `ObjectCreationList::create` with the upgraded object as the primary
    and no secondary, so the list starts from that object's transform on
    its controlling player's default team, and a missing list does
    nothing;
    `LocomotorSetUpgrade` upgrades the locomotors of the object's AI
    module (the last), which, in its normal set, chooses it again: the
    upgraded normal set, if the template names one, drawing for each
    locomotor. `MaxHealthUpgrade` adds its `AddMaxHealth` to the body's
    maximum and initial health, with `SAME_CURRENTHEALTH`,
    `PRESERVE_RATIO` or `ADD_CURRENT_HEALTH_TOO` (the enum's
    `FULLY_HEAL` is handled too, though INI's three-name table does not
    name it). `GrantScienceUpgrade` resolves its `GrantScience` name (an
    empty name is `SCIENCE_INVALID`) and grants it to the controlling
    player only when the science exists and is `IsGrantable`, through
    `Player::addScience`'s duplicate check, script notice and
    special-power wake; an unknown or non-grantable name does nothing.
    `StatusBitsUpgrade` applies `StatusToSet` and then clears
    `StatusToClear` through `Object::setStatus`'s side effects: a change
    touching `STEALTHED`, `DETECTED` or `DISGUISED` on an object with
    positive `ShroudRevealToAllRange` maintains its partition cell, and a
    change of `UNDER_CONSTRUCTION` kills enemy mines and destroys other
    mines where the object stands before marking its partition data
    dirty. The repulsor helper's sleep is not modelled.
    `ActiveShroudUpgrade` sets `NewShroudRange` and immediately maintains
    the object's partition cell, so it shrouds where it stands.
13. `GrantUpgradeCreate`: `onCreate` grants only if `ExemptStatus` has
    `UNDER_CONSTRUCTION` and the object is not under construction;
    `onBuildComplete`, once, grants regardless. A player upgrade joins
    the front of the player's list and, complete, runs the upgrade
    modules of every object on every team of the player's prototypes
    (`onUpgradeCompleted`); an object upgrade is given to the object
    (`giveUpgrade`), which runs its upgrade modules. The second pass of
    map objects runs every create module's `onBuildComplete` after
    positioning the object and applying its map properties (its layer
    is not ported), as if built; bridges do not.
14. Veterancy (`ExperienceTracker`, `VeterancyGainCreate`): the
    constructor sets the level the player produces the template at
    (`setVeterancyLevel`, before `onObjectCreated`), and
    `VeterancyGainCreate::onCreate` raises it (`setMinVeterancyLevel`,
    never lowering) when the controlling player has `ScienceRequired`
    (or none is named) and the object is trainable. A new level brings
    its minimum experience and runs `onVeterancyLevelChanged`: the
    upgrade modules run, the level's `Upgrade_Veterancy_` upgrade is
    given to the object (earlier levels' upgrades are kept), and the
    level's weapon set flag is set with an immediate `updateWeaponSet`, then
    the level's weapon bonus conditions are set or cleared in level order,
    each actual change rescanning the weapon set's reload timing. The body
    responds (below); the promotion animation and
    sound are client effects (the sound is not logical).
15. Bodies: the object's body is the last body module made. An
    `ActiveBody` (and `StructureBody`, `HighlanderBody`,
    `HiveStructureBody` and `UndeadBody`, which differ only in taking
    damage) starts at the data's initial health of its maximum, in the
    damage state of their ratio: above `UnitDamagedThreshold` pristine,
    above `UnitReallyDamagedThreshold` damaged, above 0 really damaged,
    otherwise rubble (as is 0 of 0). A structure turned to rubble, even
    in its constructor, drops its geometry to its rubble height (the
    default when not positive: a sphere's radius, otherwise its height)
    and stops colliding. Changing the health caps it to the maximum and
    0 (an `ImmortalBody` keeps 1), sets the damage state again and marks
    the object effectively dead at 0. `setMaxHealth` sets the initial
    health too; the health is changed as asked (a veterancy change keeps
    its ratio) and clipped. A veterancy change scales the maximum by the
    ratio of the levels' `HealthBonus` values and replaces the level's
    armor set flag. An `InactiveBody` has no health, ignores these, and
    marks the object effectively dead in its constructor. It passes
    `DAMAGE_HEALING` received through `attemptDamage` to `attemptHealing`,
    which has no health to raise: there is no health change, no damage or
    healing module callback, and no damage FX; `DAMAGE_UNRESISTABLE` still
    runs its die modules exactly once.
16. Map properties (`updateObjValuesFromMapProperties`), after
    positioning bridges and objects: the script name; `objectMaxHPs`
    (unless negative) as the body's maximum, keeping the current health;
    `objectInitialHealth` as a percentage of the initial health; a
    trainable object's `objectVeterancy`; the AI module's attitude (which
    the object's constructor first takes from its team's
    `teamAggressiveness`; the team's attack priority, a script engine
    list, is not ported) and recruitability; selectability, set if it differs from what
    `isSelectable` says; the script status bits, where disabling or
    unpowering the object disables it (until `FOREVER`) and clearing the
    bit clears that disabledness, as scripts do;
    indestructibility (a bridge's towers are not made yet); the vision
    and shroud clearing ranges, negative ones made 0; then the upgrades
    named by `objectGrantUpgrade0`, `1` and on (each key allocated as it
    is asked for), given to the object until a key is missing or names
    nothing, unknown names skipped. The first disabledness runs
    `onDisabledEdge`, where an upgraded `RadarUpgrade` takes its radar
    from the player (and a producer's power and a dozer's task would
    change; not ported). `setDisabledUntil(type, frame)` records any frame:
    the mask bit is set only while that frame is in the future, a newly set
    type other than held pauses every special-power countdown only on that
    type's disabled edge, and the same frame is passed to the container's
    `friend_getRider` (an Overlord's or rider-change bike's first rider, a
    Helix's portable structure) and, after an `aiIdle`, to a
    `SPAWNS_ARE_THE_WEAPONS` object's live slaves; clearing it unpauses,
    clears the first rider when the old frame was `FOREVER`, and clears
    the slaves. The first disabledness runs `onDisabledEdge`, even when
    the frame has already passed. A stopping distance
    needs the current locomotor, which the pathfinder chooses, and is
    not ported; the stock maps give only 0, which is ignored as below
    0.5. Time of day, weather and ambient sound are drawable effects.
17. The community tree matches these, except that it announces the new
    object (making its drawable) at the end of the constructor rather
    than in `initObject`, and no longer makes `AutoHealBehavior`'s radius
    particle system in its constructor (a client effect either way). Its
    veterancy changes skip dead objects (every `InactiveBody`) only
    outside retail CRC builds, as does adjusting power while under
    construction; its tracker keeps the template's trainable flag, set
    as it is made; and keeping the health ratio divides safely (0 for a
    maximum of 0). Containers also count their heroes, refuse riders
    once destroyed, and outside retail CRC builds place riders after
    `onContaining` rather than before.
18. Initial payloads (`OverlordContain::onObjectCreated`): in its turn
    among the modules' `onObjectCreated`, the overlord makes each payload
    template that exists, in order, on its own team, as a whole new
    object: its ID, constructor (with its draws), registration, `onCreate`
    and upgrades all come before the rest of the container's
    `onObjectCreated` and its registration, so the payload joins the
    object list and the update heap first. The container takes a payload
    (`TransportContain::isValidContainerFor`, its capacity checked) of an
    allowed and not forbidden kind, of a relationship it lets in (the
    rider's player's view of the container's: none is neutral), of the
    same controlling player, transportable, and fitting its free slots;
    one it cannot take stays where it was made. Taking it (`addToContain`,
    with the load sounds off): the rider joins the list, the entering
    player's bit is kept, an enclosed rider (all a transport's, all but
    an overlord's first) leaves the world (`addOrRemoveObjFromWorld`:
    the partition, where only a structure would keep a ghost, and the
    pathfinder's position and goal cells; the container walks its list
    and recursively removes only what it does not enclose, so a
    parachute's rider or an overlord's first rider leaves the world too,
    while an enclosed rider is already out), the riders are redeployed
    (below), the rider is disabled as held (its first disabledness, so
    `onDisabledEdge` runs) and takes its extra slots; with
    `ArmedRidersUpgradeMyWeaponSet` the container takes the
    `PLAYER_UPGRADE` weapon set while an infantry rider has a weapon in
    its set that reaches past contact (its range less a quarter cell at
    least a cell) and does damage (`isDamageWeapon`); a portable
    structure turns on an overlord's redirection to its own container
    and, with `ExperienceSinkForRider`, gives the container its
    experience; then the rider is unselectable, masked if enclosed, and
    contained since this frame, and its look, shroud, value and threat
    are made again (a contained rider does not look). The drawable is
    `LOADED` while it holds riders. Redeploying (`redeployOccupants`, also whenever the
    container moves or turns more than a hundredth, so as a map object is
    placed) looks up the art's fire points again (`FIREPOINT01` onward,
    at most 32, through the container's transform) and puts each rider,
    the last in first, at the next in turn: an enclosed rider at its
    position, an overlord's first rider at its whole transform (whose
    orientation is its z rotation); without fire points, at the
    container's position. With `PassengersInTurret`, each rider instead
    goes to `FIREPOINT01`, `FIREPOINT02`, ... on `TURRET_MAIN`: the bone's
    pristine position is turned about the turret's pristine position by
    the turret's logic angle and put through the container's transform,
    and the rider takes the whole transform (an enclosed rider takes only
    the position); with no fire point, art, AI or bone it goes to the
    container's position. Not ported:
    stealth granted by a stealthed container (none is yet). A combat bike
    and the hero salvager it carries exchange their secondary weapon's
    next-shot stats as the rider enters and leaves
    (`Weapon::transferNextShotStatsFrom`).
    A `TransportContain` makes its payload at its first update (below).
    A `HelixContain` counts its payload as made once created (so
    `TransportContain`'s initial payload never is); at its first update
    it makes each `PayloadTemplateName` on its own team with load sounds
    off and adds it when `isValidContainerFor` (capacity counted) accepts
    it, though no stock Helix names one.
    A `GarrisonContain` makes its `InitialRoster` during
    `onObjectCreated`: the template is resolved once, and each rider is
    made as a whole new object on the controlling player's default team,
    with its constructor and registration before the rest of the
    container's `onObjectCreated`, then put inside when the garrison's
    `isValidContainerFor` accepts it (its capacity checked); a rider it
    refuses stays where it was made, as the original only crashes. A
    count of zero makes none; a non-empty roster naming no template is an
    error, as `ThingFactory::newObject` throws on a null template; no
    default team makes none. A `MobNexusContain` payload is not ported;
    no stock map has one. Once an overlord's first rider is a portable
    structure with its own contain (the Battle Bunker and its general
    variants), `OverlordContain::getRedirectedContain` sends entering,
    capacity, adding, counting, removal, the contained list and its
    iteration, kick-out on capture and deletion to the rider's contain
    (`reference/ea-OverlordContain.cpp:181-199`, `:232-248`,
    `:293-362`, `:436-491`), so infantry ordered onto the overlord ride
    in the bunker and are counted, ordered and evacuated there. Only when
    the bunker itself is destroyed while riding does the port detach it
    from the overlord directly; retail's forwarded `removeFromContain`
    finds nothing to remove there. An `InternetHackContain` that takes a
    rider through an object creation list or a special power runs its
    `onContaining` auto-hack, and the hack order clears a rider's AI
    even when it has no `HackInternetAIUpdate`, as `privateHackInternet`
    does before its lookup fails.
19. Minefields (`GenerateMinefieldBehavior::placeMines`, its upgrade
    implementation): once, with the mine template (the upgraded one once
    upgraded; a missing one places none), around the target (the
    object's position unless given; an object upgraded inside
    `newObject`, before the map pass places it, rings the origin, as on
    one test map). A smart border starts from the object's footprint, or
    a mine's with one mine at the centre when the interior is not
    skipped; always circular makes it a cylinder of its bounding circle.
    A box smart border (unless always circular) is laid along its four
    edges, whose corners come from the object's transform matrix
    including its translation (the original's `pos` argument is unused):
    each edge (`placeMinesAlongLine`) places
    `REAL_TO_INT_CEIL(len / mine diameter)` mines, at least one, from one
    step in through the far end, at ground height and moved by two jitter
    draws. The retail fast ceiling adds one to an exact multiple, so an
    expanded 55 by 25 footprint's 110- and 50-unit edges get 12 and 6
    mines, and each corner is the end of one edge. Every other ring is a
    circle (`placeMinesAroundCircle`: `ceil(2 pi r / mine diameter)` mines,
    at least one, from angle 0 while below `2 pi` less half a step, each
    moved by two jitter draws). The footprint grows by a mine's radius,
    then each ring is followed by growing a mine's diameter, until the
    bounding circle reaches the distance around the object
    (`StandardMinefieldDistance` by default). Each mine
    (`placeMineAt`): the point's highest layer
    (`getHighestLayerForDestination` with its z raised to 99999) gates
    only the underwater and cliff skips: none underwater (the highest
    water area holding the point rounded to whole units, from 0 up,
    above the ground) or on a cliff cell (the cell holding the point,
    clamped) when that layer is the ground, so a bridge or wall at the
    point does not by itself skip the mine; the orientation draw; then
    the structure check, which asks the partition manager for a 3D
    bounding-sphere search 10% past the mine's footprint, shrunk by
    `SkipIfThisMuchUnderStructure` (the central part of its radius), and
    skips the mine if a `KINDOF_STRUCTURE` there would collide with it.
    The partition puts objects in its cells only when it updates, and a
    new game first updates it after all the map objects, so during the
    map pass the search finds nothing and no mine is skipped. The mine is
    made on the default team of the object's controlling player (its
    constructors draw), placed on the ground (it sticks to the slope; the
    tilt is not modelled; its layer is never changed, as the original
    never calls `setLayer`), oriented, given its producer, and scooted
    (`setScootParms`: a mine below its start falls for at least
    `ceil(sqrt(2 dz / |gravity|))` frames; with no time or nowhere to go
    it is put at its end on the ground, otherwise it starts at its
    producer with a speed and deceleration, and wakes every frame), and
    an upgradable field keeps its ID. `MinefieldBehavior`'s constructor
    state is ported, with no detonators at first. Its `onCollide` ignores
    the dead, an exhausted field, immune objects (noting their collide
    time), workers unless they detonate it, relationships it is not set
    off by, and anything while it scoots. An attacking unit clearing
    mines (its current weapon has `WEAPON_ANTI_MINE`) with a goal object
    does not set it off, even against another mine: one not yet immune
    takes a free slot of the three the module keeps and wakes the mine,
    while with all three taken by others nothing is stored and the mine is
    not woken. An attacking unit without both conditions carries on to the
    ordinary rules. A repeat detonator must have moved more than the
    threshold (in 3D) since; a new one is noted, and the mine then fires
    its detonation weapon at the nearest point of its footprint, uses a
    virtual mine, destroys itself when none are left and it does not
    regenerate, otherwise lowers its health to the share left (at least
    `MIN_HEALTH`), masks itself with none left, and runs its creation
    list. A non-smart border-only field lays one ring at the object's
    footprint expanded by `DistanceAroundObject`: along the four edges of a
    box unless `AlwaysCircular`, otherwise a circle of its major radius,
    without first adding a mine's radius. Any other non-smart field expands
    the footprint the same way, turns it into a cylinder of its bounding
    circle when `AlwaysCircular`, and fills it with
    `ceil(MinesPerSquareFoot * area)` points (at least one; a box's area is
    `4 major minor`, otherwise `pi r^2`), each drawn at random within the
    expanded footprint (a circle rejects until inside its radius), skipping
    points inside the object's original footprint and retrying up to 100
    times to keep two mine bounding radii from the mines already made (the
    retail assert then places anyway). The water grid's height is read
    through the terrain; the generation FX remains a client effect. The
    upgrade to the EMP mines is ported (round 028, below). Cos and Sin are
    `cosf` and `sinf` here, as everywhere so far, so the mines' positions
    are provisional.
    The community tree divides the circumference safely (one mine for a
    zero diameter, as the retail arithmetic also gives) and otherwise
    matches.

Every behavior constructor that sets a wake frame is now ported, so the
others leave theirs to registration as the original does. Not ported
yet: the state of the constructors above that set only a wake frame,
and of those that set none (and the particle system, upgrade FX and
removals of a self upgrade in a constructor); the derived AI
constructors other than the dozer's (whose primary machine enters its
idle state, setting the mine clearing weapon set flag), the worker's
(the same primary machine; its worker machine acts as a dozer and its
supply truck machine stays busy, their transitions finding no AI on
the object yet), the supply truck's and the Chinook's (its supply truck
machine busy the same way; a Chinook flying, even on the ground) and
the jet's, including the supply truck's states beyond busy and idle;
the other modules' `onObjectCreated`, `onCreate` and `onBuildComplete`;
and the remaining upgrade implementations (`ReplaceObjectUpgrade`,
`ModelConditionUpgrade`, `SubObjectsUpgrade` and
`PassengersFireUpgrade`), which count as executed without their effects.
On the stock maps those are the drawable's `SubObjectsUpgrade`s.

The logic random draws were audited by following, from every
constructor, `onCreate` and `onObjectCreated` under `GameLogic` and
`Common`, the calls to functions of the same name four levels deep. That
found the lifetime draws above, and the initial rosters and payloads of
`GarrisonContain`, `HelixContain`, `OverlordContain` and
`MobNexusContain`, each a new object with its own draws; on the stock
maps those are the laser turrets of 42 Avenger tanks (`OverlordContain`)
on campaign and test maps, ported above.
Audio events draw from the logic stream only when logical, which only
script actions make them, so the sounds of veterancy changes and sticky
bombs do not. With the minefields' mines, every logic draw a new game
makes as its map objects are made is ported, though the trigonometry
and the float mapping are provisional. Template overrides, power, the partition manager, the pathfinder, the
drawable, battle plans and the single player difficulty bonuses are not
ported either.

On the stock maps, 91,668 objects are made (42 of them payloads, each
contained, and 46 mines of five minefields, on a test map and a
campaign intro, none skipped for water or cliffs) and schedule 636,589
update modules. 178,867 behavior modules are made by ported
constructors (the bodies, and 11,762 AI modules, with 11,420 locomotors
and 3,810 turrets), 171,904 by constructors whose wake frame is ported
but not their state, and 205,013 by constructors not ported yet, which
set no wake frame. 564 upgrade modules have executed once the objects
are built: 248 self upgrades in constructors (auto heals, including the
mines', and fire weapon when damaged), 88 auto heals of elite and
heroic units, 65
`CostModifierUpgrade`s of tech oil refineries, 129 `RadarUpgrade`s of
command centers and radar vans, five each of `GenerateMinefieldBehavior`
and `CommandSetUpgrade`, ten `WeaponSetUpgrade`s, three heroic units'
`LocomotorSetUpgrade`s, and the bomb trucks' seven fire weapon when
dead and four `SubObjectsUpgrade`s. 154 objects start above regular
(66 veterans, 36 elite, 52 heroic), mostly by their map properties;
6,173 have a script name, 197 are disabled by their properties and the
42 payloads as held, and
20,601 are effectively dead (inactive bodies, and those made with no
health).
