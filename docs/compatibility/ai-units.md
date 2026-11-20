# Skirmish AI, dozers, workers and aircraft

The skirmish computer player, dozers and workers, supply trucks, jets,
Chinooks and transports.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 35

`AISkirmishPlayer::buildAIBaseDefenseStructure` places a defense with
`buildPos.x += offset.x*c - offset.y*s` (and the same for y,
`reference/ea-AISkirmishPlayer.cpp:690-692`): the rotated offset is
rounded before it is added to the base center. The port now keeps that
grouping; `15-07-24` matches its recorded CRCs through frame 1200 and
`00-03-45` through 1100. `Path::computePointOnPath` also keeps its
`maxPathErrorInv`, look-ahead, midpoint and distance intermediates in
single precision as the retail `Real` locals do.

### Note 59

`DozerAIUpdate::aiDoCommand`'s `AICMD_REPAIR` calls
`aiIdle(CMD_FROM_AI)` when the dozer has no current task, and only then
`privateRepair` (`ea-DozerAIUpdate.cpp` 2378-2387). The idle state's
`onEnter` draws its 0-60 sleep offset (`ea-AIStates.cpp` 1328-1335)
before `newTask` draws the start angle of `findPositionAround`
(`ea-DozerAIUpdate.cpp` 1990-1999). Units without a dozer AI skip the
idle, as the generic `privateRepair` is empty. `05-01-50` matches its
recorded CRCs through frame 3300.

### Note 63

`DozerAIUpdate::aiDoCommand` ignores `AICMD_MOVE_AWAY_FROM_UNIT` when
the dozer has a current task and the unit asking is not a dozer
(`ea-DozerAIUpdate.cpp` 2360-2375); `WorkerAIUpdate` has no such case.
In `00-31-22` dozer 874 is building at frame 2597 when a unit's path
asks it to move aside; it stays put, and the replay then matches its
recorded CRCs through the end of the oracle trace at frame 3369.

### Note 69

A dozer finishing a structure clears `OBJECT_STATUS_UNDER_CONSTRUCTION`
and then `OBJECT_STATUS_RECONSTRUCTING` through `Object::clearStatus`
(`ea-DozerAIUpdate.cpp` 564-565). Leaving the under-construction status
goes through `Object::setStatus`, which detonates enemy mines and
deletes friendly ones under the new footprint (`ea-Object.cpp`
1012-1030). In `00-41-30` the Gattling cannon 454 completes at frame
2736 over the bunker's mine 471, which retail removes in that frame; the
replay then matches its recorded CRCs through frame 3400. The oracle
evidence came from the or16 build with per-frame object CRCs
(`-SaveDebugCRCPerFrame` with `-LogObjectCRCs`) and the mismatch pause
skipped.

### Note 79

`DozerActionPickActionPosState::update` cancels a task whose goal object
is gone through `dozerAI->cancelTask(m_task)` (`ea-DozerAIUpdate.cpp`
170-185), not by clearing the task and idling. For a `WorkerAIUpdate`
worker, `cancelTask` reaches `internalCancelTask`
(`ea-WorkerAIUpdate.cpp` 697-706, 774-801), which issues
`aiMoveToPosition` to the worker's own position; because the worker is
not idle, `privateMoveToPosition` installs the temporary 20-second
`AI_MOVE_TO` (`ea-AIUpdate.cpp` 2896-2910). In `05-01-50` worker 426's
build target 578 disappears at frame 5129, and the replay matches its
recorded CRCs through frame 5200.

### Note 110

`DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand` cancel
the task a dozer or worker is doing when any command other than
repair or resume construction comes from a player, and reset the
dozer machine, whose idle state turns mine clearing back on. The port
did this only for moves and paths; it is now in the shared command
hook. In `366648` a worker repairing a building is told to enter a
tunnel at frame 3890; it stops repairing and gets its mine-disarming
weapon at once.

### Note 112

`WorkerAIUpdate::newTask` ends by switching a worker that acts as a
supply truck back to a dozer: `aiIdle(CMD_FROM_AI)`, then
`setState(AS_DOZER)`, whose exit from `ActAsSupplyTruckState` resets
the truck machine to `ST_BUSY`. In `366648` a docking worker told to
build at frame 4003 otherwise kept docking. With this the port matches
the community oracle on every frame from 3790 to 4003, but the oracle's
own CRC at frame 4000 (`0x5EFD3840`) differs from the one all three
players recorded (`0x527B134F`): the community build itself leaves
1.04 somewhere in frames 3901-4000, and the port follows it there.

### Note 115

A bored dozer's search for something to repair or a mine to clear
reaches `getBoredRange()`. `DozerAIUpdate`'s doubles the range for a
computer player (`AIDozerBoredRadiusModifier`), but
`WorkerAIUpdate::getBoredRange` is the module's `BoredRange` alone.
12-11-35's AI GLA worker 122 repaired a barracks outside its own range
at frame 4385; the replay now matches its recorded CRCs through frame
4600.

### Note 116

When a skirmish AI's mood turns a team's waypoint walk into an
attack-follow (`aiAttackFollowWaypointPathAsTeam` inside
`AIFollowWaypointPathState::update`), the new state's `onEnter`
enters its sub-machine's idle (resetting the mood check and drawing
its sleep offset) at once. The old state's update then runs to its
end: a move it finds over, or a team centre close enough, still
draws its next waypoint, moves the team's current waypoint on and
asks for that path, though the machine ignores what it returns. The
group's "close enough" test measures from `m_goalPosition` after a
member following its team on has recomputed it. 00-31-22's GLA team
15 reached waypoint 33 a frame late; the replay now matches its
recorded CRCs through frame 5400.

### Note 122

`JetAIUpdate::getTreatAsAircraftForLocoDistToGoal` never treats a
taxiing jet as an aircraft, so a jet taxiing to its runway measures
its distance to the goal along its ground path. 00-41-30's Raptor 566
stopped short of the runway start; it now taxis as retail does.

### Note 147

`JetAIUpdate::aiDoCommand` sets
`ALLOW_INTERRUPT_AND_RESUME_OF_CUR_STATE_FOR_RELOAD` for guard
(position, object, area, retaliate) and hunt commands and clears it
for any other; returning to an airfield clears it too. A busy jet
with the flag that runs out of special-reload ammo goes straight to
`RETURNING_FOR_LANDING` with its command pending, never through the
guard's failure into idle (whose countdown draws a random number).
Replay 00-41-30's Raptor 566 at frame 4731.

### Note 153

`WorkerAIUpdate::construct` calls `exitingSupplyTruckState` right
after making the structure, before `newTask`. A worker acting as a
supply truck that an AI tells to build idles there, so its idle
sleep-offset draw comes before the build-position search's draws,
not after them (366648, frame 4200).

### Note 162

`Object::onDisabledEdge` runs the behavior modules' own edges first.
Then a dozer or worker (`getDozerAIInterface`) that becomes disabled
cancels its current task (`ea-Object.cpp:3814-3826`), and only then
come the radar and power adjustments. The cancel resets the primary
machine to idle, and idle's `onEnter` sets
`WEAPONSET_MINE_CLEARING_DETAIL`. A worker killed while repairing
reaches this when `SlowDeathBehavior` starts sinking it under
`DISABLED_HELD`. In 05-01-50, Demo worker 430 died at 6424 while
repairing a tunnel network. At 6513, when it began to sink, retail
gave it `WorkerMineDisarmingWeapon`; the port kept the empty weapon
set. The replay's first recorded mismatch moves from 6600 to 7900.
The community `WorkerAIUpdate::onDisabledEdge` override is not in
the EA source, and the port follows the EA source. Separately, the
or16 oracle's `ScorpionTankShell` Bezier points drift by an ulp
from the port's from the eighth step on, while the recorded CRCs
agree with the port. No change to the port's `calcFlightPath`
arithmetic (checked against `0x65b030`) or to `BezFwdIterator`
(`0x7ca930`, SSE `D3DXVec4Transform`) reproduces the oracle, so
treat that drift as an oracle artefact.

### Note 167

`MSG_GET_REPAIRED` reaches every unit's `aiDoCommand`, not only a
Chinook's. The subclass runs first (a dozer's player command cancels
its task), then the base `privateGetRepaired` docks the unit at the
depot if `canGetRepairedAt` allows it (`ea-AIUpdate.cpp:2744-2745,
3751-3760`); a jet lands there instead (`JetAIUpdate.cpp:2368-2380`).
A `RepairDockUpdate` is a dock. It has the `DockUpdate` base update,
a supply truck's action delay is zero there, and it is neither a
warehouse nor a center for `canTransferSuppliesAt`
(`ActionManager.cpp:241-258`). Its first action fixes
`m_healthToAddPerFrame` as the missing health over
`TimeForFullHeal`. Each action then heals by that amount, with the
dock as source, and heals the docker's drone (`findMyDrone`, the
first of the player's drones it produced) by the drone's maximum.
The unit is released at full health
(`ea-RepairDockUpdate.cpp:90-158`). After the exit, the dock machine
moves the unit to the depot's rally point, if it has one
(`AIDock.cpp:773-809`). In 12-11-35 at 7656, player 3 sent dozer 120
(225 HP) to War Factory 150 for repair. Retail docked it and asked
for a path, and the dozer kept driving its old path while the
request waited; the port ignored the order, so the dozer's position
diverged from 7658. The replay's first recorded mismatch moves from
7700 to 9300. `JetAIUpdate::aiDoCommand`'s check that ignores an
enter or get-repaired order for the airfield a jet is parked at is
not ported yet.

### Note 172

`ChinookAIUpdate::privateAttackObject` and `privateForceAttackObject`
override the base attack (`ea-ChinookAIUpdate.cpp:1429-1590`). A
Chinook or Helix without `KINDOF_CAN_ATTACK` ignores the order. For
an order from a player or a script, it first passes the victim, the
shot limit and the force to each infantry passenger allowed to fire,
skipping a disabled portable structure. It then passes them to its rider
(`private___TellPortableStructureToAttackWithMe`): a Helix's portable
structure, unless that is hacked, EMPed, subdued or paralysed. It
does this even when `PassengersAllowedToFire` is off. The base attack
follows. The port went straight to the base attack. In 366648 at
4246, player 3 ordered Helix 280 to attack Technical 297. Retail
passed the order to Gattling Cannon 330, and the new attack state's
`onEnter` reset the cannon's `m_maxShotCount` from 2147483630 (17
shots spent) to `NO_MAX_SHOTS_LIMIT` (`ea-AIStates.cpp:5556`). The
port left it at 2147483630. The replay's first recorded mismatch
moves from 4300 to 6000. `privateAttackPosition`'s matching
forwarding is not ported yet.

### Note 211

`cancelTask` asks nothing of the task it cancels. Both
`WorkerAIUpdate::cancelTask` and `DozerAIUpdate::cancelTask` call
`internalCancelTask`, which clears the task and stops the unit (a
worker moves to its own position, a dozer idles), then reset the
dozer machine (`reference/ea-WorkerAIUpdate.cpp:697-706, 774-801`,
`reference/ea-DozerAIUpdate.cpp:2040-2049, 2117-2141`). When another
dozer becomes a repair target's sole healer,
`DozerActionMoveToActionPosState::update` completes the task with
`internalTaskComplete` and returns to picking
(`reference/ea-DozerAIUpdate.cpp:296-317`). On the next update the
current task's target is gone: `WorkerAIUpdate::update` and
`DozerAIUpdate::update` find that `canRepairObject` refuses a null
target and cancel the task, and `DozerActionPickActionPosState::update`
would cancel it too (`reference/ea-WorkerAIUpdate.cpp:284-299`,
`reference/ea-DozerAIUpdate.cpp:154-187, 1600-1617`). The port's
cancel did nothing once the task's data was cleared, so the unit
stayed picking a task it no longer had, with no stop order. In
18-13-02, GLA worker 426 was moving to repair structure 244 when
another repairer took it at frame 13180. At 13181 retail's worker
cancelled the task and asked for a path to its own position. The
retail log shows the `requestPath` after its locomotor update, and the
pathfinder queue had one request more than the port's at 13182 (rng
oracle, every frame). The repair check, the pick state and a player's
command now cancel the current task in full. 18-13-02's first
recorded mismatch moves from 13200 to 15100; the other replays are
unchanged.

### Note 212

`JetAIUpdate::update` sets `m_attackersMissExpireFrame` to
`AttackersMissPersistTime` past every frame the jet has
`OBJECT_STATUS_IS_ATTACKING`, and clears it once that has passed
(`reference/ea-JetAIUpdate.cpp:1974-1988`). Until then
`getSneakyTargetingOffset` gives `SneakyOffsetWhenAttacking` along
the jet's facing in the plane (`reference/ea-JetAIUpdate.cpp:2081-2100`).
`WeaponTemplate::fireWeaponTemplate` shoots such a victim as a
position, its own plus the offset, with no victim object
(`reference/ea-Weapon.cpp:826-840`), and
`shouldProjectileCollideWith` never lets a projectile hit it
(`reference/ea-Weapon.cpp:726-732`). The port had neither the frame
nor the offset. In 15-07-24 at frame 13745 a Patriot battery fired
PatriotMissileEMP 2477 at AmericaJetAurora 2351 while the Aurora was
attacking. Retail's shot had no victim, so `fireWeaponTemplate`
never reported the missile to the Aurora's countermeasures. The port
did, and `reportMissileForCountermeasures` drew its evasion roll
(`reference/ea-CountermeasuresBehavior.cpp:126`), one draw retail's
RNG log does not have. The port's missile also flew at the Aurora
rather than at the offset point, so its transform differed from
13746 and every later draw moved by one. The jet now keeps the frame and the data's
offset, `fire_template` shoots its offset position with no victim,
and the collide check passes over it. 15-07-24's first recorded
mismatch moves from 13800 to 14900; the other replays are unchanged.

### Note 221

`TransportAIUpdate::privateAttackObject`, `privateForceAttackObject`
and `privateAttackPosition` give a player's or a script's order to
every passenger of a container that lets passengers fire, before the
transport's own attack (`reference/ea-TransportAIUpdate.cpp:67-196`).
They skip only a portable structure that is hacked, EMPed, subdued or
paralysed, and do not ask whether the passenger can attack the target.
The port had this for the Chinook's own override (note 172) but not
for `TransportAIUpdate`, so a rider heard of an order only through
`AIGroup::groupAttackObjectPrivate`'s loop, which skips a contained
rider with no weapon in range (`reference/ea-WeaponSet.cpp:641-682`).
In 00-41-30 at frame 15080 a player ordered Troop Crawler 2236 onto
Tomahawk 2504, about 220 away. Retail logged `outOfWeaponRangeObject()`
nine times, for the crawler and its eight riders, and each rider's
attack ended as it entered and drew an idle delay
(`AIStates.cpp:1333`); the port logged it once and drew eight fewer.
With the override the draws match. 00-41-30's first recorded
mismatch moves from 15100 to 16200, and 12-11-35's from 19800 to
22900.

### Note 236

`AssaultTransportAIUpdate::aiDoCommand` resets the transport's orders
for every command from outside the AI except attack move, attack
object and idle, which record or recall their own
(`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate/AssaultTransportAIUpdate.cpp:88-124`).
The port reset it only in the move, path, enter and attack entries,
so a guard, hunt, attack-area, face, wander or force-fire left an
earlier attack move recorded, and the transport's next update ordered
itself back onto it. The reset now sits in the shared command
interceptor and in `aiAttackPosition`, which bypasses it. In the
Golden replay at frame 21193 a player's guard order reached Troop
Crawler 2848 while it attack-moved; the port re-entered the attack
move and drew one more idle offset than retail. Golden's first
recorded mismatch moves from 21200 to 21900.

### Note 264

`ConvertToHijackedVehicleCrateCollide::executeCrateBehavior` stops a
hijacked dozer's tasks with `for (task = DOZER_TASK_FIRST; task <
DOZER_NUM_TASKS; ++task) dozerAI->cancelTask(task)`, asking nothing of
the tasks (`ConvertToHijackedVehicleCrateCollide.cpp:179-185`).
`cancelTask` runs `internalCancelTask`, whose
`internalTaskCompleteOrCancelled` clears `ACTIVELY_CONSTRUCTING` for a
build or a repair and which ends with `aiIdle(CMD_FROM_AI)` whether or
not the task was pending, and then resets the primary machine
(`DozerAIUpdate.cpp:2040-2049, 2117-2141`). A hijacked dozer therefore
idles three times there, each drawing `AIIdleState`'s sleep offset,
besides the capture's own idle and the hijack's `aiIdle`. The port
cancelled only a pending build task and a pending repair task. In
15-07-24, a Hijacker took Dozer 2023 at 21462 and retail drew five idle
offsets for it where the port drew three. 15-07-24's first recorded
mismatch moves from 21500 to 23700, and its rng window b1507-rng21400
matches every draw and per-frame CRC through 21505.

### Note 272

`AIUpdateInterface::aiAttackPosition` issues its order through
`aiDoCommand`, so a jet's `JetAIUpdate::aiDoCommand` sees it first
(`reference/ea-JetAIUpdate.cpp:2401-2482`): it stores the order, keeps
it pending while taking off or landing, and otherwise sets
`ALLOW_INTERRUPT_AND_RESUME_OF_CUR_STATE_FOR_RELOAD` only for a guard,
a hunt or a guard-retaliate, clearing it for anything else. The port's
`ai_attack_position` skipped that gate (it ran only the hack
intercept and the assault transport's reset), so a guard's interrupt
flag outlived an attack-position order. It now goes through
`jet::intercept_command` like the other orders, which also covers the
dozer, deliver, hack and assault transport front ends. In
`!Golden Replay #1`, Auroras 9229 and 9130 had guarded and were then
ordered to attack a position (the attack replaced their guard as the
machine's state at 43752, before their AI update). Each fired its
last bomb at 43753. At 43754 retail's jets, no longer interruptible,
ended the attack and entered idle (`AIIdleState::onEnter` drew their
sleep offsets). The port's still-flagged jets left for the dead
airfield at once without idling, and the player's next attack-position
order at 43755 drew all six of their idle offsets in one frame. Their
transforms differed from 43755. With the fix, the rng window
bgold-rng43700 matches every draw and per-frame CRC through 43804.
Golden's first recorded mismatch moves from 43800 (recorded 43831) to
44800 (recorded 44837).

### Note 278

A bored dozer clears the closest mine, not the first one found.
`DozerAIUpdate`'s `findMine` (`reference/ea-DozerAIUpdate.cpp:932-953`)
picks its mine with `PartitionManager::getClosestObject(...,
FROM_CENTER_2D, ...)`. Without an iterator, `getClosestObjects` keeps
scanning the rest of the first find's radius, and every nearer object
that passes the filters replaces the best
(`reference/ea-PartitionManager.cpp:3330-3346`). So the object it
returns is the *last* one taken. The port's
`partition::closest_object_by_center` returned the *first* one taken.
Every other `getClosestObject` wrapper already returned the last. The
same wrapper also serves `AIHuntState`'s closest-enemy search and the
script engine's team `see_enemy` check; the second only tests whether
any enemy exists. In 00-31-22, two China dozers go bored on frame
36358: 10036 attacks ChinaClusterMine 15267 at (1979.7, 1371.0). In the
port, 881 at (1999.1, 1294.4) found mine 15272 first, at about 94.6
units, and attacked it. Retail attacks 15267, which is about 79 units
away and is found next in the same radius. Retail hooks on
`removeFromOpenList` (0x70a2a0, logging the return address and each
cell's position and costs) confirm this. Retail's 881 search goes
toward 10036's goal cell (198,137). `internalFindPath` gives up early
there, because 10036 already claims that cell. The search then runs on
through `findClosestPath`/the hierarchical searches and allocates 24
cells, where the port allocated 20. That is the first logic CRC
difference, the pathfinder's `m_cumulativeCellsAllocated` at 36359, and
881's transforms drift from 36360. Test:
`crates/logic/tests/structures_economy/dozer_closest_mine.rs` puts a far mine and then a
near mine in the bored dozer's partition cell. The far one is found
first. The test fails without the fix. Old first mismatch: `CRC
MISMATCH computed frame 36400 recorded frame 36411 player 2 expected
BCF28C6D actual 91EEC042` (crc checks 364). New first mismatch: `CRC
MISMATCH computed frame 42600 recorded frame 42611 player 2 expected
4FE99BFA actual A0C10BB9` (crc checks 426).

### Note 294

A human's dozer or worker construct checks the player and the site.
`DozerAIUpdate::construct` / `WorkerAIUpdate::construct`
(Object/Update/AIUpdate/DozerAIUpdate.cpp:1656-1686,
WorkerAIUpdate.cpp:357-392), unless rebuilding: a `PLAYER_COMPUTER`
dozer builds unchecked, a computer's worker needs
`isLocationLegalToBuild(CLEAR_PATH | NO_OBJECT_OVERLAP)`, and a human's
builder needs `BuildAssistant::canMakeUnit == CANMAKE_OK`
(BuildAssistant.cpp:1303-1349: not script-disabled/unpowered,
`isPossibleToMakeUnit` (which includes `canBuildMoreOfType`), the
money) and `isLocationLegalToBuild(TERRAIN_RESTRICTIONS | CLEAR_PATH |
NO_OBJECT_OVERLAP | SHROUD_REVEALED)` for the builder with a null
player. A refusal returns NULL after `buildObjectNow`'s `aiIdle`, with
nothing made or paid. The port's `construct` skipped all of it, so a
human's structure was placed on a fogged site (c1/c4 supply centers at
1035/1125, SHROUD_REVEALED: the cell was fogged, current shroud 0) and
in c3 (1245), c5 (4275), c6 (frame 30) where retail refused.
`canMakeUnit`'s ProductionUpdate gates (special-power construction
button, `canQueueCreateUnit`) are not ported: no constructor has a
ProductionUpdate. Tests: dozer_construct_line.rs
`a_human_s_dozer_constructs_on_a_revealed_site_it_can_pay_for`,
`..._does_not_construct_where_it_has_not_revealed`,
`..._does_not_construct_what_the_player_cannot_pay_for`.

### Note 295

A worker still forced into wanting supplies stays a supply truck
through a construct. `WorkerAIUpdate::exitingSupplyTruckState` (called
by `construct`, WorkerAIUpdate.cpp:405-407,464-480) and the end of
`newTask` (:675-688) each `aiIdle` a worker whose worker machine is
`AS_SUPPLY_TRUCK` and `setState(AS_DOZER)`. `internalSetState` checks
the new state's transitions at once (StateMachine.cpp:563-652), and
`ActAsDozerState`'s `supplyTruckSubMachineWantsToEnter`
(`isForcedIntoWantingState() || AI_DOCK`) sends a worker that is still
forced (a new one, `setForceWantingState` on leaving its factory)
straight back to `AS_SUPPLY_TRUCK`, so `newTask` idles it a second time
(one more `AIIdleState::onEnter` sleep-offset draw).
`ActAsSupplyTruckState::onExit()` and `ActAsDozerState::onExit()` do
not override `State::onExit(StateExitType)`, so the machine never calls
them and the supply-truck machine keeps its state. The port set the
worker to a dozer and the truck machine to ST_BUSY, so c2's worker,
told to build an arms dealer at frame 990 right after leaving its
command center, drew one idle offset fewer (RandomSeed and the
PlayerList CRC differed at 991, objects equal). Test:
worker_player_path.rs
`a_forced_worker_told_to_construct_stays_a_supply_truck_and_idles_twice`.

### Note 297

**Chinook `AICMD_EVACUATE`** (`ChinookAIUpdate.cpp:1313-1325`). Not
landed: it lands first and keeps the command. Landed: the command
passes through and only the pending command is cleared. Test:
`chinook_evacuate::a_chinook_not_landed_lands_before_it_evacuates`.
Effect: d1's first divergence moved from 5409 to 5494.

### Note 298

**`aiDock` goes through `aiDoCommand` too.** New `AiCommand::Dock`,
re-dispatched by `jet::do_command`. A landed Chinook takes off before
it docks (default arm, `ChinookAIUpdate.cpp:1328-1340`). A parked jet
keeps the dock for after its take-off. A player's dock cancels a
worker's task. A dock from outside the AI resets an assault transport.
The gate now also refuses a player's command to a ForbidPlayerCommands
module. Test:
`chinook_evacuate::a_landed_chinook_takes_off_before_it_docks`.
Fixture change: `jet_docking::an_immobile_jet_does_not_dock` and
`a_disabled_jet_does_not_dock` asserted that the jet's AI state stayed
unchanged. Retail `JetAIUpdate::aiDoCommand` stores every command
(`m_mostRecentCommand.store`, `JetAIUpdate.cpp:2412-2413`) before the
base `privateDock` refuses. Both tests now assert that the jet is still
idle and keeps the dock as its most recent command.

### Note 299

ChinookAIUpdate::isIdle / isAvailableForSupplying check the live
`OpenContain::hasObjectsWantingToEnterOrExit` while landed. The port
used a flag cached at the Chinook's own update. New `ai::is_idle_now`;
every `ai(..).is_idle()` caller uses it (21 sites, plus contain/spawn
exit, team idle, supply transitions). d1: the rider now exits at its
own cell, 0 pathfinder cells as in retail. First divergence 5494 ->
5545 -> 5813. Test: tests/aircraft/chinook_exit_wanting.rs.

### Note 303

Skirmish AI's enemy (d1 8134 +4 cells): `Player::getCurrentEnemy` is
`AISkirmishPlayer::getAiEnemy`, which recalculates every 5 s; a
campaign AI's is null (Player.cpp:1173-1176). New
`ai_player::current_enemy`. It is used by the script engine's skirmish
enemy, the ENEMY_INNER/OUTER perimeter trigger conditions and the
skirmish approach path. As a result, `trigger_named`,
`skirmish_enemy_player` and `skirmish_approach_waypoint` now take `&mut
ctx`. Test: `the_approach_path_looks_for_the_enemy_again_when_due`.
Fixture changes (assertions unchanged):
tests/ai_skirmish/skirmish_approach_path_actions.rs: the fixture players are now
skirmish AIs (`set_player_type(Computer, true, false)`), and
`set_enemy` sets `frame_to_check_enemy = frame + 150`. Retail gives a
campaign AI no current enemy, so the old fixture relied on the port's
previous wrong fallback. The expected paths are unchanged.
tests/structures_economy/supply_center_and_nearest_team.rs
`a_non_cash_generator_uses_the_script_current_players_enemy`: the
script's current player (the neutral player) is now made a skirmish AI,
holding `current_enemy` with `frame_to_check_enemy = frame + 150`. In
retail a player with no `m_ai` has no current enemy
(Player.cpp:1210-1213), so the old setup was unreachable. The
assertions are unchanged.

### Note 315

**Skirmish build selection asks `canMakeUnit(dozer, bldgPlan)`.**
ea-AISkirmishPlayer.cpp:224-237. Retail calls this at 0x76ba2d with the
plan chosen so far, not the entry's own plan. A null plan gives
CANMAKE_NO_PREREQ. Code: dozer.rs `choose_skirmish_build_entry` closure
gets `(index, chosen)`. skirmish_build.rs uses `can_make_unit`. Test:
skirmish_power_plant_priority.rs
`the_dozer_is_asked_about_the_plan_chosen_so_far`. The other closures
there were adapted to the new signature; their expectations are
unchanged. This did not move e3 and regressed nothing.
The two skirmish_build_process.rs tests that built an ordinary entry
alone (`one_frame_builds_at_most_one_entry_and_updates_the_structure_timer`
and `a_destroyed_entry_waits_out_the_rebuild_delay`) now make that
entry a priority build, since retail takes an ordinary entry only after
one (ea-BuildAssistant.cpp:1307-1308 returns CANMAKE_NO_PREREQ for a
NULL template, ea-AISkirmishPlayer.cpp:224); their assertions are
unchanged.

### Note 322

**`AIPlayer::findFactory` clears an entry whose building another player
controls** (ea-AIPlayer.cpp:1419-1423, `info->setObjectID(INVALID_ID)`,
with the timestamp untouched). This was documented as "not ported". The
port now does it in order. The walk stops at the first idle factory, so
later entries are not visited. `find_factory` now takes `&mut
NewObjectContext`. `select_team_to_reinforce` walks copies of the
prototype lists. Test: ai_player.rs
`finding_a_factory_clears_an_entry_another_player_controls`. **e3 now
diverges at 34173 (was 11815).** Combined hook evidence: retail p4 ran
processBaseBuilding at 11814 and built the Arms Dealer 1565; its entry
was already id 0 at 11634 with its build timestamp 1113 unchanged, so
the rebuild delay had long expired, where the port's entry still held
the captured building until 11634 and waited to 12535.

### Note 323

**`AISkirmishPlayer::doBaseBuilding` caps the running structure timer
at 90 frames** (ea-AISkirmishPlayer.cpp:881-883; retail 0x76d170, with
the cap at 0x76d19f-0x76d1a4). The port used AIPlayer's version for
skirmish AIs. Test: skirmish_build_process.rs
`a_skirmish_ai_caps_its_structure_timer_at_three_seconds`, covering
both the skirmish (90) and campaign (149) cases. On its own this did
not move e3, and nothing regressed.

### Note 338

A dozer that reaches its build site switches the site from
`AWAITING_CONSTRUCTION` to `PARTIALLY_CONSTRUCTED` and
`ACTIVELY_BEING_CONSTRUCTED` before it adds any percent
(ea-DozerAIUpdate.cpp:349-362,
`DozerActionMoveToActionPosState::update`; the three are cleared at
completion, :571-572). The port derived the construction conditions
from the percent alone, so a site whose dozer had arrived but was still
heading for its dock point stayed `AWAITING_CONSTRUCTION`. That state's
model is `NONE` on the AirF supply center, so a Chinook that reserved
an approach position there loaded no `DockWaiting` bones and fell back
to the boneless bias. Retail loaded the scaffold model's nine bones.
The dozer's arrival now sets the two conditions in `module_conditions`
(dozer.rs `move_to_action_position`), `model_condition` adds
`AWAITING_CONSTRUCTION` at zero percent only when they are absent
(art.rs), and `finish_structure_construction` clears all three
(object.rs). A dozer deleted mid-build leaves both conditions in retail
too (retail leaves a dozer deleted mid-build both conditions set, and
the port already matched it). Evidence: crafted5 g5
(g5-infantry-hackers-2v2) first diverged at 15793 on Chinook 6349's
transform. The retail transform logger (mkxf) showed the Chinook stop
turning at 15792 toward about (330.6, 1730.6). The port headed for
(320.5, 1800.5), the boneless approach of supply center 6300 (percent
0, being built). With the fix, approach bone 0 gives (330.5, 1730.5).
g5: old first mismatch 15793, new: matches all 24320 frames. Test:
dozer_construct_at_position.rs
`a_dozer_at_its_site_shows_the_scaffold_before_any_construction`. It
fails without the fix. The aircraft path is now also traced (`T frame
id aircraft path to ... nodes [...]`, ai/moving/path.rs `compute_quick_path`).

### Note 342

A jet keeps a pending waypoint as the append command.
`AIUpdateInterface::aiFollowPathAppend` builds an
`AICMD_FOLLOW_PATH_APPEND` command that holds only the position and
sends it through `aiDoCommand`, so `JetAIUpdate::aiDoCommand` stores it
in `m_mostRecentCommand` while the jet may not fly (`!m_allowAirLoco`,
a takeoff or a landing). When the jet is airborne and idle it
reconstitutes the command and runs it, and only then does
`privateFollowPathAppend` decide the path: a moving unit keeps its
current goal as the first point, an idle unit gets `[pos]` alone. The
port joined the waypoint to the jet's movement when the order arrived
and sent the finished `FollowPath` through the jet intercept, so the
pending command was the taxi goal followed by the waypoint.
`ai_follow_path_append` now goes through `intercept_command` as the new
`AiCommand::FollowPathAppend(pos)`, which `jet::do_command` dispatches
back, and calls `private_follow_path` (the post-intercept body of
`ai_follow_path`) after it. In Golden, MSG_ADD_WAYPOINT orders to
stealth fighter 57277 at 127662 and 127675 left retail's pending
command at `FOLLOW_PATH_APPEND (3376.23,1688.93)`, run at 127776 on an
idle jet with path `[pos]` (onPathDist 34.4 against slowDownDist 87.96,
so the jet braked); the port's distance was 287.7 and it accelerated,
diverging 57277's position and the draw sequence at 127796. Test:
jet_pending_waypoint.rs (a grounded jet given an append order keeps
`FollowPathAppend(pos)` pending). Golden's first mismatch moves from
127800 to 132300.

### Note 350

A hunt or attack-area order keeps a transport's reinforcement run.
`AIMoveAndEvacuateState::onEnter` and `AIMoveAndDeleteState::onEnter`
lock the AI state machine, and `StateMachine::clear` and `setState`
refuse while it is locked (reference/ea-StateMachine.cpp:351-361,
542-552). `privateHunt` and `privateAttackArea` clear the machine,
set the command source and set `AI_HUNT` or `AI_ATTACK_AREA`
(reference/ea-AIUpdate.cpp:3635-3677), so a locked unit only takes
the new command source; `privateAttackArea` also keeps the new
trigger area. The port's move commands honoured the lock but its hunt
entry did not. In ShockWave oracle replay sw7craft/s5-air-vs-nuke a
script team evacuate at 3213 sent airborne Gattling drone 1201 on a
move-and-evacuate run to the ground below (`AIGroup::groupEvacuate`),
and the team hunt that followed in the same frame took it out of the
run in the port. A hooked retail rng build showed `aiHunt` and
`privateHunt` reaching drone 1201 with its machine locked in
`AI_MOVE_AND_EVACUATE` (state 25, `m_locked` at machine+0x34) and no
`AIHuntState::onEnter` for it. `hunt::enter` now returns after
setting the source while `locked_into_reinforcement_run` holds. Test:
moving_remaining_stops.rs
(a_hunt_order_to_a_transport_in_its_reinforcement_run_keeps_the_run).
First divergence: s5-air-vs-nuke 3213 -> 11561, s6-tank-ffa3 3221 ->
10253.

### Note 355

A locked dead machine refuses a jet's return for landing.
`AIUpdateInterface::update` locks the state machine as it enters
`AI_DEAD` (ea-AIUpdate.cpp:1109-1114); a locked
`StateMachine::setState` refuses (ea-StateMachine.cpp:542-552).
`JetAIUpdate::update`'s out-of-ammo branch still runs on a dead jet
and sets `USE_SPECIAL_RETURN_LOCO`, `HAS_PENDING_COMMAND` and the
command source, but the jet stays dead with no path. The port entered
`RETURNING_FOR_LANDING` and the locomotor (which works when dead)
followed the new path for a frame. w2-homeland-2v2 (MiG 1676, dead at
6192): first divergence 6194 -> 8923. Test
`jet_slow_death::a_dead_jet_out_of_ammo_in_a_guard_stays_dead`.

### Note 374

A delivery jet's strafe point divides by its velocity's length.
`DeliverPayloadAIUpdate::update`'s strafing branch flattens the jet's
velocity and calls `Coord3D::normalize`, which divides each part by
`sqrt(x*x + y*y + z*z)` (`reference/ea-BaseType.h:338-348`), before
scaling it by the dive ratio times 100 and taking
`target - backwards + velocity` (`reference/ea-DeliverPayloadAIUpdate.cpp:221-236`).
The port used `Vector3::Normalize`'s `Inv_Sqrt` product, which can
leave the strafe point an ulp off. In sw12craft x2-twilight-3v3-long,
A-10 93476's vulcan shell 103213 (a DumbProjectileBehavior with two
flight path steps) got flight path end x 0x4550F7B5 instead of
retail's 0x4550F7B6. Its orientation, from the first step's
direction, differed from 14853. x2 14853 -> 15731 (14833 already
matched on main a8358875). Test
`ai::deliver::tests::a_strafe_point_divides_by_the_velocitys_length`.

### Note 380

A Chinook-AI carrier idles its rider before itself.
`ChinookAIUpdate::privateIdle` idles its contain's
`friend_getRider` (an OverlordContain's or RiderChangeContain's
first rider, a HelixContain's portable structure) before it extends
`SupplyTruckAIUpdate::privateIdle` and
`AIUpdateInterface::privateIdle`, whose contain loop then idles
that rider again (`ChinookAIUpdate.cpp:1403-1421`). Each idle
enters `AIIdleState` and draws its sleep offset, so idling such a
carrier draws three times: rider, carrier, rider. The port only had
the base contain loop. ShockWave's Comanche is a ChinookAIUpdate
with an OverlordContain pilot
(`Lazr_AmericaPilotNoCanEnterDummyObject`); in sw13craft y2-sw-ffa3
a team's `TEAM_EXECUTE_SEQUENTIAL_SCRIPT` group idle reached
Comanche 305193 at 20430, and retail drew one more idle offset (90
draws against 89). The retail AIIdleState::onEnter hook logs
305194, 305193, 305194 with the Comanche's caller frame on all
three, while an ordinary carrier's rider (311538 in 311537) logs
once, after its carrier. Stock Helix gunships (ChinookAIUpdate with
a portable structure) take the same path. Test
`chinook_idle_rider::a_chinook_ai_carrier_idles_its_rider_before_itself`.

### Note 406

A dead or unresponsive transport ignores move-and-evacuate.
`aiMoveToAndEvacuate` (`AIUpdate.cpp:2631`, overridden at
`ChinookAIUpdate.cpp:1299`) first checks
`isAllowedToRespondToAiCommands` (dead, sleeping, or player commands
forbidden). The port skipped the check, so a dead Comanche entered
MoveAndEvacuate and drew its idle-state random.
`ai_move_to_and_evacuate` now takes the CommandSource and applies the
gate. sw15craft a4-irondragon-4v4-long 4521 -> 20939.

### Note 420

FlightDeckBehavior keeps designated orders and launches waves.
Ports `aiDoCommand`, `propagateOrdersToPlanes`, `hasTakeoffOrders`,
`propagateOrderToSpecificPlane` and the launch-wave part of `update()`
(ramp up, launch after LaunchRampDelay, catapult, ramp down; DOOR_2/3
states). Orders from outside the AI record the designated command, target
and position; object attacks reach the jets as
`aiForceAttackObject(..., CMD_FROM_PLAYER)`, idle as `aiEnter(carrier)`.
The xfer writes the designated target, position and per-runway frames
(MD_USA02 402 -> 430). Test: `flight_deck_orders.rs`.

### Note 421

A jet in ParkOrient on a deck hovers over `runwayPrep`.
`JetOrHeliParkOrientState` uses `ppinfo.runwayPrep` when the jet has
OBJECT_STATUS_DECK_HEIGHT_OFFSET, else the parking space (MD_USA02
430 -> 627).

### Note 422

A jet replays a stored force attack as a force attack.
`AiCommand::AttackObject` gains `force` (AICMD_FORCE_ATTACK_OBJECT, xfer
id 12); a jet keeps the force type of its pending command (MD_USA02
627 -> 1290).

### Note 425

NAMED_EXIT_ALL goes through aiDoCommand.
`doNamedExitAll` calls `aiEvacuate`, so a Chinook that has not landed
lands first and keeps the order (`ChinookAIUpdate.cpp:1313-1325`; MD_USAMINI
544 -> 3000). Test: `chinook_evacuate.rs`.

### Note 430

A Chinook counts a rider deleted on its way in until its container updates.
`~AIUpdateInterface` halts the state machine, so no WANTS_NEITHER is
sent and the `m_objectEnterExitInfo` entry stays until
`pruneDeadWanters`. Port-only `Object::stale_wanters` (Chinook
containers, saved in object extras version 4) models it (MD_CHI05
634 -> 1235).

### Note 433

A docking supply truck wants again only when it is available for
supplying.
`SupplyTruckStateMachine` leaves docking for wanting on
`ownerAvailableForSupplying` (idle and `isAvailableForSupplying`) and
for busy on `ownerNotDockingOrIdle` (neither idle nor in AI_DOCK;
`ea-SupplyTruckAIUpdate.cpp:432`, `795-812`). The port moved on idle
alone, so a Chinook idle after its dock but still carrying a rider
wanted, failed and regrouped, drawing a `findPositionAround` angle
(crafted p1-fallenempire-hard-ffa4 22283 -> match). Test:
`supply_chinook_containment::an_idle_docking_chinook_with_a_rider_stays_docking`.

### Note 442

A dying jet circles while its cached height is above the terrain.
`Locomotor::maintainCurrentPositionWings` circles a motive object
only while `obj->isAboveTerrain()`, and `JetSlowDeathBehavior::update`
takes the height on the ground layer from `getHeightAboveTerrain()`.
Both read `m_cachedAltitudeAboveTerrain`, which `setLayer` keeps (note
284). The port measured both afresh. A MiG whose slow death moved it
onto a bridge's layer is still circling on the next frame in retail,
so the circling turns it level at its heading before physics rolls it
once; the port stopped a frame early and rolled it twice (crafted
r7-mountainfox-hard-ffa4 7438 -> 8131). Test:
`a_dying_jet_circles_while_its_cached_height_is_above_the_terrain`
(jet_slow_death.rs).

### Note 467

A supply center's recount wants the AI's own difficulty's gatherers.
`queueSupplyTruck` recounts a full center through the same
`AIPlayer::checkForSupplyCenter` as a new building does
(`ea-AIPlayer.cpp:195-215, 307`), which reads the AI's
`m_difficulty`. The port's recount called a second copy that always
took `ResourceGatherersNormal`, so an easy GLA AI (ZH AIData 2, 4
and 6) wanted 5 trucks after its first recount instead of 3 and
queued another worker. MD_CHI02 at easy: GLA Top Left queued at
2690 and its worker 1117 left the Command Center at 2870, where
retail made none (2871 -> 3002). A hard AI wanted too few the same
way. The copy is gone. Test: `ai_supply_recount.rs`
`recount_wants_the_easy_count_of_an_easy_ai`. The oracle's
General's Challenge start now runs: `ChallengeLoadScreen::init`
opened the mission's Bink movie and crashed a `-headless` run before
frame 1, so `mkmission.py` sends it down its no-video-buffer path
(`LoadScreen.cpp:956-967`); the movie, portraits and taunt it skips
are client-only (the taunt picks with CRT `rand()`).

### Note 503

Slope-sticking objects stand on a wall they are over, and a collision asks a landed Chinook's idleness as of now.
Patch: forkSW44.patch (2ca5357b).

- `TerrainLogic::alignOnTerrain` (via `Thing::setPosition`/`setOrientation`
  of a `STICK_TO_TERRAIN_SLOPE` object) on `LAYER_WALL`: a point on a wall
  takes the pathfinder's wall height and keeps the ground's normal, because
  `W3DTerrainLogic::getLayerHeight` fills the normal from the height map and
  then returns `getWallHeight()` for the wall layer; the 2.5 raise for a
  non-ground layer follows. The port only looked for a bridge of that layer
  and kept the ground height. ShockWave's `BunkerBusterExplosionEffectObject`
  (`OCL_BunkerBusterExplosionEffectObject`, `LIKE_EXISTING`), made where a
  stealth jet missile burst above a GLA wall, stood at 22.5 instead of
  retail's 45.5 (wall height 43). Test
  `a_slope_sticking_object_over_a_wall_stands_on_the_wall` (minefield_placement.rs).
- `AIUpdateInterface::processCollision`, two idle units on top of each other:
  each `isIdle()` is asked at the collision, so `ChinookAIUpdate::isIdle`
  checks its container's wanters live. The port read the idleness cached by
  the Chinook's own update (`chinook_waiting`), so a landed Little Bird whose
  missile defender boarded after the bird's update stayed on its pad; retail
  moved it from `PartitionManager::update`'s collision pass and it took off
  that frame (found with a Locomotor-ctor stack hook in the rng build:
  aiMoveToPosition(CMD_FROM_AI) from processCollision). Test
  `a_landed_chinook_nobody_still_wants_is_idle_when_a_unit_lands_on_it`
  (chinook_collision_idle.rs).

Batch 21 (target/tmp/sw21craft, ShockWave, 8 replays), first mismatches:
- f1, f2, f4, f5, f6, f8: match to the end (at the base; not yet rerun with
  this patch — the supervisor's sweep covers it).
- f3-fallenempiregen-base-2v2: 10578 -> 34028 (of 60000). Random draws agree
  through 34031. The retail per-frame dump keeps only its last 64000 lines, so
  its object section is lost; a transform-logging oracle run is the next step
  (follow-up forkSW44b).
- f7-mountainfoxgen-ffa4: 4387 -> matches to its end (55000).
Batch 21: 7/8 (was 6/8).

Progress-log line: ShockWave batch 21 (8 replays) has 7 matching; f3 moves from
10578 to 34028 (slope-sticking objects over walls), f7 matches (a landed
Chinook's idleness in collisions is asked as of now).
