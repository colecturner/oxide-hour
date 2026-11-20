# Containers, garrisons and riders

Open, garrison, transport, tunnel, parachute, helix, heal and rider-change
containers.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 70

`OpenContain::addToContain` takes a rider out of the world and calls
`onContaining` before `rider->onContainedBy` (`ea-OpenContain.cpp`
340-365). `TunnelContain::onContaining` disables the rider as held and
calls its `handlePartitionCellMaintenance` while the rider still counts
as outdoors (`ea-TunnelContain.cpp` 195-213), so a fresh look is made;
`onContainedBy` then queues that look's undo along with the old one. In
`18-13-02` tunnel defender 351 enters tunnel 300 at frame 2501, and the
partition then matches the oracle's 88 row checksums on every frame; the
replay matches its recorded CRCs through frame 2900.

### Note 95

Contained mass also counts for a rider keeping its container's
velocity on exit (`TransportContain`) and an OCL transport's starting
force; `processCollision` does not tell busy infantry
(`AIUpdateInterface::isBusy`) to move out of a vehicle's way
(`reference/ea-AIUpdate.cpp:1486`, patch 1.01).

### Note 98

`OpenContain::addOrRemoveObjFromWorld` makes an entering rider leave
its AI group (`OpenContain.cpp:253-254`). A group left empty is
destroyed, which removes it from `TheAI`'s CRC. A Hard AI team's rebel
stayed in its one-member group 2698 after entering a container at
15-07-24 frame 5083. Its first recorded mismatch moves from 5100 to
5300, and the full CRC matches every frame through 5120.

### Note 109

`GarrisonContain`, `HelixContain` and `SlavedUpdate` change the
GARRISONED and DRONE_SPOTTING bits through
`Object::setWeaponBonusCondition` and `clearWeaponBonusCondition`, so a
changed bit restarts a reloading or between-shots weapon's delay at
once (`Weapon::onWeaponBonusChange`). In `366648` a Redguard leaving a
garrison at frame 3884 restarts its machine gun's delay there. The CRC
dump's `%g` rounds an exact tie away from zero, as the retail CRT does
(`1945.625` prints `1945.63`).

### Note 111

`HelixContain::addToContain` takes the first portable structure itself
(`ea-HelixContain.cpp` 268-283): it records the structure and makes the
Helix its container, and nothing else, so `OpenContain::addToContain`
and `onContaining` never run for it. The gattling cannon is not held,
takes no slots and has no GARRISONED weapon bonus. In `366648` the
port gave Helix 330's cannon the bonus at frame 3904.

### Note 120

`OpenContain::orderAllPassengersToExit` tells each rider to
`aiExit` the container being emptied, so evacuating one tunnel of a
network brings everyone in the network out of that tunnel, not out
of the tunnel each rider went in by. 05-01-50's tunnel defender 558
came out of the wrong tunnel at frame 5238; the replay now matches
its recorded CRCs through frame 5800.

### Note 140

`GarrisonContain::redeployOccupants` runs as a rider enters
(`OpenContain::addToContain`) and whenever `monitorConditionChanges`
sees a new model condition. It marks the station points unloaded, so
they reload from the current art. A firebase first loads its stations
while it is awaiting construction, from a model with no `STATION`
bones; only the redeploy at completion gives it stations. In replay
18-13-02, missile defender 453 enters firebase 333 at frame 4914 and
moves to a station at 4915.

### Note 142

`OpenContain::putObjAtNextFirePoint` gives a rider the fire point's
whole transform only when its container does not enclose it: an
overlord's first rider or a helix's portable structure. Every other
container (`TransportContain` included) inherits
`OpenContain::isEnclosingContainerFor`, always true, and moves its
riders to the point's position. A Listening Outpost's first payload
rider keeps its own orientation (replay 12-11-35, frame 5794).

### Note 148

`GarrisonContain::removeAllContained` first validates its rally
point when it holds anyone: a valid point must still be free where
it is, else one is sought between the bounding circle and 1.8 times
it (`FPF_IGNORE_ALLY_OR_NEUTRAL_UNITS`, ignoring the garrison). Each
`findPositionAround` draws a random start angle; nothing walks to the
point. In replay Kana a skirmish AI sells the garrisoned bunker it
receives at frame 5930 and draws that angle.

### Note 157

`GarrisonContain::addValidObjectsToGarrisonPoints` and `trackTargets`
fall back to `getCurrentVictimPos` when a rider has no current victim.
That is the AI machine's goal position while the rider is attacking
with no victim recorded. An object attack started from idle records
its victim only in its first `AIAttackState::update`, so until then
the garrison places the rider at the point nearest the position that
`setGoalObject` took, with no target ID (12-11-35, frame 5805, seen
with a garrison-point log hooked into the or16 oracle). Position
attacks take this path too. `calcDistSqr` sums the z and y squares
first and the x square last, in every compiled copy.

### Note 163

`OpenContain::removeFromContain` returns at once when the rider is
not contained by this container (`ea-OpenContain.cpp:393-411`).
`GarrisonContain::exitObjectViaDoor` calls it first
(`ea-GarrisonContain.cpp:1503`), so a stale exit order for a rider
that is already outside skips `onRemoving`. The rider is not put back
on the building, is not registered or looked from there again, and
keeps its hold, weapon bonus and the building's team. The rest of the
exit still runs. `MSG_EXIT` reaches `aiExit` even for a rider that is
no longer inside (`ea-GameLogicDispatch.cpp:1002-1028`). In 18-13-02,
player 3 ordered rebel 408 out of CivilianBunker01 243 at frame 6612
and again at 6623, after it had left. The port ran the removal again
and looked from the bunker, adding one looker for players 2-4 on a
disc of radius 8 cells around cell (46,51). Retail's partition shroud
rows 43-59 at frame 6624 match the port with that disc taken away.
The replay's first recorded mismatch moves from 6700 to 7300.

### Note 168

`OpenContain::onCollide` contains a colliding object only when its
`getEnterTarget` is this container. `AIUpdateInterface::getEnterTarget`
(`ea-AIUpdate.cpp:4292-4302`) returns the state machine's goal object
in `AI_ENTER`, in `AI_GUARD_TUNNEL_NETWORK` and in `AI_GET_REPAIRED`,
not only in `AI_ENTER`. A tunnel-network guard's return stage is an
`AIEnterState` that sets the outer machine's goal to the tunnel, so a
returning guard goes in as soon as it touches the tunnel. It does not
wait for the enter state to reach the door. The port accepted only
the enter state. In 00-03-45, Scorpion 1183 was returning to
GLATunnelNetwork 466. Retail contained it on collision at the end of
frame 9220. At 9221 its return succeeded, and the idle stage's
`onEnter` drew its scan delay (`AITNGuard.cpp:676-685`). The port was
still driving to the door, so it made no draw, and every later draw
shifted by one. The port has no `AI_GET_REPAIRED` state. The
replay's first recorded mismatch moves from 9300 to 9400.

### Note 213

`OpenContain::update` forgets who entered, then compares the
drawable's model condition with the one it last saw
(`monitorConditionChanges`) and only then counts its door down
(`reference/ea-OpenContain.cpp:200-218`). `exitObjectViaDoor` sets
`DOOR_1_OPENING` and the countdown to `DoorOpenTime`
(`reference/ea-OpenContain.cpp:939-955`). With a one-frame door, the
next update sees `DOOR_1_OPENING`, redeploys the riders still inside
to the fire points again (`redeployOccupants`, last in first), and
closes the door; the update after sees `DOOR_1_CLOSING` and redeploys
once more. The port's `TransportContain::update` counted the door down
before the comparison, so it saw `DOOR_1_CLOSING` before and after a
second exit and never redeployed. In 00-31-22 a Troop Crawler let a
second Mini-Gunner, 3777, out at frame 14421. Retail moved each of the
six still inside to the next fire point: from the CRC frame 14422
transform hashes, 3775 took 3777's old position and 3770-3774 each
took the next rider's. The port left them in place. The comparison
now comes before the door. 00-31-22's first recorded mismatch moves
from 14500 to 15500 and 00-03-45's from 12500 to 13100; the other
replays are unchanged.

### Note 224

`OpenContain::containReactToTransformChange` is
`redeployOccupants`, and `GarrisonContain` overrides that: it forgets
its station points (`m_stationGarrisonPointsInitialized = FALSE`) and
matches every rider again, so the stations are dealt out afresh in
the contain list's order (`reference/ea-GarrisonContain.cpp:785-827,
1007-1068`). `Object::reactToTransformChange` calls it when the
object moves or turns more than a hundredth, and
`Object::reactToTurretChange` when a turret's angle changes
(`reference/ea-Object.cpp:1742-1786`). The port only redeployed a
garrison as a rider entered and as its model condition changed, on
the reasoning that the stations reload unchanged and each rider takes
back its own. That fails once a rider has left: its station stays
vacant until the next redeploy, which moves every later rider up. In
00-41-30 the first of three Pathfinders left Fire Base 2971 at frame
16098; when the base's turret next turned, at 16103, retail moved
Pathfinder 2969 from the second station to the first and 3030 from
the third to the second (transforms from the rng build's logging
patch). A garrison's redeploy now runs on both calls. 00-41-30's
first recorded mismatch moves from 16200 to 17000.

### Note 241

A rider that chases in place (`PORTABLE_STRUCTURE` and `CAN_ATTACK`)
has a `ContinueState` for `CHASE_TARGET` whose one condition is
`inWeaponRangeObject`, the negation of `outOfWeaponRangeObject`,
which tests only a goal object
(`reference/ea-AIStates.cpp:1103-1162`, 340-350). Attacking a
position, the condition therefore holds: a rider out of range goes
from aim to the chase and straight back until
`friend_checkForTransitions` reaches its depth limit of 20 and the
attack fails, the same frame. The port left the rider waiting in
aim. In 05-01-50 at frame 19539 a Spectre gunship found no target
and told its gattling to strafe a position beyond its range; retail
logged nine `outOfWeaponRangeObject` checks and the gattling went
idle at once, drawing its idle delay that frame. 05-01-50's first
recorded mismatch moves from 19600 to 19700.

### Note 246

`Object::onContainedBy` masks a rider only when its container
`isEnclosingContainerFor` it, and clears `OBJECT_STATUS_MASKED`
otherwise; `GarrisonContain` answers with its module's
`IsEnclosingContainer` (`GarrisonContain.h:120`). The port's
`add_to_garrison` always masked the rider, so an `AmericaFireBase`
(`IsEnclosingContainer = No`) hid its Pathfinder from
`findClosestEnemy`. In 00-41-30 at frame 22847, hunting Tunnel Defender
5795 scored Patriot 3837 (priority 29, distance modifier 4) and
Pathfinder 4388 in FireBase 2971 (30, modifier 5) equal, and the tie
went to the higher priority, 4388; the port chose 3837 and its attack
path searched toward the wrong goal cell. 00-41-30's first recorded
mismatch moves from 22900 to 26200.

### Note 251

`ParachuteContain::update` starts with `OpenContain::update`, whose
`monitorConditionChanges` redeploys the rider when the chute's model
condition changes, and the retail-compatible `OpenContain::addToContain`
redeploys once before `onContaining`. With no `FIREPOINT` bones that
puts the rider at the chute's position, and `positionRider` then
computes its attach offset from there, so the float32 differences
round differently (an offset z of 11.9999924, not 12). The port did
neither; `ParachuteContain::isEnclosingContainerFor` is also false. In
18-13-02, crate 5782 (rider of chute 5783) ended frame 19199 one ulp
low in z. 18-13-02's first recorded mismatch moves from 19200 to 19900.

### Note 257

`OpenContain::removeFromContainViaIterator` erases the rider from the
contain list before `ParachuteContain::onRemoving`, so its
`positionRider` finds the chute empty, skips `updateOffsetsFromBones`
and places the released rider with the offset of the chute's last
update. The port recomputed it from the rider's current transform. In
15-07-24, SupplyDropZoneCrate 5269 landed 1 ulp off in x at 17714.
15-07-24's first recorded mismatch moves from 17800 to 17900.

### Note 275

`ParachuteContain` sets its rider's and its own `FREEFALL` and
`PARACHUTING` model conditions (`ea-ParachuteContain.cpp:318-322, 355,
464, 491`): `onContaining` calls the rider's
`clearAndSetModelConditionState(PARACHUTING, FREEFALL)` before
`positionRider`, `update` keeps an unopened chute's rider in `FREEFALL`
and on opening moves the chute and the rider to `PARACHUTING`, and
`onRemoving` clears both from the rider after placing him. These are
logic-visible: `updateBonePositions` reads the rider's `PARA_MAN` bone
from the pristine bones of his current condition state, and
`positionRider` places him at the chute plus the attach offset those
bones give. The port treated the conditions as the client's, so it
took the bone from the rider's normal art. In `!Golden Replay #1`, a
paradrop at 44778 creates AmericaParachutes 12190-12196 at x 0, off the
map, each with an AmericaInfantryRanger (12189-12195). Retail's
freefall bone kept each Ranger off the map (`m_privateStatus` 8); the
port's normal-art bone put him at x 1.37, inside the map, and his
transform CRC differed (9ACD74C4 against 414A78D4). With the fix the
rng window bgold-rng44700 matches every draw and per-frame CRC through
44804. Golden's first recorded mismatch moves from 44800 (recorded
44837) to 49300 (recorded 49328).

### Note 302

forkAS5: PartitionFilterRejectBuildings sees a garrison's apparent
controller in mood and guard scans.
`PartitionFilterRejectBuildings::allow` takes the structure's player
from `contain->getApparentControllingPlayer(myPlayer)` before falling
back to `getControllingPlayer()`
(`reference/community-PartitionManager.cpp:5017-5027`). A neutral
building held only by undetected `STEALTH_GARRISON` riders appears to
non-allies as its original (civilian) team, so it is not an enemy's
building and is rejected. The port had three copies of this filter.
`ai::rejects_building` (used by `EnemyNearUpdate` and hunt) already
used the apparent controller. The mood scan's `allow_building`
(`ai/mood.rs`) and the retaliating guard's `retaliate_allow_building`
(`ai/guard.rs`) used the building's current controller, with a stale
comment that no garrison is occupied. Both now call
`ai::rejects_building`. That function is the faithful one: it also
checks the team-relation override in `Player::getRelationship`.
Evidence, Golden frame 56545: Tank hunter 17952 (player 6, human) went
idle at 56542 and ran its idle mood scan at 56545 (qualifiers 0x37). In
the port the scan acquired TallTower02 (68). The tower was civilian
until Pathfinder 19217 (player 2, STEALTH_GARRISON, undetected) entered
it at 56457. The acquire reset the launcher's `m_maxShotCount` to
NO_MAX_SHOTS_LIMIT: 2147483647 in the port against retail's 2147483646.
Two rng-build oracle hooks (`scratchpad/AS/mkmoodres.sh`, `mkfilt.sh`):
Retail's `findClosestEnemy` returned null for 17952 at 56545. For
object 68, the partition filter loop passed LiveMapEnemies (vtable
0x951978) and then stopped at vtable 0x951B44. That vtable is the
RejectBuildings filter (it is set by the constructor 0x521c30 that
findClosestEnemy calls). Test:
`crates/logic/tests/combat/disguised_targets.rs`
`a_neutral_building_hiding_a_stealth_garrison_is_not_acquired`. Setup:
a computer hunter's idle scan; a neutral bunker that its human enemy's
rider entered through `AIEnterState`. With a STEALTH_GARRISON rider,
the bunker is not acquired. Without the fix the scan acquires it. With
an ordinary rider, the bunker is acquired. Mismatches: Golden: old
56600 (recorded 56631), new **57500** (recorded 57534). 366648 and
00-03-45 still complete (13501 and 20866 frames). Not changed: The
port's `apparent_controlling_player` evaluates the hide condition live.
Retail latches it in `m_hideGarrisonedStateFromNonallies` whenever it
recalculates. A recalculation happens: when a rider is contained or
removed; when `StealthUpdate` sees the first rider's detection change.
The two only differ if DETECTED changes without that update (for
example the `m_stealthAllowedFrame` early return). That case was not
needed here and has no test, so I left it out.

### Note 306

Parachute container entry: ContainModule arms for ParachuteContain
(`is_valid_for_entering`, `contain_max`, `add_entering`). These route
to the existing `parachute::is_valid_container_for` and
`add_to_contain`. Test: `parachute.rs`
`an_empty_chute_can_be_entered_and_an_occupied_one_cannot`.
MobNexusContain is not ported. No retail INI object uses it
(AngryMobNexus spawns through SpawnBehavior), so players cannot reach
it.

### Note 309

d5 12122 (tunnel guard 751): ported `m_crateCreated`. CreateCrateDie
tells a killer whose controlling player is a computer of the crate it
made (CreateCrateDie.cpp:110-121). `checkForCrateToPickup` clears it
before looking the crate up (AIUpdate.cpp:900-918). It is called where
retail calls it: the idle, attack-move, attack-follow, hunt and
attack-squad updates, and the guard/TN-guard crate states. The guard
and TN-guard idle scans enter their GET_CRATE state when told of a
crate (AIGuard.cpp:730-734, AITNGuard.cpp:700-704). That state goes
straight back to returning, so idle is re-entered and its scan time is
drawn again (the extra draw at 12122). Tests:
tunnel_guard_attack_range.rs
`a_kill_tells_a_computer_killer_of_its_crate`
`a_tunnel_guard_told_of_a_crate_goes_through_its_crate_state` (fails
without the fix)

### Note 325

**`OpenContain`/`TunnelContain::harmAndForceExitAllContained` (a bunker
buster) hands one DamageInfo to every rider** (retail 0x65d7f3 /
0x6666e2), so a Highlander rider's bound carries to the riders after
it. The harm now goes through the shared info (death.rs). Test:
bunker_buster_die.rs
`a_highlander_rider_binds_the_busters_damage_for_the_riders_after_it`.

### Note 330

A PassengersFireUpgrade lets a container's passengers fire.
`PassengersFireUpgrade::upgradeImplementation` calls the contain's
`setPassengerAllowedToFire(TRUE)`
(`reference/community-OpenContain.h:163`). That overrides
`m_passengerAllowedToFire`, which `OpenContain`'s constructor copies
from `PassengersAllowedToFire` (`community-OpenContain.cpp:145`). The
port never ported this upgrade, so `is_passenger_allowed_to_fire` only
read the template flag. In Golden, the Infantry General's Helix
(`Infa_ChinaVehicleHelix`, set to `PassengersAllowedToFire = No`) has
`Upgrade_Infa_ChinaHelixBattleBunker`. At 94273 player 7's
MSG_DO_ATTACK_OBJECT sends Helix 39787 against FakeGLABarracks 31203.
In retail, the Chinook passenger loop orders its 8 infantry to attack.
Their attacks enter idle, which costs 8 AIStates.cpp:1333 draws
(another 8 come at 94276). In the port, the riders stayed quiet.
Change `TransportContain` gets a new runtime flag,
`passengers_allowed_to_fire_set`. `TransportContain` is the state for
transport, overlord and Helix containers, and for a garrison's
`OpenContain` part. `upgrade_implementation` handles
`PassengersFireUpgrade` by setting the flag
(`contain::set_passenger_allowed_to_fire`).
`is_passenger_allowed_to_fire` accepts the template flag or the runtime
flag. Test: `chinook_passenger_attack.rs` has two new tests on a
`PassengersAllowedToFire = No` transport with a
`PassengersFireUpgrade`:
**`a_passengers_fire_upgrade_lets_the_riders_join_the_attack`:** fails
without the fix.
**`without_its_upgrade_the_bunker_transport_keeps_its_riders_quiet`:**
the control case. `object.rs` has two struct literals that now name the
new field. Results: **Golden:** first mismatch moves from 94300
(recorded 94326) to 96700 (recorded 96732). The 94200-94304 window
matches retail in both draws and transforms. **Other replays:** 366648
matches through all 134 CRC checks and 00-03-45 through all 208.
**Checks:** fmt, workspace Clippy (`-D warnings`) and the release logic
suite pass. The patch (`git diff HEAD~1 HEAD`) touches only the contain module (contain/),
upgrade.rs and the two test files. It does not depend on AS6 and
applies cleanly to origin/main b87ce59. The Golden numbers above were
measured with AS6 included.

### Note 333

A transport's exit on a bridge measures its height from the object's
layer. `TransportContain::onRemoving` and `DelayExitInAir` decide
whether the transport is in the air with `isAboveTerrain`, which uses
`Object::calculateHeightAboveTerrain`, measured from the object's layer
(reference/ea-Object.cpp:2775-2781). The port used the raw height above
the ground, so Red Guard riders leaving troop crawler 559 on a bridge
(g6-airforce-6ffa) got ALLOW_TO_FALL where retail's physics flags
stayed 0x29. `contain/remove.rs` `remove_from_contain_via_iterator` and
`is_exit_busy` now call `crate::ai::height_above_terrain`. Test:
contain/garrison_exit.rs `a_transport_on_a_bridge_is_not_in_the_air`. g6's
first divergence moves from 6211 to 27590 with the next fix.

### Note 337

A garrison caches each damage condition's fire points from that
condition's art. `GarrisonContain::loadGarrisonPoints` caches the
`FIREPOINT` bones for all three damage conditions at once
(`reference/community-GarrisonContain.cpp:1307-1400`). It does this
with three cumulative `clearAndSetModelConditionFlags` calls on the
drawable, and restores the flags only at the end: **Pristine:** clear
`REALLY_DAMAGED`, `RUBBLE`, `SPECIAL_DAMAGED` and `DAMAGED`; set
`GARRISONED`. **Damaged:** clear `REALLY_DAMAGED`, `RUBBLE` and
`SPECIAL_DAMAGED`; set `DAMAGED`. `GARRISONED` stays set from the
previous switch. **Really damaged:** clear `RUBBLE`, `SPECIAL_DAMAGED`
and `DAMAGED`; set `REALLY_DAMAGED`. `loadStationGarrisonPoints`
(`:1983`) makes the pristine switch alone. The port wrote its switches
into `module_conditions`. `art::model_condition` then ORs in the body's
own damage condition, so the switches could never clear it. A building
whose points loaded while it was damaged got its damaged art's points
for every condition, pristine included. In Golden: Tunnel defender
49611 sits in an enclosing garrison, TallTower02 69, and force-attacks
ground at (3283.76, 2637.37, 40). The tower is being repaired. Its
health reaches 350.004/500 at 103013, which is above
`UnitDamagedThreshold` 0.7, so its damage state goes from damaged to
pristine. **Retail:** a hook on `removeObjectFromGarrisonPoint`
(0x661970) shows the next aim entry at 103013 releasing point 12 and
taking pristine point 0. The tower's center is (3180, 2550, 24.375).
From the center, a hook on `outOfWeaponRangePosition` shows the terrain
line of sight fails: `isClearGoalFiringLineOfSightTerrain` returns 0
and the view is blocked. The attack therefore ends and the defender
goes idle, which is an extra AIStates:1333 draw.
`removeInvalidObjectsFromGarrisonPoints` then releases point 0.
**Port:** all three point sets were the damaged art's. The defender
stayed on point 12, with the view clear, and kept attacking.
Change: `art::pristine_bone_transforms_for_condition` looks up bones under an
explicit condition. `pristine_bone_transforms` is now that function
called with `model_condition`. `load_garrison_points` applies retail's
three cumulative switches to the drawable's current condition.
`load_station_garrison_points` applies the pristine switch.
Test: `crates/logic/tests/contain/garrison_damage_fire_points.rs`: An enclosing
bunker starts damaged (90/200 health). Its `GARRISONED` and `DAMAGED
GARRISONED` arts have different fire points, and its ungarrisoned arts
have others again. After a GI enters, the cached pristine points must
be the `GARRISONED` art's and the damaged points the `DAMAGED
GARRISONED` art's. Without the fix, pristine point 0 is (100, 130, 5),
the damaged art's point, instead of (130, 100, 0).
Results: **Golden:** first mismatch moves from 103100 (recorded 103165) to
127800 (recorded 127817). The 103000-103105 window now matches retail
in draws and per-object CRCs. **Other replays:** 366648 matches through
all 134 CRC checks and 00-03-45 through all 208. **Checks:** fmt, logic
Clippy (`-D warnings`) and the release logic suite pass. The patch is
`git diff HEAD~1 HEAD` on top of 7dc114a + AS8. Measurements were taken
on that base. It merges cleanly onto origin/main e340906c, where AS8
landed as 8f95ed11.

### Note 346

`RiderChangeContain::onRemoving` destroys the rider and returns when
the bike is effectively dead, before it would extend
`TransportContain::onRemoving`, and extends it only once the bike's
payload has been created (reference/ea-RiderChangeContain.cpp:269-283).
The port ran the transport part first, so a dead bike's rider was
scattered to a nearby position, drawing random numbers, before it was
destroyed. In ShockWave oracle replay s2-salvage-vs-special a GLA
terrorist bike (`RiderChangeContain`) died at 10869 with its
grenadier rider; the draws put the port off from 10870. The
transport part of `remove_from_contain_via_iterator` (contain/remove.rs) now
runs only when retail's would.

### Note 353

A `HealContain` redeploys its riders as `OpenContain` does. Its
update starts with `OpenContain::update`, whose
`monitorConditionChanges` redeploys the riders when the pad's model
condition has changed since it last looked
(reference/ea-OpenContain.cpp:200-218). `addToContain` also redeploys
them all as one enters. `redeployOccupants` puts each rider, the last
in first, at the next FIREPOINT bone, or at the pad's position when
the art has none (`putObjAtNextFirePoint`). The port only put an
entering rider at the pad's center and never moved a rider again.
ShockWave's barracks are HealContains: in sw7craft s5-air-vs-nuke
Ranger 146493 walked on after entering barracks 1162 at 18674, and
retail put it back at the barracks' position at 18693 when the
barracks' condition changed (retail transform log, XF hook).
`update_heal` now checks the condition before the door,
`redeploy_occupants` handles a HealContain through
`put_at_fire_points`, and `add_to_heal` redeploys every rider. The
heal state keeps `m_conditionState`, which its save carries instead
of the derived condition. s5-air-vs-nuke's first divergence moves
from 18693 to a full match (20000 frames). Test:
`a_heal_pads_changed_condition_puts_its_riders_back_at_its_position`
(heal_contain.rs).

### Note 354

Moving a heal container also redeploys its riders:
`Object::reactToTransformChange` calls
`containReactToTransformChange` (reference/ea-Object.cpp:1778-1786),
which HealContain inherits from OpenContain as `redeployOccupants`
(ea-OpenContain.cpp:192-196). A moved pad's riders go to its new
position when its art has no fire points; a team change moves nobody
(heal_pad_capture_ejection.rs).

### Note 366

An object without a contain module has no riders, and finding them takes no scan.
`Object::getContain()` is null without a contain module, so
`AI::findClosestEnemy`'s priority loop and the other callers skip such
an object. The port's `rider_list` fell through to a scan of every
object slot for each member it was asked about. The object list never
frees a slot, so by frame 20000 of the sw12craft x2 craft (3v3 hard AI,
Twilight Flame) that scan dominated: 76% of stack samples were in
hunt::update -> find_closest_enemy -> rider_list, and the sim fell from
about 16 fps to about 0.7 fps. The supervisor saw this as a hang. There
is no CRC change: the scan found nothing for these objects. Test
`command_button_hunt::a_priority_hunt_finds_no_riders_in_an_object_that_cannot_contain`
links a stray rider to a non-container. The hunt must still pick the
priority target. (c514d83c)

### Note 367

Rider lookups use the rider index, and a snapshot load keeps it in step.
`destroy_object`'s rider walk (`OpenContain::onDelete`),
`contained_by_riders` (and through it `rider_list`'s open-contain
fallback) and the stealth detector's garrison checks scanned every
slot ever made. They now read `ObjectList::riders_of`. That is the
existing `RiderIndex`, a superset of each container's riders in
ascending slot order, so the same riders come back in the same order.
The Chinook's `hasObjectsWantingToEnterOrExit` walks the registered
objects, since a deleted slot has no modules. With these, the x2 craft
reached frame 20000 in about 12 minutes. The old build was on frame
25000 after more than half an hour, with 14 of 40 samples in the
destroy scan.
The index only learned riders through `set_contained_by`, and
`ObjectsSnapshot::load_post_process` assigned `contained_by` directly.
After a load into a fresh list, riders were missing from the index,
which the physics rider walk already relied on. The load now uses
`set_contained_by`. `game_logic_xfer` clears the index while
scrambling, and `check_loaded` asserts that every loaded rider is
listed by its container. Without the fix, the campaign reload fails
with "object 822 rides slot 733, which does not list it". Logic tests
that placed riders by hand now use `set_contained_by`. No CRC change
on sw-all, the 1.04 corpus or stock crafted (see below). (59a136f1)

### Note 370

An Overlord's rider is asked about enclosure after it leaves the list.
`OpenContain::removeFromContainViaIterator` erases the rider from
`m_containList` first and only then asks `isEnclosingContainerFor`
(`reference/ea-OpenContain.cpp:643-662`). `OverlordContain`
encloses every rider but the list's front
(`reference/ea-OverlordContain.cpp:494-504`), so a rider that has
just become first is still enclosed and comes back into the
partition and pathfind map. The port asked before the erase. When a
dying Overlord with an unenclosed addon first and a second rider
let them go (`OpenContain::onDie` -> `removeAllContained`), the
addon left first and the second rider, then at the front, was taken
for an addon and left out of the partition. In sw12craft
x5-oasis-2v2 a ShockWave Paladin (134154) carrying a pilot (168431)
dies in 18891. The pilot burns to death and its slow death makes
FlamingInfantry 171526 on the same spot. In retail the destroyed
pilot is still in the partition at the contact pass.
`processCollision(171526, 168431)` finds both at rest and less than
half a cell apart, and the idle FlamingInfantry gets
`aiMoveToPosition(adjustToPossibleDestination(pos), CMD_FROM_AI)`,
which queues its path in 18891. An oracle `queueForPath` caller
hook confirmed this: return chain 0x5a9bd4 is processCollision's
self branch, then 0x54bef0 aiMoveToPosition, then
AIMoveToState::onEnter, then requestPath. Without the pilot in the
partition, the port's FlamingInfantry stayed idle, and in 18892
WanderAIUpdate started it wandering and drew two randoms. The port
now asks after the erase, in both removal paths (the transport one
and RiderChangeContain's removeAllContained). Test:
`w56_overlord_bunker::an_overlords_second_rider_returns_to_the_partition_when_it_dies`.

### Note 375

A tunnel guard shooting its aggressor never refreshes the nemesis.
`AITNGuardAttackAggressorState::update` (`AITNGuard.cpp:840-851`)
is meant to keep the tunnel system's nemesis fresh while the guard
fires: it calls `TunnelTracker::updateNemesis` when
`m_attackState->getMachine()->getCurrentStateID() ==
AttackStateMachine::FIRE_WEAPON`. `m_attackState` is an
`AIAttackState` built on the guard's own machine, so `getMachine()`
is the tunnel-guard machine, whose current state there is
`AI_TN_GUARD_ATTACK_AGGRESSOR` (5005), never `FIRE_WEAPON` (3). The
test is always false. Only `onEnter` stamps the nemesis, and
`getCurNemesis` drops it `4*LOGICFRAMES_PER_SECOND` after that
stamp, however long the guard keeps shooting. The port checked the
attack machine's own stage and refreshed the stamp on every fire
frame. In crafted k3-whiteout-garrison-3v3, the Stealth general's
tunnel defender 665 gave up its chase at 26008. In the port its
return to the tunnel then found a nemesis stamped at 26007, failed
to the inner state and re-attacked (the attack's `onEnter` reset
`m_maxShotCount`). In retail the nemesis had lapsed, so it walked
home. First mismatch: before 26010 (object 665), after none (all
39724 frames match). The port no longer refreshes the nemesis in
that state. Regression test:
`tunnel_guard_attack_range::a_tunnel_guard_shooting_its_aggressor_does_not_refresh_the_nemesis`.

### Note 378

A scuttled combat bike turns every new rider away.
`RiderChangeContain::isValidContainerFor`
(`RiderChangeContain.cpp:161-184`) skips the capacity check, since
a new rider puts out the old one, but returns FALSE once
`m_scuttledOnFrame` is set ("Scuttled... too late!").
`RiderChangeContain::onRemoving` sets that frame when a rider
leaves without being replaced. The port took any listed rider kind
regardless, so a unit walking to take over a bike kept walking
after the bike's rider was evacuated. In crafted batch 8
m2-long-armored-3v3, worker 620 was heading for combat bike 796
when the bot evacuated its terrorist at 7200; retail's worker
failed its enter and went idle at 7201. The port's scuttle frame
lives in the bike's exit-busy field (`frame_exit_not_busy`), which
the check now reads. First mismatch: 7202 -> none (all 12843 frames
match). Test `kill_pilot::a_scuttled_bike_takes_no_new_rider`.

### Note 381

A transport rider's position aim asks its container for range.
`AIAttackAimAtTargetState::onEnter`
(`reference/community-AIStates.cpp:4953-4987`) asks an enclosing
container (`isEnclosingContainerFor`) for a contained attacker's
range through `attemptBestFirePointPosition`, both for an object
victim and for a position. Only `GarrisonContain` overrides that
call; the base `OpenContain` answers FALSE, so a contact weapon
inside a transport, a bike (`RiderChangeContain`) or a tunnel is
never "in range" there and keeps aiming instead of passing to the
fire state. The port already did this for an object victim but, for
a position, asked the weapon's own range for every container other
than an enclosing garrison. Both aims now share one answer
(`rider_fire_point`, `crates/logic/src/ai/attack.rs`): an enclosing
garrison's fire point; the weapon for a non-enclosing garrison, a
parachute, an overlord's first rider and a helix's portable
structure; no otherwise.
ShockWave case: the GLA Toxin terrorist carries a
`FundamentalistDummy1` whose `OCLUpdate` (`OCL_CreateRealFortress`,
an `Attack` nugget) attacks its own position with
`FieldGunDummyDeleteWeapon` (AttackRange 1, PreAttackDelay 5000,
LeechRangeWeapon). While held in a Technical, the dummy's timer
counted up as disabled; when the Technical died (frame 9630) it was
let go and the OCL fired at 9631 (both sides draw OCLUpdate.cpp:253
there). The oracle kept aiming; the port began the pre-attack and
the leech range.
Crafted sw14 z2 (ChinaNuke bot vs GLAToxin, Barren Badlands [SHW],
seed 14102): first mismatch 9632 -> none (match to its end, 21483
frames). z3 (AmericaSuperWeapon + ChinaInfantry vs GLAStealth +
ChinaTank, Golden Oasis): 13901 -> 15582. Test:
`attack_position.rs`
`a_transport_riders_contact_attack_on_a_position_keeps_aiming`.

### Note 382

A sneak attack start that dies subdued makes a subdued tunnel.
`CreateObjectDie::onDie` with `TransferPreviousHealth`
(`CreateObjectDie.cpp:107-133`) first passes the old body's current
subdual damage to the new body as `DAMAGE_SUBDUAL_UNRESISTABLE`
from no source, and only then the lost health as
`DAMAGE_UNRESISTABLE` from the last damage source. The port
transferred only the health. In crafted batch 8
m7-long-destruction-ffa8, GLA sneak attack start 65087 died at
61654 with 1200 subdual damage (its cap, over 1000 health), so
retail's tunnel 65871 was born `DISABLED_SUBDUED`: its AI's sleepy
update was skipped and woken each next frame with no work (retail
UPD hook on vtable 0x955700, no `getNextMoodTarget` call in
61640-61662). The port's tunnel ran its idle mood scan at 61657,
acquired object 568 and entered Attack, logging an extra
`outOfWeaponRangeObject()`. First mismatch: 61658 -> none (all
68722 frames match). Test
`create_object_die_transfer::a_subdued_start_makes_a_subdued_tunnel`.

### Note 400

A container drops a dead wanter in its own update (matches the
original, OpenContain.cpp `pruneDeadWanters`).
`OpenContain::update` erases from `m_objectEnterExitInfo` any
wanter that is gone or effectively dead, though the wanter's
AIEnterState or AIExitState lasts until its own AI update. The port
computes `hasObjectsWantingToEnterOrExit` by scanning for enter and
exit states. It now marks a dead wanter `enter_exit_pruned` in the
transport update and skips marked wanters. The scan runs only for a
Chinook, the only AI that asks. Measured on crafted10
o6-flasheffect-three-way: a SupW Missile Defender walking to board
landed SupW Chinook 495 was killed at 29968. Retail's Chinook
stopped waiting and took off that frame, which builds its Locomotor
and makes three random draws. The port took off at 29969. o6 went
from diverging at frame 29969 to matching to its end. Retail saves
`m_objectEnterExitInfo` in `OpenContain::xfer`, so it saves the
prune too; the port keeps the mark in the object extras (v3) and a
save made between a wanter's death and its AI update round-trips
(checked against the retail CRCs at 29960 and 29968). Tests:
chinook_exit_wanting::a_dead_rider_on_its_way_in_is_pruned_by_the_container_update
and the save round trip.

### Note 439

A parachute counts its rider, so evacuateTeam empties chutes too.
`ParachuteContain` is an `OpenContain`: `getContainCount` is its one
rider and `removeAllContained` releases him through
`ParachuteContain::onRemoving` (`positionRider`). The port counted no
riders in a chute, so `Team::evacuateTeam` (PLAYER_KILL) skipped the
chutes in MD_USA04's cargo plane. Retail empties them first (made
after the plane, they lead the member list): the rangers land below
chutes still at the plane's position, unturned, before
`TransportContain::onRemoving` moves the empty chutes to WeaponA01 and
the plane's angle (retail hook on onRemoving / Thing::setPosition at
1040). MD_USA04 1040 -> 3000. Test:
`team_evacuate::a_chute_in_a_plane_drops_its_rider_before_the_plane_drops_the_chute`.

### Note 440

A chute keeps its rider above the rider's own layer.
`ParachuteContain::positionRider` lifts the rider by
`getHeightAboveTerrain` (`ParachuteContain.cpp:593`), the height above
`getLayerHeight` of the rider's layer; the port used the ground's
height, so MD_USA04_CINE's ranger over a bridge kept sinking (1162 ->
3000). Test:
`wall_removal::a_chute_keeps_its_rider_above_the_riders_own_layer`.

### Note 443

A parachute's low-altitude damping asks the rider's own layer.
The sway damping applies when `rider->getHeightAboveTerrain()` is at
most ALTITUDE_DAMP_START (`ParachuteContain.cpp:390`), the rider's
cached height above his layer; the port used the ground height. With
note 440 this takes r7 from 8131 to a match. Test:
parachute_rider_bridge_layer.rs (positionRider on a bridge's layer).
