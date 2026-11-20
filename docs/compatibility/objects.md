# Objects, upgrades, stealth and the partition

Object status and model conditions, upgrades, special powers, stealth,
building, terrain heights and the partition manager's searches.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 22

`DockUpdate::computeApproachPosition` passes the dock as
`FindPositionOptions::ignoreObject` when the docker uses an airborne
locomotor (`reference/ea-DockUpdate.cpp:476-478`), so a flyer's clean
spot may lie over the dock itself. With it the Golden Chinook's approach
to its boneless supply dock matches, and `!Golden Replay #1` matches its
recorded CRCs through frame 1300; frame 1400 differs because the port's
upgrade name keys start at 1756 while retail asserts 2265
(`verifyNameKeyID(2265)` before `TheUpgradeCenter`).

### Note 23

Terrain-slope-aligned map objects (`STICK_TO_TERRAIN_SLOPE`, such as
`GLATrap`) take `setOrientation` and then `setPosition`, as
`startNewGame` does (`reference/ea-GameLogic.cpp:1860-1870`); the ground
normal is the smoothed cross product folded to
`(-run*dx, -run*dy, run*run)` and scaled by `WWMath::Inv_Sqrt`
(`reference/ea-BaseHeightMap.cpp:996-1002`, `reference/ea-wwmath.h:605-650`),
which keeps the oracle's flat normal `(-0.0, -0.0, 0x3F7FFFFF)`. The
CRT single-precision `acosf` behind a bridge's `toAngle` is
`atan2(sqrt((1 + c) * (1 - c)), c)`, from the oracle binary's x87
sequence. All three bridges in the corpus and the `366648` traps match
the oracle's raw transform bits; `00-31-22` matches its recorded CRCs
through frame 700 and `366648` through 900.

### Note 30

`BuildAssistant::sellObject` deselects the sold object for every player
(`reference/ea-BuildAssistant.cpp:1548-1550`). `deselectObject` with
`PLAYERMASK_ALL` builds a temporary selection group for each player slot
(`reference/ea-GameLogic.cpp:2670-2726`), and `AIGroup::add` calls
`Object::enterGroup`, which leaves the previous group, so the player's
selected objects end up in no group once the temporary group is
destroyed (`reference/ea-AIGroup.cpp:91-115,170-231`,
`reference/ea-Object.cpp:6306-6335`). The oracle's group log confirms the
sequence.

### Note 40

`ProductionPrerequisite::isSatisfied` counts its prerequisite objects
with `Player::countObjectsByThingTemplate`, whose
`ignoreUnderConstruction` argument defaults to true
(`reference/community-ProductionPrerequisite.cpp:103-113,150-187`,
`reference/community-Player.h:477`), so a structure still under
construction does not satisfy a prerequisite. `canBuildMoreOfType`
still counts scaffolds.

### Note 41

`TerrainLogic::flattenTerrain` writes the lowered heights into the
height map with `setRawMapHeight`
(`reference/ea-TerrainLogic.cpp:2644,2737`), so a structure's
ground normal, read from the same map, sees the flattened site. The
port applied the flattening only to height queries; a bunker placed on
a slope kept the unflattened normal. `00-41-30` now matches its
recorded CRCs through frame 1800.

### Note 44

`Object` death, slow death, structure topple, rebuild holes, script
removals and selection messages call
`TheGameLogic->deselectObject(obj, PLAYERMASK_ALL, ...)`, which builds a
temporary AI group per player from that player's current selection
before removing the object. The groups consume group IDs, so the port
makes the same calls at the same sites; Kana's recorded group IDs match
through frame 2400 and `00-31-22`'s at frame 2000.

### Note 46

`GenerateMinefieldBehavior::placeMineAt` calls `mine->setPosition` and
then `mine->setOrientation`, and both go through `Thing`'s setters, which
align a `STICK_TO_TERRAIN_SLOPE` object with
`TerrainLogic::alignOnTerrain` (`ea-GenerateMinefieldBehavior.cpp`
195-225, `ea-Thing.cpp` 169 and 198). Mines on sloped ground are
therefore tilted. The oracle build's transforms for the mines in
`00-41-30` (objects 470-474, frame 1843) match the port bit for bit.

### Note 54

`PowerPlantUpgrade::upgradeImplementation` calls `extendRods(TRUE)` on
each `PowerPlantUpdate`, which wakes the update after `RodsExtendTime`;
the update then marks the rods extended and sleeps forever
(`ea-PowerPlantUpdate.cpp` 80-123). Without the wake the plant's update
sat in the sleepy heap at "forever" and changed the order of
equal-priority entries; the port's heap now matches the oracle's at
every dumped frame of `18-13-02` through 2534.

### Note 55

`SupplyWarehouseDockUpdate::action` twitches a docker that is too far
away by `GameLogicRandomValue(-range, range)` on each axis, where
`range` is the `Real` `0.4 * PATHFIND_CELL_SIZE_F`. That is the integer
overload, so each offset is a whole number in `-4..=4`, not a real draw
(`ea-SupplyWarehouseDockUpdate.cpp` 107-108; the oracle logs
`GetGameLogicRandomValue = -2 (-4 - 4)` at Golden frame 2620). Golden
matches its recorded CRCs through frame 3700.

### Note 56

`StealthUpgrade::upgradeImplementation` sets `OBJECT_STATUS_CAN_STEALTH`
on the object and, for a `SPAWNS_ARE_THE_WEAPONS` spawner, on its
slaves. `SupplyCenterProductionExitUpdate::exitObjectViaDoor` gives a
new object the building's `GrantTemporaryStealth` frames when the
building is stealthed (`ea-SupplyCenterProductionExitUpdate.cpp`
138-150), and `StealthUpdate::update` returns `calcSleepTime()`, so a
grant cancelled during the update leaves the module asleep forever
(`ea-StealthUpdate.cpp` 584-587, 731-737). In `15-07-24` a camouflaged
supply stash's new worker wakes at frame 1487 as in retail, and the
sleepy-update heap matches the oracle's at frames 1480-1490.

### Note 64

`ReplaceObjectUpgrade::upgradeImplementation` removes the object from
the pathfinder and destroys it, makes the `ReplaceObject` template on the
same team at the same transform, adds its footprint, runs its create
modules' `onBuildComplete` and calls
`onStructureConstructionComplete(me, replacement, FALSE)`
(`ea-ReplaceObjectUpgrade.cpp` 70-108, `ea-Player.cpp` 1668-1689). The
replacement's power therefore counts twice, once on joining its team and
again on completion, as in retail. In `366648` the GLA fake arms dealer
(object 234) becomes a real one (object 256) at frame 2060.

### Note 68

`Bridge::getBridgeHeight` builds a `PlaneClass` from three corners and
intersects it (`ea-TerrainLogic.cpp` 941-957). `Vector3::Dot_Product`
is written `a.X*b.X + a.Y*b.Y + a.Z*b.Z` (`ea-vector3.h` 293-298), but
only adding `Y*b.Y + Z*b.Z` before `X*b.X` reproduces the oracle: the
written order puts Kana's object 332 two ulps high at frame 2900
(`416A8D6F` against `416A8D6D`). The retail build computes
`(N.Y*P1.Y + N.Z*P1.Z) + N.X*P1.X` on the x87 stack with no stores
(`0x4e9850`-`0x4e986a`), so the port adds in that order. Kana then
matches every recorded CRC of its oracle trace, through frame 3000.

### Note 71

`Object::calculateHeightAboveTerrain` overrides `Thing`'s with the
object's layer height (`ea-Object.cpp` 2775-2782), and
`isAboveTerrain` and `isSignificantlyAboveTerrain` reach it
(`ea-Thing.cpp` 287-337). The port uses the clipped layer height for
those checks in physics collisions, the attack approach, crate pickup,
demo traps, slow death and parked aircraft as well as in the places of
finding 67; the call sites that retail writes with `getGroundHeight`
keep the ground.

### Note 84

`Thing::Thing` makes the transform the identity (`ea-Thing.cpp` 74).
An object nothing orients keeps +0 at m01, where `setOrientation(0)`
builds -0: Kana's flamethrower stream 422, which `Weapon::newProjectileFired`
creates and `ProjectileStreamUpdate` only moves, has the identity's
transform CRC at frame 3538.

### Note 87

`BuildAssistant::update` refunds a sold structure with no `RefundValue`
at `calcCostToBuild × GlobalData::m_sellPercentage`, and retail's
GameData.ini sets `SellPercentage = 50%`. Money is not in the logic CRC,
so a full refund went unnoticed until it paid for production retail
refused: in 12-11-35, player 3 sells its 2000-cost command center at
frame 668, and with 1000 rather than 2000 back it cannot afford the
second Gattling queued at 3245.

### Note 94

`InstantDeathBehavior::onDie` ends with `TheGameLogic->destroyObject`
once its die mux applies and the AI was not already dead, so the object
leaves the list at the end of that frame. A Patriot EMP missile
(`MissileCallsOnDie`) dies on detonating and is gone the same frame
rather than after `KillSelfDelay` (15-07-24 missile 325, frame 3778).

### Note 128

`PowerPlantUpgrade::upgradeImplementation` adds the template's
`EnergyBonus` to the controlling player's production
(`Player::addPowerBonus`) before extending the rods; `onDelete` and a
disabled edge already took it away. Without it an American skirmish
AI with Advanced Control Rods counted itself underpowered and forced
a power plant: in 00-03-45, player 9 built one at frame 4621 instead
of retail's War Factory. 00-03-45 now matches through frame 4700 and
15-07-24 through 6000.

### Note 135

`PartitionFilterFreeOfFog` passes only `OBJECTSHROUD_CLEAR`: every
cell the object covers must be clear for the searcher's player. An
object only partly out of the fog is `OBJECTSHROUD_PARTIAL_CLEAR` and
is rejected, so a human's idle unit skips an enemy at the fog's edge
for one wholly in sight.

### Note 161

The move states keep `MODELCONDITION_MOVING`, `CLIMBING` and
`RAPPELLING` up to date, and some logic reads them: a weapon's launch
bone comes from the condition state that is current. In
`AIInternalMoveToState::onEnter` a unit whose physics is still motive
takes MOVING, or CLIMBING on a cliff cell. A dozer that is also a
harvester takes MOVING. Each `update`, an unpinched cliff cell gives
CLIMBING, or RAPPELLING if the locomotor moves backwards; more than
7 blocked frames clears MOVING; otherwise MOVING is set, and when not
on a cliff CLIMBING and RAPPELLING are cleared
(`ea-AIStates.cpp:1638-1658,1830-1866`). Movement completion clears
MOVING (`ea-AIUpdate.cpp:1050`), as do the attack-move and
attack-follow states while their attack runs (`ea-AIStates.cpp:3615,
4446`). In 12-11-35 at frame 6611, infantry tank hunter 631 fired
missile 741 while moving. Retail launched it from the
`ATTACKING|FIRING_A|MOVING` state's bone; the port used the
FIRING_A state's bone, and the missile's transform differed at 6612.

### Note 169

`Object::getObjectExitInterface` falls back to the contain module
when no behavior has an update exit interface, and `OpenContain` is
its own `getContainExitInterface` (`ea-Object.cpp:2559-2582`,
`OpenContain.h:200`). `MSG_SET_RALLY_POINT` on a tunnel, bunker or
other container without a production exit therefore stores
`OpenContain::m_rallyPoint` (`ea-OpenContain.cpp:1509-1513`), and
`exitObjectViaDoor` appends it after the exit end point that it
already gives twice (`ea-OpenContain.cpp:1024-1029`). The port's
rally point lookup knew only the production and parking exits, so it
dropped such a point, and contained units and spawns leaving by an
exit path stopped at the end bone. In 05-01-50, player 3 set Tunnel
Network 547's rally point at frame 7929 and then ordered quad cannons
552, 574 and 602 out (7958-7997). In retail each one reached the exit
end and moved on to the rally point, so at 8000 it was waiting for a
new path and its old one carried it forward with a pivot turn. The
port braked at the end, and 552 diverged from 8002. The replay's
first recorded mismatch moves from 8100 to 8200.

### Note 178

`ArmorUpgrade::upgradeImplementation` sets `ARMORSET_PLAYER_UPGRADE`
on the object's body (`ArmorUpgrade.cpp:87-105`,
`ea-ActiveBody.h:100`), and the next damage takes its armor from the
set those flags pick (`ea-ActiveBody.cpp:269`). The port parsed the
module but its upgrade did nothing, so an upgraded unit kept its
plain armor. In `18-13-02` Raptor 634 had the Countermeasures
upgrade (`CountermeasuresAirplaneArmor`); at frame 8974 a tunnel
defender's 50-point `INFANTRY_MISSILE` rocket took 50 health in
retail and 60 in the port, through `AirplaneArmor`'s 120%. The
chemical-suit terrain decal the module also sets is drawing only.
The replay's first recorded mismatch moves from 9000 to 9100; the
other replays are unchanged. Past that, `AIMoveToState::update`'s
missile lead takes `delta.length()` inlined
(`0x5ce91d`-`0x5ce940`), which adds y² and z² before x²; the port
summed x² first, so at frame 9053 missile 1426's goal was one ulp
off in x and its heading drifted from frame 9055. With retail's
order the objects match through frame 9073; missile 1437, diverted
to countermeasure flare 1441 at frame 9073, still differs from 9074.

### Note 192

`Object` overrides `Thing::calculateHeightAboveTerrain` and measures
from its own layer: `pos->z - TheTerrainLogic->getLayerHeight(x, y,
m_layer)` (`community-Object.cpp:2860-2866`). So
`isSignificantlyAboveTerrain` (`community-Thing.cpp:338-343`) is false
for a unit driving on a bridge deck, however high the deck is above
the ground. `outOfWeaponRangeObject` checks the attack view only for
a victim that is not significantly above the terrain
(`community-AIStates.cpp:1140-1143`). It applies the same test in
`Pathfinder::isViewBlockedByObstacle` (`community-AIPathfind.cpp:5626`),
and in an object-creation nugget's `SkipIfSignificantlyAirborne`
(`community-ObjectCreationList.cpp:785`). The port's helper already
resolved the layer, but those three sites measured from the ground
height, so a bridge victim counted as airborne and never had its view
checked. They now use the helper. In 00-31-22, Gattling Cannon 1035
was firing at Gattling Tank 1571 while the tank drove down a bridge
toward the bank. At frame 9524 the tank, on its deck, was behind an
obstacle. Retail's range condition failed, the immobile cannon's
attack ended, and it went idle (the RNG log shows its `AIIdleState`
draw where the port drew the shot's damage). The port kept shooting
until the deck was within 0.64 of the ground, three frames later.
00-31-22's first recorded mismatch moves from 9600 to 9800; the
other replays are unchanged.

### Note 194

`SpecialPowerCreate::onBuildComplete` calls `onSpecialPowerCreation`
on each of its object's special-power modules, once
(`GeneralsMD/.../Object/Create/SpecialPowerCreate.cpp:58-73` in the
community checkout). The `SpecialPowerModule` constructor starts no
countdown for an object under construction, so with
`RETAIL_COMPATIBLE_CRC` its `m_availableOnFrame` stays 0
(`community-SpecialPowerModule.cpp:97-124`). Only
`onSpecialPowerCreation`'s `startPowerRecharge` makes a built
superweapon wait its reload time
(`community-SpecialPowerModule.cpp:209-225, 406-441`). The port's
`on_build_complete` had this branch, but the module was never given
the create state that marks `m_needToRunOnBuildComplete`, so the
branch never ran. Every structure built with a superweapon was ready
at once, unless a pause had held it back. In 05-01-50 the AI player's
Particle Cannon Uplink 861 finishes building at frame 9899. At 9900
the port's `SKIRMISH_SPECIAL_POWER_READY` found it ready
(`community-ScriptConditions.cpp:1906-1951`), and
`doSkirmishFireSpecialPowerAtMostCost` drew
`computeSuperweaponTarget`'s grid direction
(`community-ScriptActions.cpp:4225-4295`,
`community-AIPlayer.cpp:1174-1240`). Retail's RNG log has no such
draw, so every later draw moved by one. `SpecialPowerCreate` now
takes the create state. The placement census counts its 52 modules
as ported, not unported. The first recorded mismatch moves from 9900
to 10900 in 05-01-50, from 11100 to 11700 in 00-03-45, and from
10200 to 12500 in 00-41-30. The other replays are unchanged.

### Note 202

`HelicopterSlowDeathBehavior::update` pushes a falling helicopter
along its spiral with `Cos(m_forwardAngle) * m_forwardSpeed` and
`Sin(m_forwardAngle) * m_forwardSpeed`
(`reference/community-HelicopterSlowDeathUpdate.cpp:357-361`). In the
rng build `Cos` and `Sin` are `fld; fcos; ret` and `fld; fsin; ret`
(`0x8c89d0`, `0x8c89c0`), and the caller multiplies each result by
`m_forwardSpeed` on the stack before it stores the force
(`0x65bef7`-`0x65bf21`). The product therefore takes the unrounded
extended cosine and sine. The port rounded both to `Real` first, so
the push differed by an ulp on many frames. In 05-01-50, Comanche 1291
was shot down at frame 11233; its x push at 11234 was `C0E6954F` in
the port against `C0E6954E`. The hidden velocity difference moved its
x one ulp off retail's at frame 11380, which the rng oracle's
per-frame object CRC shows (a brute force of the transform hash
gives retail's x as `44E22DA5`). The RNG logs matched through 11405.
05-01-50's first recorded mismatch moves from 11400 to 12600; the
other replays are unchanged.

### Note 203

`ActionManager::canEnterObject` asks `isObjectShroudedForAction`
right after its dead-goal check: a human player's unit, asked by
anything but a script, cannot enter a goal that is fogged or worse for
its player (`Common/RTS/ActionManager.cpp:100-125, 544` in the EA
checkout). An object on no partition cell, such as one off the map,
is shrouded (`PartitionManager.cpp:1621-1623` in the community
checkout). `AIEnterState::onEnter` and `update` ask it with the unit's
last command source (`reference/ea-AIStates.cpp:6229, 6312`),
`privateEnter` with the command's, and the guard's enter search with
`CMD_FROM_AI`. `canHijackVehicle`, `canConvertObjectToCarBomb` and
`canSabotageBuilding` ask it too (`ActionManager.cpp:833, 868, 930`),
which `CommandButtonHuntUpdate`'s scan calls with `CMD_FROM_AI`, so a
human's hunt passes over a fogged target to one it can see. The port
left the check out of every enter and of those three. In 366648,
tunnel defender 9029 of the human player Prodigy was walking into
Battle Bus 6168 while the bus sat in a tunnel network. At frame 11599
the bus came out of a far tunnel at (1117, 74), in Prodigy's fog.
Retail's enter failed there and the defender went idle, drawing
`AIIdleState::onEnter`'s sleep offset; the port kept walking, one draw
short. Tests whose objects clear no shroud, or stand off the map, now
reveal the map for the human or widen it. 366648 now matches to its
end, 134 checks, where its first recorded mismatch was 11600, and
Golden's moves from 14200 to 14800; the other replays are unchanged.

### Note 216

`SpecialPowerModule::triggerSpecialPower` calls `createViewObject`
before `startPowerRecharge` (`reference/ea-SpecialPowerModule.cpp:
474-520`). That makes `TheGlobalData->m_specialPowerViewObjectName`
(GameData.ini's `SpecialPowerViewObject`, `SuperweaponPing`) on the
player's default team. It then sets its `DeletionUpdate` lifetime with
`setLifetimeRange(duration, duration)`, which makes the second of two
draws. `OCLSpecialPower::doSpecialPowerAtLocation` triggers through the
base before it creates its list (`reference/ea-OCLSpecialPower.cpp:
153-247`). The port parsed the name, but only tests published it to
the logic crate, so no replay ever made the ping. In 15-07-24 at frame
14877, an AI's `doSkirmishFireSpecialPowerAtMostCost` fired an A-10
strike. Retail first made `SuperweaponPing` 3066 and drew its two
lifetime values (300, then 900). The port went straight to the jets,
so every later id and the seed were off by one object and two draws.
`load_game_data` now publishes the parsed name, as the engine's global
data does for any host, so replays and scenarios make the view object
whenever a power's `ViewObjectRange` and `ViewObjectDuration` are both
nonzero. The ping's id, transform and draws match the rng oracle, and
the summary lines and seed match from 14801 to 14904. 15-07-24's first
recorded mismatch moves from 14900 to 15400, and 12-11-35's from 17000
to 19800. The other replays are unchanged.

### Note 217

`MobMemberSlavedUpdate::update` remembers its nexus's current
victim as `m_primaryVictimID` and forgets it only when the nexus
idles; a member that is not self-tasking and has no victim of its own
attacks that remembered victim with `aiAttackObject(primaryVictim,
999, CMD_FROM_AI)` (`reference/ea-MobMemberSlavedUpdate.cpp:198-207,
312-317, 334-345`). The port kept no primary victim, so the member
stayed idle and its weapon kept its old maximum shots. In 00-03-45 the
rock-throwing mob around nexus 3427 lost its own targets while the
nexus still had one; at frame 13278 retail's members' weapon CRC lines
carried the 999-shot attack (rng oracle, every frame) and the port's
did not. The member module now keeps the victim. Then
`SpawnBehavior::computeAggregateStates` set the nexus to its members'
average health through `ActiveBody::setInitialHealth`, whose
`initialPercent/100.0f` (`reference/ea-ActiveBody.cpp:879-891`)
retail computes as a multiply by the rounded reciprocal `0.01f`: at
frame 13297 the 99999-health nexus at 98% was 0x47BF6782 in retail and
0x47BF6783 with the port's quotient. The factor is now `percent *
0.01`. Every object and weapon CRC line then matches the oracle
through frame 13304, its last. 00-03-45's first recorded mismatch
moves from 13300 to 13500; 00-31-22 and 00-41-30 are unchanged, and
the other seven replays were not yet compared.

### Note 225

`PartitionFilterStealthedAndUndetected` hides a container whose
occupants are all `STEALTH_GARRISON` (the first undetected) only
when `getApparentControllingPlayer` names an enemy
(`reference/ea-PartitionManager.cpp:5542-5567`). `OpenContain`'s is
NULL (`reference/ea-OpenContain.h:143`); only `GarrisonContain`
answers. The mood and hunt scans' copy of the filter applied the
test to transports and overlords with the container's real owner,
and not to garrisons at all; the copies used by the guard scan and
by command buttons were already right. In 00-03-45 at frame 14880
Crusader 4508's hunt scan took Combat Bike 2587 in retail: priority
30 from its rider less 28 for distance, level with mob nexus 3344's
28 less 26, and the higher priority wins the tie (logged from a
patch of `AI::findClosestEnemy`'s loop). The port rejected the bike
because its one rider, 2429, counts as a stealthed occupant, and
kept the nexus. The scans now share the one filter. 00-03-45's
first recorded mismatch moves from 14900 to 17200.

### Note 226

`StealthUpdate::isDisguised` is `m_disguiseAsTemplate != NULL`
(`reference/ea-StealthUpdate.h:130`; retail tests the pointer at
+0x3c of the module, 0x7119bb), not `m_disguised`.
`disguiseAsObject(NULL)` clears the template and sets the player
index to 0 at once, while `m_disguised` and the `DISGUISED` status
last until the reveal's half point; a new disguise sets the template
at once and `m_disguised` at the half point. The port's
`getAbleToAttackSpecificObject` and mood filter asked the `m_disguised`
flag (and the status), so through the first half of a reveal they
asked what player 0 is to the attacker and found it no enemy.
`markAsDetected` likewise asks `isDisguised` before dropping the
disguise. In the Golden replay at frame 16520 Bomb Truck 2193 began
dropping its disguise two frames after Rebels 368, 363 and 299 had
acquired it; retail's kept aiming, the port's attacks failed
`cannotPossiblyAttackObject` and each drew an idle delay. All three
sites now ask for the template. The replay's first recorded mismatch
stays at 16600 until note 229.

### Note 227

`StealthUpdate::changeVisualDisguise` destroys the object's
drawable and binds a new one made from the template it is disguised
as, giving it the old one's model condition flags, and binds one of
its own template again when the look comes off
(`reference/ea-StealthUpdate.cpp:984-1112`). Everything logic asks
of the drawable is therefore the disguise's art while the look is on:
`getPristineBonePositions`, `getBarrelCount`,
`getProjectileLaunchOffset` and the turret bone lookup. The port
always used the object's own template. In the Golden replay at frame
16049 disguised Bomb Truck 2192 became damaged and
`TransitionDamageFX` picked one of the `Smoke` bones: retail drew
`GameLogicRandomValue(0, 4)`, the port `(0, 5)` (the truck's own
model has six). The value was the same and only an effect's place
depends on it, but a look with no such bone would not draw at all.
The stealth module now remembers the drawable's template from the
half point of a disguise to the half point of its reveal, and the
four lookups use it.

### Note 231

Two faults kept the GPS Scrambler from working. First,
`GrantStealthBehavior::grantStealthToObject` takes an object that
is any of the module's `KindOf` (`isAnyKindOf`,
`reference/ea-GrantStealthBehavior.cpp:191`); the port asked for all
of them, and nothing is both `INFANTRY` and `VEHICLE` as the stock
scrambler lists, so no unit was ever granted stealth. Second,
`AIUpdateInterface::canAutoAcquireWhileStealthed` is true for a unit
whose `StealthUpdate` is `GrantedBySpecialPower`, whatever its
`AutoAcquireEnemiesWhenIdle` says (`reference/ea-AIUpdate.cpp:
4483-4488`); the port only read the `Stealthed` flag and vetoed the
idle scan of every scrambled unit. In 12-11-35 a scrambler cast at
frame 22812 reached Scorpions 6529, 6403 and 5613 within three
frames. Retail then ran their `StealthUpdate` every frame (seen in a
log of every module the sleepy update loop runs, which otherwise
matched the port module for module), and at 22817 Scorpion 6403,
stealthed and idle, drew its mood check's offset (a log of that
draw's callers). 12-11-35's first recorded mismatch moves from 22900
to 23300.

### Note 237

`SpectreGunshipDeploymentUpdate` ends by selecting the new gunship
for the command centre's controller
(`SpectreGunshipDeploymentUpdate.cpp:245`). The port treated this as
client work, but `GameLogic::selectObject` creates and destroys a
temporary `AIGroup`, which advances `m_nextGroupID`, and replaces the
player's logic selection (`GameLogic.cpp:2619-2666`). In 00-41-30 at
frame 21610 an AI player's gunship arrived; from then on retail's AI
group ids, which the logic CRC includes, ran one ahead of the port's.
00-41-30's first recorded mismatch moves from 21700 to 22000, and
05-01-50's from 19300 to 19600.

### Note 244

`SpecialAbilityUpdate::startPreparation` handles
`SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` in the same case as
`SPECIAL_HACKER_DISABLE_BUILDING` and the two other Black Lotus hacks:
unless the target is allied it calls `createSpecialObject` (the
`BinaryDataStream`), and only once an object is made does it swap
UNPACKING for FIRING_A. The port gave the capture its own case, which
set FIRING_A and made no object. In Golden, Black Lotus 5255 finishes
unpacking at 24705, where retail allocates BinaryDataStream 6785, so
every later object id shifted. Golden's first recorded mismatch moves
from 24800 to 27700.

### Note 247

`W3DModelDraw.h` defines `CACHE_ATTACH_BONE` ("helps solve a
projectile-launch-offset problem for double-upgraded technicals"), so
`W3DModelDraw::getProjectileLaunchOffset` does not move the launch
transform to the bone its module is attached to
(`AttachToBoneInAnotherModule`). Instead the cached
`getAttachToDrawableBoneOffset` (that bone's pristine translation,
unturned, or zero when the drawable lacks it) is added to the turret's
turn and pitch positions
(`reference/ea-W3DModelDraw.cpp`, `getProjectileLaunchOffset` and
`W3DModelDrawModuleData::getAttachToDrawableBoneOffset`). The port had
the `#else` branch: it added the bone's translation, turned by the
drawable's orientation, to the launch transform, and turned the turret
about its unmoved bone. In 18-13-02 at frame 15838, crate-upgraded
Technical 625 (gun module attached to the truck's `Dum_Turret`) fired
TechnicalCannonWeapon from Muzzle02. Retail's GenericTankShell 4323
starts at the chassis plus Muzzle02 turned by the 180-degree art angle;
the port's started 8.6 units further forward and 2.9 higher, so the
shell's path and later draws diverged. The cache is per module data
and set on first use; the port reads the bone each time, which differs
only if the attach module's state changes the bone. 18-13-02's first
recorded mismatch moves from 15900 to 19200. Not ported:
`Object::getSingleLogicalBonePositionOnTurret` would get the same
offset in its turret position from `getProjectileLaunchOffset`.

### Note 248

`W3DTerrainLogic::getLayerHeight` clips by default (`clip = true` in
`TerrainLogic.h`): a bridge raises a layer's height only where
`findBridgeLayerAt` finds the point on it (`isPointOnBridge`).
Elsewhere the result is the ground's height. The only caller that
passes `clip = false` is `Locomotor::handleBehaviorZ`'s
`Z_SMOOTH_RELATIVE_TO_HIGHEST_LAYER` ("return the height, even if off
the edge of the bridge proper"). The port's `ai::layer_height` took
any bridge of the layer wherever the point was. It now clips, and
`unclipped_layer_height` serves that one locomotor case. In 00-31-22
at frame 15433, Tank Hunter 989 fired at 3752, which was on a bridge
layer. The scatter moved the landing point (1547.6, 1291.6) off the
deck: retail aimed at the ground there (z 44.866, plus the missile's
10-unit approach height), and the port aimed at the deck's plane
(z 46.061). TankHunterMissile 5227 thrusts toward its goal once it
may turn, so at 15439 its acceleration differed. 00-31-22's first
recorded mismatch moves from 15500 to 16600.

### Note 253

`Object::setStatus` and `clearStatus` of `STEALTHED`, `DETECTED` or
`DISGUISED` redo the partition looks (`handlePartitionCellMaintenance`)
of an object with a `ShroudRevealToAllRange` whenever the status
changes (`ea-Object.cpp:996-1004`): the old look waits in the unlook
queue and a new look is added. The port's `StealthUpdate` wrote the
bits directly. In 15-07-24 a stealthed Scud Storm (2078) changed its
stealth status at 15777, and only the partition CRC differed at the
next check. 15-07-24's first recorded mismatch moves from 15800 to
17800.

### Note 255

`PartitionFilterLineOfSight` tests terrain from eye to eye and then
`Pathfinder::isViewBlockedByObstacle`, whose `isAttackViewBlockedByObstacle`
blocks nothing unless `AttackUsesLineOfSight` is set and the looker is
`ATTACK_NEEDS_LINE_OF_SIGHT` (`ea-AIPathfind.cpp:9393-9404`); its
weapon-terrain test and obstacle walk come after that gate. The port's
`has_line_of_sight` ran them for any unit, which only the special
ability's `isWithinStartAbilityRange` (`ApproachRequiresLOS`) exposed.
In 00-31-22, Black Lotus 5919 reached its target airfield's start range
at 18616 and, in retail, faced it and began unpacking; the port's Lotus
had a building in the way and kept attack-moving. 00-31-22's first
recorded mismatch moves from 18700 to 20400.

### Note 258

Two Scud Storm differences. (a) `AttackNugget::create` ends by finding
the primary's `RadiusDecalUpdate` and calling
`createRadiusDecal(m_deliveryDecalTemplate, radius, *secondary)` then
`killWhenNoLongerAttacking(true)` (`ObjectCreationList.cpp:213-218`).
`RadiusDecalTemplate::createRadiusDecal` counts the decal as made when
the texture name is non-empty and the radius is positive, whatever the
client draws. A made decal wakes the module next frame, otherwise it
sleeps forever. `RadiusDecalUpdate::update` then runs every frame until
the object is no longer `IS_ATTACKING`, and after that sleeps forever.
The port slept that module forever. In 00-41-30 the extra sleepy entry
on Chem_GLAScudStorm 5831 (retail vtable 00966018, which hooks at
0x4ba84b show updating every frame) changed the heap's tie order: at
36074 Patriot 2231's AI drew its mood offset before Dozer 438's two
attack-idle offsets, while retail drew them the other way round.
(b) `Weapon::getPreAttackDelay` skips the delay for `PREFIRE_PER_CLIP`
once the clip is not full (clip size > 0). For `PREFIRE_PER_ATTACK` it
skips it once the firing tracker counts consecutive shots at the
victim, which a position attack or a missing victim never has. The
port applied every pre-attack delay per shot. Chem_ScudStormWeapon is
PER_CLIP with 3000 ms, so after its first missile at 36137 the port
re-armed 90 frames at 36148 (m_whenPreAttackFinished 36238 against
36137) and fired no second missile at 36149. 00-41-30's first recorded
mismatch moves from 36200 to 36400, and its rng window
b0041-rng36100 now matches every draw and per-frame CRC through 36206.

### Note 265

`GameLogic::friend_awakenUpdateModule` returns before anything else
when the module is `m_curUpdateModule`, the module whose `update()`
the sleepy loop is running (`reference/ea-GameLogic.cpp:2989-2993`;
in the retail rng build `cmp esi,[edi+0x90]; je` at 0x4ba3c3, with
the loop storing the module at `[edi+0x90]` around the call at
0x4ba818/0x4ba82e). The port had no such guard: a self-wake changed
the module's priority and rebalanced it away from the front of the
heap, the loop then wrote the returned sleep at the module's new
index without rebalancing it there, and modules of equal priority
later came out in a different order. `SleepyUpdates::current` now
holds `m_curUpdateModule` while the loop calls an update, and
`set_wake_frame` ignores that module. In 12-11-35, ChinaStandardMines
1087 and 1624 heal with `AutoHealBehavior`; at 27256 the heal reaches
`MinefieldBehavior`, which detonates and damages the mine, and
`AutoHealBehavior::onDamage` calls `setWakeFrame` on the module that
is updating. The port's two AutoHeal modules swapped places in the
heap (the oracle heap dump at 28672 differs only there), which by
28814 put a Scorpion's idle draw before a Tank Hunter missile's
creation draws. 12-11-35's first recorded mismatch moves from 28900
to 38900.

### Note 268

`ProductionUpdate::addToProductionQueue` sets `ACTIVELY_CONSTRUCTING`
through `m_setFlags` unless the drawable already shows it, and
`removeFromProductionQueue` clears it through `m_clearFlags` once the
queue is empty; `update` applies both at its next run
(`ProductionUpdate.cpp:992-1095`, `:646-658`). Every queue and removal
goes through those two. The port kept no such condition, and it is
logic-visible: `OpenContain::monitorConditionChanges` redeploys a
container's riders when its art changes. In 18-13-02, player 2's
`MSG_QUEUE_UPGRADE` at 28716 queued an upgrade on Humvee 12944, which
carries five riders. Retail's humvee art gained `ACTIVELY_CONSTRUCTING`
at 28717 (hooked at 0x65e916, `monitorConditionChanges`' redeploy:
word 1 bit 24, condition 56), and its redeploy put rider 13460 back on
its fire point. That rider had kept walking after entering at 26229,
so its transform differed from 28718. 18-13-02's first recorded
mismatch moves from 28800 to 33300.

### Note 273

`SpectreGunshipUpdate::update` scans for its orbit target through
`PartitionFilterFreeOfFog`, which allows only `getShroudedStatus ==
OBJECTSHROUD_CLEAR` (`PartitionManager.cpp:4981-4984`). That status
is clear only when every cell the object is on is clear; with some
cells fogged it is `OBJECTSHROUD_PARTIAL_CLEAR`
(`PartitionData::getShroudedStatus`, `PartitionManager.cpp:1614-1720`).
The port's gunship filter asked `is_fogged_for` (fogged or worse, the
`isObjectShroudedForAction` test), so it took an enemy that was only
partly clear. It now uses `is_clear_for`, as the AI's own
`PartitionFilterFreeOfFog` does. In 15-07-24, player 7's Spectre
gunship 13338 rescanned at 25614: its reticle held Airfield 517, a
large structure partly in the fog. Retail passed it by, found
FireBase 433 in the wide attack area and fired the gattling (13340) at
it at 25621; the port ordered the gattling onto the airfield, which it
was still aiming at, so its weapon state differed from 25622. The rng
window b1507-rng25600 now matches every draw and per-frame CRC through
25704. 15-07-24's first recorded mismatch moves from 25700 to 27800.

### Note 274

`ModelConditionUpgrade::upgradeImplementation` sets its `ConditionFlag`
with `setModelConditionState` (`ModelConditionUpgrade.cpp:71-79`).
The port parsed the module but did nothing, taking its condition for
drawing only. It is logic-visible through the bones a model state
carries. Chem_GLAPalace's `Upgrade_GLAFortifiedStructure` sets
`USER_1`, and its `USER_1 GARRISONED` model `UBPalaceEGX` has
`FIREPOINT01`, `FIREPOINT02`, `FIREPOINT05` and on but no
`FIREPOINT03`: `getPristineBonePositions` stops at the first missing
bone, so `GarrisonContain::loadGarrisonPoints` caches two fire points
and leaves the other eighteen at the building's center (in the
pristine, damaged and really damaged models alike). Without `USER_1`
the port read `UBPalace_G`'s twenty. In 00-41-30, Tunnel Defender 534
in fortified Palace 2196 entered its aim state against Spectre
gunship 12125 at 36347. Retail's `attemptBestFirePointPosition` chose
a center point (the closest free one to the target), so the rider
stayed at the Palace's position and only turned (retail transform
log); the port moved it to a fire point 43 units away at height
18.8. Its transform differed from 36348, and the draws from 36370.
00-41-30's first recorded mismatch moves from 36400 (recorded 36411)
to none: the replay matches all 370 recorded CRCs to its end.
12-11-35's first recorded mismatch moves from 38900 to 79800.

### Note 280

**A unit that leaves the partition manager during the contact list
drops its other contacts** (`PartitionData::detachFromObject` →
`PartitionContactList::removeSpecificPartitionData`,
PartitionManager.cpp:2320-2330, 2501-2511). While
`PartitionManager::update` processes the contact list, an object whose
data is detached (a unit entering a tunnel or other container in an
earlier, newer contact) has every remaining contact naming it nulled,
so those pairs neither collide nor re-dirty the other object. The port
kept processing them: in 18-13-02 at 33281 quad cannon 19467 entered
tunnel 1114, and its later contact with 22121 still collided and
re-dirtied 22121 before 15848. From 33282 the dirty list's order was
flipped against retail's (oracle hook at 0x51d62f logging every popped
PartitionData), so at 33288 15848 was re-celled before 22121 looked for
collisions and the stale coi in their shared cell no longer gave
retail's 15848↔22121 contact, so 15848 was not blocked.
`PartitionManager` now records objects unregistered while the contact
list is processed (`contact_list_removed`) and skips their pairs. Test:
crates/logic/tests/movement/partition_contact_removed.rs (fails without the
fix). 18-13-02: first mismatch 33300 → none (all 360 CRC checks match,
41032 frames).

### Note 284

Height above the terrain is cached until the object moves.
`Thing::getHeightAboveTerrain` computes
`Object::calculateHeightAboveTerrain` (the position's z less
`getLayerHeight` on the object's layer) once and keeps it in
`m_cachedAltitudeAboveTerrain` while `VALID_ALTITUDE_TERRAIN` is set.
`isAboveTerrain` and `isSignificantlyAboveTerrain` read it.
`setPosition` and `setTransformMatrix` clear the flag. `setOrientation`
keeps it, and `setPositionZ` adjusts it by the change in z. Nothing
clears it when the terrain under the object changes, for example when
`flattenTerrain` lowers the ground for a new structure, or when the
object's layer changes. The port measured the height afresh at each
check. In 15-07-24, missile defender 25192 stood still on the ground,
and at 36418 the terrain under it dropped by 1.25. Retail's physics
update still saw the cached height of 0: the unit was not significantly
above the terrain, so it took lateral friction. Then the ground slam
put it back on the lowered ground with a z velocity of −0.0711. The
port saw 1.25 > 0.64, treated the unit as airborne, skipped the legs'
motive force and friction, and ended the frame at a different x and y.
Its transform CRC differed at 36419. The port now keeps
`Object::altitude_cache`, which `set_position`, `set_transform_matrix`
and `set_transform` clear, and `ai::height_above_terrain` fills it. The
physics update's `airborneAtStart` and `airborneAtEnd` (end: after the
new transform, which recaches), `isSignificantlyAboveTerrain`, and the
`isAboveTerrain` sites read it: bridge damage, demo trap, flight deck,
parking place, capture, slow death, crate collide, and jet guard/combat
drop. Locomotion's `heightAboveSurface` calls `getLayerHeight`
directly, so it stays uncached. 15-07-24's first recorded mismatch
moves from 36500 (recorded 36511) to none: it replays to the end (85582
frames, 855 CRC checks, no mismatch).

### Note 292

A human's buildObjectNow builds nothing over an unmovable object.
`BuildAssistant::moveObjectsForConstruction`
(reference/ea-BuildAssistant.cpp: 1416-1497) returns FALSE when any
object on the site (not a mine, inert, always selectable or removable)
is an enemy of the builder's player or has no AI, still moving every
movable one; `buildObjectNow` (:359-365) then returns NULL for a
`PLAYER_HUMAN` owner ("ai gets to cheat"), before the dozer's construct
task or the instant object. The port ignored the result, so a human's
dozer (MSG_DOZER_CONSTRUCT) took a construct task over, for example, an
enemy infantryman or a neutral object without AI. Now the move answers
whether all could move, and a human's build makes nothing when not;
`AIPlayer::buildStructureNow` skips its follow-up for a NULL object as
retail's `if (bldg)` does. Test: dozer_construct_line.rs
`a_human_s_place_with_something_unmovable_on_it_is_not_built`. Still
not kept in the instant branch (unchanged, pre-existing):
`onStructureConstructionComplete`'s
`friend_adjustPowerForPlayer(TRUE)`, score and script notification, and
`onStructureProduced`'s build-list match.

### Note 300

SpecialAbilityUpdate::isWithinStartAbilityRange with
ApproachRequiresLOS uses iterateObjectsInRange
(SpecialAbilityUpdate.cpp:877-890). The partition cell search sees only
cells within worldToCellDist(range), so a large target whose cell lies
beyond that is not in range yet. d1: 5813 -> 8134. Test:
lotus_capture_line_of_sight
`a_target_beyond_the_searched_cells_is_not_yet_in_range`.

### Note 316

**e6 21761: `PowerPlantUpgrade::onCapture` moves the power bonus.**
reference/checkouts/ea/GeneralsMD/.../Upgrade/PowerPlantUpgrade.cpp:78-106.
An executed upgrade on a plant that is not disabled does
`removePowerBonus` on the old owner and `addPowerBonus` on the new one.
Retail evidence: Energy hooks at 0x5bc560/0x5bc6b0/0x5bc770 show p4
capturing upgraded Lazr_AmericaPowerPlant 117 at 21759. p3 dropped
32→16 and p4 gained 16. The port moved only the base 8, so p3's fire
base build rate differed. Code: capture.rs `on_capture` arm. I removed
the stale comment "A power plant's upgrade gives no bonus yet". Tests:
structure_on_delete.rs
`capturing_an_upgraded_power_plant_moves_its_bonus_too` and
`capturing_a_disabled_upgraded_power_plant_moves_no_power`. **e6 now
matches the whole replay (25366 frames).**

### Note 319

f2 11675: a demo trap finds objects through the partition's cells.
**Lead:** f2 (Seaside Mutiny) diverged at 11675. GLADemoTrap 485 died
one frame early, on ChinaClusterMines made that frame. **Cause:**
`DemoTrapUpdate::update` uses `iterateObjectsInRange(pos, range,
FROM_CENTER_2D)`, which reads the cell lists. A just-made object is not
in those lists until `PartitionManager::update`. The port scanned every
registered object. **Fix:** the scan now goes through
`partition::objects_in_range_of_position` (ITER_FASTEST order), with
retail's loop order. That order matters for the friendly-detonation
early return and break. **Test:**
`demo_trap_detonation::an_enemy_in_range_...` now has a flat-map
partition. It checks no detonation before `partition::update` and
detonation after it. **Result:** f2 now matches all 29417 frames.

### Note 327

f5 36487: matches all 37386 frames. A NeutronBlast unmanned the GLA
Scorpion 16690. Retail then zeroed its experience (45 to 0) and dropped
its veterancy, so its health went from 2.49997 to 2.08331. In retail
this happens in `Object::setDisabledUntil(DISABLED_UNMANNED)`, for any
non-drone. A carbomb scores the kill for its last damager and dies.
Otherwise the object gets `setExperienceAndLevel(0)` and AutoHeal
`undoUpgrade`. The port did this only in `body.rs` `kill_pilot`. The
block is now moved to `properties.rs` `unmanned_losses`, which
`set_disabled_until` calls. The `kill_pilot` copy is removed. Test:
`die_dispatch::a_neutron_blast_takes_an_unmanned_vehicles_veterancy`.
It fails without the fix.

### Note 336

A dying object keeps DYING and, when flung, EXPLODED_FLAILING and
EXPLODED_BOUNCING in its model conditions. `AIDeadState::onEnter` sets
DYING and `onExit` clears it (reference/ea-AIStates.cpp:1507, 1545),
and `SlowDeathBehavior` sets EXPLODED_FLAILING on the fling, swaps it
for EXPLODED_BOUNCING on landing, and clears both and sets PARACHUTING
when snagged in a tree (ea-SlowDeathBehavior.cpp:310, 423-424,
438-441). The port never kept these, so a ranger killed under his
parachute (g6-airforce-6ffa, ranger 13842 died at 27587, the chute
opened at 27590) read his PARA_MAN bone from the wrong state: opening
re-reads the bone through `getPristineBonePositions`, `findBestInfo`
takes `DYING EXPLODED_FLAILING` (bone AIRngr_ADTF2 at frame 0, offset
(-5.107, 1.992, 9.310)) where the port took RUBBLE PARACHUTING
(AIRngr_PHG's last frame, about 7 units away). `ai.rs` sets DYING,
`exit_state_to_clear` clears it, and `slow_death.rs` keeps the exploded
conditions. Test: slow_death_begin.rs. g6's first divergence moves to
42327.

### Note 341

A shockwaved object keeps STUNNED_FLAILING and STUNNED in its model
conditions. Retail's `Object::attemptDamage` sets STUNNED_FLAILING on a
shockwaved object (reference/ea-Object.cpp:1858),
`PhysicsUpdate::update` clears STUNNED on stun relief
(ea-PhysicsUpdate.cpp:704-705), and swaps STUNNED_FLAILING for STUNNED
when a stunned object hits the ground (:789-794). The port never kept
these. In g6-airforce-6ffa, parachute 19931 carrying ranger 19930 was
shockwaved at 42326; the changed model condition makes
`OpenContain::update`'s `monitorConditionChanges` call
`redeployOccupants`, which first puts the rider at the chute's
position, so `positionRider` measures its offset from there and the
rounding of `(theirs - them)` changes: the rider's z was 1 ulp low
(42DAE18D against retail's 42DAE18E). `apply_shockwave` now sets
STUNNED_FLAILING and `update` applies the other two (the flags are
applied after the module borrow ends; retail clears STUNNED before the
landing check, and the check needs IS_STUNNED, which relief has already
cleared, so the order is the same). Tests: shockwave_source (the
shockwaved target flails) and pool_physics (landing turns the flail
into STUNNED, relief clears it). g6's first divergence moves from 42327
to a full match.

### Note 349

`OBJECT_STATUS_REPULSOR` set on an object wakes its
`ObjectRepulsorHelper` two seconds later, and the helper clears the
status and sleeps forever. `Object::setStatus` calls
`m_repulsorHelper->sleepUntil(now + 2*LOGICFRAMES_PER_SECOND)` when
the status goes on (reference/ea-Object.cpp:978-994;
`ObjectHelper::sleepUntil` does nothing for a destroyed object), and
`ObjectRepulsorHelper::update` clears it
(ObjectRepulsorHelper.cpp:45-52). The port set the status in
`ActiveBody::attemptDamage` (and the NAMED/TEAM_SET_REPULSOR script
actions) but never woke the helper, which had no update. A damaged
repulsable object kept repulsing forever, and the missing helper
update changed the sleepy heap's shape: in s4 ShockWave's
ViralGasCloudSlave 27206 (KindOf CAN_BE_REPULSED), damaged at 15870,
ran the helper at 15930 in retail (found with the update-order hook
target/tmp/upd/mkupd.sh on the ShockWave tree), which put Patriot
battery 681's FireWeaponUpdate ahead of a mob member at 15941 and
moved the RNG draws (first CRC difference 15964).
`body::set_repulsor_status` now sets or clears the status and wakes
the helper, and frame.rs runs the helper's update. Test:
repulsor_helper.rs. s4: 15964 -> matches all 20000 frames.

### Note 352

`BuildAssistant::isRemovableForConstruction` returns FALSE for an
INERT object before it asks whether the object is effectively dead;
the `DEBUG_CRASH` ahead of that return is compiled out of the release
build (reference/ea-BuildAssistant.cpp:1355-1383). The port went
straight to the dead check, so clearing a construction site
(`clearRemovableForConstruction`) destroyed dead INERT objects.
ShockWave's `BunkerBusterExplosionEffectObject` is INERT and stays as
a dead object after its LifetimeUpdate death (its DestroyDie is for
EXPLODED only). In sw7craft s6-tank-ffa3 the AI placed a
Chem_GLAStingerSite over five of them at 10252; retail kept them, the
port destroyed them. `is_removable_for_construction` (ai_player.rs)
now returns false for INERT. The other callers already skip INERT
before asking, so only the site clearing changes. s6-tank-ffa3's
first divergence moves from 10253 to a full match (20000 frames), and
s5-air-vs-nuke's from 11561 to 18693. Test:
`an_inert_object_is_never_removable_for_construction` (ai_player.rs
unit tests).

### Note 364

A busy ally blocks a building site.
`BuildAssistant::isLocationClearOfObjects`
(ea-BuildAssistant.cpp:704-711) does not try to move an allied unit
off the footprint when that ally is busy: an ally whose status has
`OBJECT_STATUS_IS_USING_ABILITY` *or whose AI is in the busy state*
(packing an ability, a hack in progress) makes the location
illegal, even for a check that only forbids enemy overlap. The port
only tested the ability status bit, so a GLA AI placed a structure
on top of a busy allied worker and the build queues split. The port
now also asks the ally's AI `is_busy()`
(`crates/logic/src/build_assistant.rs`). Crafted h5 (gla 6-player
FFA) diverged at 4532 and now matches to the end. Test:
`build_assistant_no_builder_and_priority::a_busy_ally_on_the_site_blocks_an_enemy_only_check`.

### Note 383

Burning sets and clears the AFLAME and SMOLDERING model conditions.
`FlammableUpdate::tryToIgnite` sets `MODELCONDITION_AFLAME` along
with `OBJECT_STATUS_AFLAME`, `update` sets
`MODELCONDITION_SMOLDERING` when the object becomes burned and
clears `AFLAME` when the fire is out
(`reference/ea-FlammableUpdate.cpp:146-166, 199-201`). The port set
only the status bits. The model condition is logic-visible: a
container's `OpenContain::update` (`monitorConditionChanges`)
redeploys its riders when its drawable's condition changes. In
sw12craft x2-twilight-3v3-long, Overlord 33874 caught fire on
17406; retail logged the condition change (bit 61, AFLAME) and
redeployed its propaganda tower 48076 (hooked
`monitorConditionChanges` and `redeployOccupants` in the rng
build), the port did not. x2 17407 -> 24898. Test
`firespread::burning_sets_and_clears_the_aflame_and_smoldering_conditions`.

### Note 385

Model conditions the port did not keep.
The port keeps the drawable's module-set model conditions in
`Object::module_conditions`. They choose the art's ConditionState
and with it the fire bones, so they are logic state. An audit of
every set/clear site in GameLogic
(target/tmp/forkSW24-modelconditions.md, 84 grouped sites: 62
present, 22 missing) found these missing and now ports them:
- `EnemyNearUpdate::update` sets `ENEMYNEAR` as an enemy comes near
  and clears it as none is.
- `Locomotor::moveTowardsPositionHover` keeps the locomotor's
  `OVER_WATER` flag (bit 5) and the condition.
- `PhysicsUpdate::update` sets `FREEFALL` along with
  `DISABLED_FREEFALL`, and clears it once grounded.
- `SalvageCrateCollide::doArmorSet` switches
  `ARMORSET_CRATEUPGRADE_ONE`/`_TWO` with the armor set.
- `JetAIUpdate::update` shows `JETEXHAUST` while the jet moves on
  its air locomotor. `JetPauseBeforeTakeoffState` turns
  `JETAFTERBURNER` on, and `JetTakeoffOrLandingState::onExit` turns
  it off again (the helicopter state does neither). Still missing:
- `RailedTransportDockUpdate`'s `MOVING`, because the dock update
  itself is unported.
- `DeliverPayloadAIUpdate`'s `DOOR_1_*`.
- Art-only conditions on unarmed objects, which cannot reach the
  logic. ShockWave crafted z6-mixed-ffa6 still first differs at
  25509; that is unrelated (see forkSW24-findings.md).

### Note 386

A load rebuilds an airfield's parking spaces and runways from the
bones.
of a new drawable, not of the airfield's current look.
`ParkingPlaceBehavior::xfer` calls `buildInfo` before it reads the
occupants (`reference/ea-ParkingPlaceBehavior.cpp:967`), and
`buildInfo` asks the drawable for its pristine bones in its current
condition state. During a load the drawable is the one just made
with the object. The game client's block, which restores the
drawable's condition flags, comes after the logic's
(`GameState.cpp:319` and `:324`). `ActiveBody::xfer` restores
`m_curDamageState` without telling the drawable
(`reference/ea-ActiveBody.cpp:1559`). So the bones are those of the
new drawable's conditions, which are only the forced NIGHT and SNOW
(`Object::onDrawableBoundToObject`). The port derives the
drawable's conditions from the object's state
(`art::model_condition`), so a damaged airfield's load picked the
damaged model, whose parking bones differ by up to about 22 units
and swap two spaces. A jet that was taxiing to its space then went
to the wrong spot (Nic 00-41-30 frame 28047 after a load at 28000;
Emkill 15-07-24 frame 34660 after a load at 34000). The load now
builds the spaces with the object's `time_and_weather` conditions
only (`parking_place::build_info_on_load`). In-game builds still
use the derived conditions. Test:
`parking_exit_accessors::a_load_builds_the_spaces_on_a_new_drawables_bones`.
The flight deck needs no change: the port keeps its saved deck
positions rather than rebuilding them. They equal what retail
rebuilds as long as the deck was first built on its pristine model.

### Note 388

Nested partition searches share one iteration flag.
Retail `PartitionManager::getClosestObjects`
(ea-PartitionManager.cpp:3281-3312, `FASTER_GCO` build) dedupes
objects across cells with `static Int theIterFlag`, incremented
once per search, and a per-object `PartitionData::m_doneFlag`
(reset to 0 when the data is created, :1555). The routine is not
reentrant: its debug build asserts so, but release does not. A
search started from inside a filter increments the shared flag, so
the outer search skips every object the inner search marked and
meets again the ones it had marked itself.
`Weapon::isWithinAttackRange` against a structure with a contact
weapon runs `iteratePotentialCollisions`, which is such a search,
and `PartitionFilterPossibleToAttack` reaches it during
`AI::findClosestEnemy`, so a terrorist's hunt scan can miss the
unit beside it. The port kept a fresh set per search; it now keeps
the shared counter and one done flag per object index
(`PartitionManager::gco_flags`), reset by `register_object` and by
a load. They are scratch state, neither saved nor compared. In
stock crafted9 n1-burton-heroes-2v2 (rng oracle hooks, frame 11240)
a weapon-range search marked unit 2769, terrorist 2021's hunt scan
then skipped it and took supply truck 695, whose failed path made
the 48-cell pathfinder difference. n1 11241 -> none (all 33667
frames match). Test
`partition::tests::a_search_inside_a_filter_hides_what_it_met_from_the_outer_one`.

### Note 389

A unit in production makes an upgrade button invalid to use.
`CommandButton::isValidToUseOn` refuses an object whose
production queue holds an entry with
`getProductionUpgrade() != NULL`. `ProductionEntry` keeps
`m_objectToProduce` and `m_upgradeToResearch` in one union, so
the test is true for a unit entry too, and retail 1.04 refuses
any object with anything in its queue (rng build 0x54085b tests
the shared slot at entry+8). The port tested only upgrade
entries. In ShockWave sw14craft z6 at frame 25209 a
`TEAM_PARTIAL_USE_COMMANDBUTTON` at 50% of
Command_UpgradeEMPMines found 12 valid members in retail (two war
factories and a barracks were building units) and chose six; the
port found 15, chose seven, reached the propaganda center and
placed its EMP mines at 25509. The hooked retail build logged both
the validity answers and the six doCommandButton calls. z6 (first
mismatch 25509) and sw12craft x2 (24898) now match retail to the
end.

### Note 398

A structure built out of thin air counts its energy.
`BuildAssistant::buildObjectNow` makes a structure under
construction, so `becomingTeamMember` does not count its energy. It
then simulates `Player::onStructureConstructionComplete`, which
calls `structure->friend_adjustPowerForPlayer(TRUE)`
(`reference/ea-Player.cpp:1685`). `Energy::objectEnteringInfluence`
does not check construction status, so the energy counts at once,
even though the solo AI's build list clears the status only
afterwards. The port simulated the completion's footprint, score
and AI callback but left out the power. An AI's initially built
power plants therefore never counted. ShockWave GC_LaserGeneral's
AI read as unpowered at frame 0, and its "If Power is Low" script
drew an extra random timer. Test:
`an_initially_built_power_plant_counts_its_energy` in
`crates/logic/tests/ai_skirmish/ai_build_list_unit.rs`.

### Note 426

findSuitableAirfield's map-status filter runs after the parking reservation.
`PartitionFilterSameMapStatus` follows the reserving
`PartitionFilterHasParkingPlace`: an off-map jet refuses on-map airfields
but they keep the space the earlier filter reserved (MD_GLA03 -> 3000).

### Note 428

ThingTemplate::isEquivalentTo accepts a shared final override.
`ea-ThingTemplate.cpp:1488`. A command button resolved before map.ini
names the master template while `findTemplate` returns the map's
override, so `isPossibleToMakeUnit` failed and MD_GLA05's AI never rebuilt
its Patriots (242 -> 300). Test: `template_override_equivalence.rs`.

### Note 453

A brownout an object's own power brings pauses none of its powers.
`Object::Object` calls `setTeam` (`ea-Object.cpp:321`) before it
makes any behavior module, and `Player::becomingTeamMember` adjusts
the player's power then (`friend_adjustPowerForPlayer`, unless the
object is under construction). When that consumption browns the
player out, `onPowerBrownOutChange` disables the new object
(`doPowerDisable`) while `m_behaviors` is still empty:
`pauseAllSpecialPowers` pauses nothing and no module's
`onDisabledEdge` runs. The `SpecialPowerModule` constructor then
starts with `m_pausedCount` 0, so the object is disabled but its
timer runs, and the power's return (`clearDisabled`,
`pauseCountdown(FALSE)` on a count of 0) leaves its ready frame
alone. The port makes its modules before this power change, so the
brownout paused the new object's own timer and the return added the
outage. Port-only `ObjectList::modules_unmade` names the object
during `new_object`'s power change; `pause_all_special_powers` and
`on_disabled_edge`'s module loop skip it. Evidence: a hook on the
rng build's `SpecialPowerModule::pauseCountdown` (0x6d1200;
`target/tmp/np16/mksp.sh`) on MD_CHI05_Intro logs no pause for the
three US particle cannons and, at 2764, three unpauses with count 0
(available 2467/6067/7867, paused-on 2317, from `clearDisabled`'s
call at 0x528d8e). MD_CHI05_Intro: first mismatch 6067 -> matches
through 10002. Test:
`special_power::a_brownout_a_new_object_brings_does_not_pause_its_own_powers`.

### Note 456

An object on no partition cell plays no FX.
FXList::doFXObj returns when getShroudedStatus is above
PARTIAL_CLEAR (FXList.cpp:820), and an object with no cells of
interest is SHROUDED for every player (PartitionManager.cpp:1647).
Its cells come only at the partition's next update. A rocket
buggy's GLARocketBuggyFullDebris dies the frame it is made, so
retail never plays its initial FX_RocketBuggyAirDeathGroundPart.
The port played it: 6 ground smoke particles plus 12
BuggyNewAirDeathSubExplosionSmoke, 120 extra DEATH_EXPLOSION
particles. `record_fx_obj` now drops that event
(`is_off_partition_cells`). Not ported: the query's
m_everSeenByPlayer side effect for the local player (the logic has
no local player and the object dies at once). Logic CRCs are
unaffected, since fx_events are client-only. Evidence: census at s2
15000, priority 7, retail 154, port 280 before and 154 after.

### Note 457

A radar extended again keeps RADAR_EXTENDING.
RadarUpdate::update returns early once m_extendComplete is set, so
a second extendRadar sets RADAR_EXTENDING and a done frame that
nothing clears; retail then has RADAR_EXTENDING and RADAR_UPGRADED
both set. This closes the edge case left open in note 455:
`radar_state_conditions` now adds RADAR_EXTENDING when
extend_done_frame is not 0 and the extension is complete. Test: a
new radar test for the re-extend.

### Note 461

A sphere sliced just past its edge touches a box.
`z_collideTest_Sphere_Nonsphere` takes the slice of a sphere at a
box's bottom (case 2a) or top (2b) with radius `sqrtf(r^2 - d^2)`.
When `az + r` rounds to the bottom, d exceeds r and the radius is
`fsqrt` of a negative, NaN. Retail compiles
`testRotatedPointsAgainstRect`'s `ptx_new <= major` and
`pty_new <= minor` as `fcomp; fnstsw; test ah,0x41; je skip`
(0x51a52f, 0x51a548): an unordered compare sets C0 and C3, so every
point counts as inside and the two collide, with a NaN location.
Case 2a's `az < b_bot` (`test ah,0x1; je`) and case 2b's
`az - r <= b_top` (`test ah,0x41; je`) pass an unordered compare
too; the function's other compares fail on one, as Rust's do. The
port names the two patterns `x87_lt_or_unordered` and
`x87_le_or_unordered`. Sinking debris 6531 in crafted
s7-tournamenta-2v2 (z 7.1249995, radius 1) missed box 14 (bottom
8.125) at 22298, so its physics did not wake at 22299 and the
sleepy update order differed. Test: `collide::tests::a_sphere_
sliced_past_its_edge_touches_a_box_as_retail_compares_nan`.

### Note 464

Power plant rods set the drawable's upgrade conditions.
`PowerPlantUpdate::extendRods` sets `POWER_PLANT_UPGRADING`,
`update` swaps it for `POWER_PLANT_UPGRADED`, and retracting clears
both (`PowerPlantUpdate.cpp:80-120`). The port did not keep these
drawable flags. An upgraded Emperor's `ModuleTag_ArtArmor01`
therefore fell back to its NONE state, which names no turret bone,
and turned its riders about the origin; retail's
`POWER_PLANT_UPGRADED` state uses NVEArmor with `Turret =
TURRET01`, so the rider turns about that bone. The port now sets
and clears both flags in `module_conditions` from
`extend_power_plant_rods` and `update_power_plant` (already saved
in snapshots). Checked against retail with the transform logger: y1
frames 23453-23456 (object 669060, gattling rider of the upgraded
Emperor 641583) match the TURRET01 pivot bit for bit; c4 frames
16200-16203 (object 74003, rider of the non-upgraded Emperor 34028)
match the origin pivot. sw13craft y1-flame-4v4 23454 -> match (all
30000 frames); sw18craft c4-destruction-quit-3v3 16202 -> match
(all 31013 frames). Test:
`overlord_turret_riders::an_upgraded_last_draw_module_turns_riders_about_its_own_turret_bone`.

### Note 497

A stealth detector searches the partition's cells.
`StealthDetectorUpdate::update` finds stealthed candidates with
`iterateObjectsInRange(self, range, FROM_CENTER_2D)`
(`reference/community-StealthDetectorUpdate.cpp:184-206`), which walks the
partition cells. `PartitionManager::registerObject` only attaches the data and
marks it dirty (`reference/ea-PartitionManager.cpp:2838-2865, 2236-2269`). The
object's cells are found in `PartitionManager::update`, which runs after the
objects update. So an object registered during a frame is invisible to a
detector due that frame. That covers a new object, or a hijacker that
`HijackerUpdate` puts back when its vehicle dies (`HijackerUpdate.cpp:110-111`).

Before this fix the port swept every registered object by slot and measured the
distance directly. In ShockWave crafted e3 (fortress avalanche, observer, 4v3),
a GLA Stinger Soldier (a detector in ShockWave) found a `Slth_GLAInfantryHijacker`
at 25439, in the frame its hijacked vehicle died. The reveal's
`OrderIdleEnemiesToAttackMeUponReveal` woke the idle Stinger, and its next mood
check drew an extra random offset (`AIUpdate.cpp:4630`) at 25441.

Retail hooks (wakeUpAndAttemptToTarget at 0x5adba0, markAsDetected at 0x6b4e80,
setWakeupIfInRange at 0x6b4de0) confirmed that retail neither detects nor wakes
there. The detector now uses `partition::objects_in_range` (`Center2d`), which
also gives retail's `ITER_FASTEST` order. Test:
`crates/logic/tests/combat/stealth_detector_cells.rs`.

Effect: e3's first mismatch moved from 25442 to 34743 (of 40471). The other
seven sw20craft replays still match to their ends.

### Note 516

An object's stealth is its last StealthUpdate module (Object::getStealth).
Patch: forkNP23.patch (148f487d).

- The Object constructor assigns `m_stealth` for every behavior module with a stealth
  interface, in module order; only a `DuplicateStealthUpdates!` debug assert objects to
  a second, so in retail the last wins. GC_Slth_GLAInfantryRebel and
  GC_Slth_GLAInfantryStingerSoldier carry two (ModuleTag_07 and ModuleTag_20). No
  ShockWave object has two.
- Each module sets or clears `DETECTED` from its own detection expiry; the port's
  detector marked the first module and the second cleared it the same frame (retail
  status 0x870000, port 0x850000), so a retaliating Red Guard's return-to-guard scan
  missed the rebel. `stealth::stealth_of` and `stealth::stealth_module` take the last
  module; all `getStealth` stand-ins use them.
- MD_CHI05_Intro Hard (11103) and Easy (10975) now match. Stock Hard and Easy are 45/45
  and ShockWave Hard and Easy 7/7 to each mission's end or frame 30000 (was 3000).
- Test: `stealth_last_module_detected.rs`.
