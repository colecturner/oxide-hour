# Weapons, damage and turrets

Weapon sets and weapon choice, firing, projectiles, damage, bodies and
turrets.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 50

`SlowDeathBehavior::getProbabilityModifier` divides the overkill damage
by the maximum health. The EA source divides plainly
(`ea-SlowDeathBehavior.cpp` 186), which gives NaN for a zero-health
object such as debris, and the conversion to `Int` would then pull the
modifier down to 1. The community source uses `WWMath::Div_Safe`
(`community-SlowDeathBehavior.cpp` 176-186, `community-wwmath.h`
1059-1066), which floors the divisor at `WWMATH_EPSILON`, so the overkill
is zero and the module keeps its default `ProbabilityModifier` of 10.
The recorded games follow the safe division: Golden's frame-1624 death
roll and Kana's at frame 2685 are `1..10`.

### Note 62

`Weapon::calcProjectileLaunchPosition` uses the launcher's own transform
when the launcher is an enclosed rider, and otherwise the condition
state's `WeaponLaunchBone` (`ea-Weapon.cpp` 2945-3016). A THRUST missile
gets its `InitialVelocity` as a motive force and then
`thrustDir * maxAccel - velocity * maxAccel / maxSpeed` each frame
(`ea-Locomotor.cpp` 1915-2030, `ea-PhysicsUpdate.cpp` 419-424); the
TunnelDefenderMissiles of `05-01-50` (launched from a tunnel) fly at
5.75 units on their first frame in the port as in this formula. They
detonate by collision two frames before the oracle's (frame 3281
against 3283, inferred from object 57's `BaseRegenerateUpdate` wake);
the oracle trace has no per-frame missile positions, so the cause is
still open.

### Note 73

`WeaponSetUpgrade::upgradeImplementation` calls
`Object::setWeaponSetFlag(WEAPONSET_PLAYER_UPGRADE)`
(`ea-WeaponSetUpgrade.cpp` 51-57), which sets the flag and rebuilds the
weapon set at once through `WeaponSet::updateWeaponSet`
(`ea-Object.cpp` 3054-3063). In `18-13-02` the upgraded Rangers then
carry their advanced rifle and flash-bang set from frame 2904, and the
replay matches its recorded CRCs through frame 4400.

### Note 75

`TurretAI` keeps its target as `TARGET_OBJECT`, `TARGET_POSITION` or
`TARGET_NONE` (`ea-TurretAI.cpp` 571-635). After a shot,
`AIAttackFireWeaponState::update` sets the turret machine's goal object
to the AI's current victim without changing that kind (5245-5260), and
an object attack whose goal object is gone fails and re-aims
(5202-5207) rather than firing at the machine's goal position. The port
keeps the position kind separately from an empty object target; in
`366648` technical 266 no longer fires at its move goal at frames 3175,
3181 and 3187, and its next shot is the oracle's 3191.

### Note 82

`WeaponSet::getAbleToUseWeaponAgainstTarget` tests a rider of an
enclosing garrison from the free fire point closest to the victim
(`calcBestGarrisonPosition`, `community-WeaponSet.cpp` 703-714), with
the victim's bounding-circle distance as if the rider stood there
(`isSourceObjectWithGoalPositionWithinAttackRange`,
`community-Weapon.cpp` 2226; `getGoalDistanceSquared`). The rider's own
point is occupied, so it is never the one tested. Unloaded points are
all at the origin, as the constructor zeroes them. A contained rider out
of range there gets `ATTACKRESULT_INVALID_SHOT`. In Kana, tank hunter
383 at point 29 fails `cannotPossiblyAttackObject` at frame 3469
(from point 2 the victim is 231.3 away, range 230.25) and idles,
drawing its idle offset as retail does; the replay matches its recorded
CRCs through frame 3500. `outOfWeaponRangeObject` also logs to
`CRCDEBUG_LOG` before its victim and weapon checks, and the garrison's
`removeInvalidObjectsFromGarrisonPoints` reads the attack's victim as
`getGoalObject`.

### Note 88

`DumbProjectileBehavior`'s constructor sets no wake frame, so
`registerObject` lists it for the current frame and a shell fired from
an earlier module's update takes its first flight step in the frame it
is made (12-11-35 shell 285, frame 4101).

### Note 91

`Object::setWeaponSetFlag` and `clearWeaponSetFlag` call
`WeaponSet::updateWeaponSet` at once. That covers rider changes
(`RiderChangeContain`), the transport's `PLAYER_UPGRADE` set and the car
bomb crate, so a combat bike built with its terrorist rider carries the
rider's weapon (loaded on its creation frame) from that frame on
(15-07-24 bike 292, frame 3059).

### Note 104

A unit's weapon fire conditions are kept (`Object.cpp:125-148`,
`1288-1296`, `4707-4787`). `AIAttackState::chooseWeapon` calls
`adjustModelConditionForWeaponStatus` after choosing, found or not;
`AIAttackFireWeaponState::update` sets the current slot's `FIRING` and
`USING_WEAPON` conditions before it fires; the attack state sets
`ATTACKING` on entry and clears it on exit; and `AIDeadState::onEnter`
clears the fire conditions and `MOVING` (`DYING` is still not kept).
The drawable's state, and so the launch bone `getProjectileLaunchOffset`
reads, then matches retail's. A tunnel defender's missile in
`00-03-45` launched from its idle pose's bone, a few ULP from the
firing pose's; the replay's first recorded mismatch moves from 2500
to 3600. The mob-member, slaved, hack-internet and garrison-effect
uses of these conditions are not ported yet.

### Note 107

`ActiveBody::setCorrectDamageState` runs on every health change. A
structure that is then rubble is removed from the pathfind map and
added again (`reference/community-ActiveBody.cpp:205-231`), so its
footprint becomes rubble cells at once, not when it is destroyed.
`internal_change_health` returns that rubble flag, and each caller
reclassifies the structure through `reclassify_rubble`. Callers that
only raise health to a positive value discard the flag. In `00-03-45`
frame 4168 a scaffold airfield killed by tunnel defenders still
blocked their guard point, and their goal cells moved.

### Note 126

`SalvageCrateCollide::doWeaponSet` sets and clears weapon-set flags
through `Object::setWeaponSetFlag` and `clearWeaponSetFlag`, which
reload the weapon set at once, so a salvager carries its upgraded
weapons into the next frame's CRC. Quad cannon 627 picked up crate
809 at 4438. With both fixes, 00-03-45 matches its recorded CRCs
through frame 4600.

### Note 134

`WeaponSet::chooseBestWeaponForTarget` tests a slot's command-source
mask with `okSrcs & CMD_DEFAULT_SWITCH_WEAPON`. That is the enum value
4, not the bit `1 << 4`, so it really tests `FROM_AI`. A slot the AI
may choose is therefore open to every command source, a player's
included.

### Note 139

`LockWeaponCreate::onBuildComplete` locks its `SlotToLock`
permanently, so a built ranger never runs `chooseBestWeaponForTarget`'s
choice until a switch-weapons command changes the slot. Without it, the
port's AirF ranger 321 in replay 18-13-02 chose its flashbang over its
rifle at frame 4858. Golden also passed its frame-9565 divergence.

### Note 144

`DumbProjectileBehavior::projectileFireAtObjectOrPosition` scales a
`ScaleWeaponSpeed` shell's speed between `getMinimumAttackRange` and
`getUnmodifiedAttackRange`. Under `RATIONALIZE_ATTACK_RANGE` the first
is undersized by a quarter pathfind cell, as everywhere else. Replay
15-07-24's firebase howitzer shell 587 (frame 6786) flies 33 segments
at speed 5.0556, not 34 at 5.0006.

### Note 156

`Weapon::privateFireWeapon` reloads an emptied clip through
`reloadAmmo`, which computes its own bonus after the shot. A kill
that promotes the shooter shortens the reload it starts, while the
delay between shots keeps the pre-shot bonus (18-13-02, frame 5749).

### Note 159

A turret's `TURRETAI_FIRE` state is an `AIAttackFireWeaponState`. Its
`onEnter` makes the same mood check and, for a team that attacks in
common and has no target yet, sets the turret machine's goal object
as the team's target. A turreted unit's main attack never leaves its
aim state, so its turret is what sets that target. In 00-03-45 a
Gattling tank's turret set team 54's target before the tank died
(frame 5599). A teammate built at frame 5869 then returned that
target from `getNextMoodTarget` without reaching the mood timer.
The evidence is an or16 oracle log hooked into `getNextMoodTarget`'s
entry, timer and team-victim return.

### Note 164

`WeaponSet::getAbleToUseWeaponAgainstTarget` tests only the current
weapon, `m_weapons[m_curWeapon]`, for range; an immobile shooter, a
weapon spawner or a contained one whose current weapon is out of
range cannot attack (`ea-WeaponSet.cpp:645-683`). The port always
tested the primary. `AssistedTargetingUpdate::assistAttack` locks
the assist weapon (slot 1) before its `aiAttackObject`, so an
assisting Patriot's attack checks the assist weapon's range. In
15-07-24, EMP Patriot 442 was asked at frame 6853 to assist on a
rebel 346 away. The assist weapon's 450 reaches it and the primary's
range does not. The port's attack therefore failed in
`cannotPossiblyAttackObject` and 442 stayed idle. Retail fired assist
missile 598 at 6854, so 442 was no longer free to assist the next
request, and the next request's objects took different IDs. The
replay's first recorded mismatch moves from 6900 to 8200.
Separately, falling `GenericDebris` z drifts by an ulp in the or16
oracle (576 from 6740, then 584 and 586) while the recorded CRC at
6800 agrees with the port, so treat that drift as an oracle artefact,
like the shell drift in note 162.

### Note 175

`WeaponSet::chooseBestWeaponForTarget` counts a weapon as not ready
when the turret carrying its slot is already aiming at the victim
(`ea-WeaponSet.cpp:872-874`). That is
`AIUpdateInterface::isWeaponSlotOnTurretAndAimingAtTarget`: the first
turret with the slot answers `TurretAI::isTryingToAimAtTarget`, in
its aim state with this victim as its object target
(`ea-AIUpdate.cpp:735-745`, `ea-TurretAI.cpp:498-505`). Asking
through `friend_getTurretTarget` while aiming forgets a dead target.
With every slot on that turret unready, the most damaging one wins
as the backup, even while it reloads; once the turret fires it is
not aiming, and a ready weapon wins again. The port skipped the
turret test. In 00-03-45 at frame 9428 Humvee 1237's idle-mood
check turned its turret on Quad Cannon 1711. Retail chose the
reloading missile and held fire; the port chose the gun and fired at
9430. The replay's first recorded mismatch moves from 9500 to 9900,
and 05-01-50's from 8700 to 8900.

### Note 176

`WeaponSet::chooseBestWeaponForTarget` treats a slot as preferred when
`victim->isKindOfMulti(preferredAgainst, KINDOFMASK_NONE)`
(`ea-WeaponSet.cpp:893-904`). That is `BitFlags::testSetAndClear`,
which needs every bit of the mask (`ea-BitFlags.h:247-261`), so the
Comanche's `PreferredAgainst = SECONDARY VEHICLE STRUCTURE` missile is
preferred against nothing. The port took any bit. While the missile
reloaded, it kept that "preferred" missile instead of the ready cannon.
In `15-07-24` Comanche 522 fired its missile at combat bike 678 at
frame 8529, and at 8531 retail fired the 20mm cannon, which the port
did not. Next, `AIBusyState::update` always returns `STATE_CONTINUE`
(`ea-AIStateMachine.h:350`), and `AIUpdateInterface::update` moves a
dead unit into `AI_DEAD` only after the machine has updated
(`ea-AIUpdate.cpp:1108-1117`). A deploy-style unit killed earlier in
the frame while it packs, unpacks or aligns its turrets therefore
stays busy that frame. The port ended the busy state for an
effectively dead owner and ran its main state. In the same replay
sentry drone 446 died at frame 8584 while unpacking, and its guard's
approach asked for an attack path that retail never queued, moving
the pathfinder queue one slot ahead. The replay's first recorded
mismatch moves from 8600 to 8800; the other replays are unchanged.
The next divergence is Patriot missile 1031's transform at frame
8751, with identical random draws; the or16 oracle has drifted from
this recording by then, so its transforms are unavailable.

### Note 177

A crusher's first touch of a crushee gives it a `DAMAGE_CRUSH` of
amount 0 "to trigger the minor DamageFX"
(`ea-PhysicsUpdate.cpp:1490-1499`), through the whole
`attemptDamage`. Armor leaves it nothing and no health changes, but
the tail after the `amount > 0` block still runs
(`ea-ActiveBody.cpp:680-726`): a repulsable object becomes a
repulsor, and a human player with retaliation mode on sends the idle
units near the crushee after the crusher with `aiGuardRetaliate`.
The port only set the repulsor bit, except for a hive structure, so
nobody retaliated until the crush itself. In `366648` Technical 297
touched Red Guard 248 at frame 5977 and crushed it at 5979. In retail
its neighbour, Red Guard 361, retaliated at the touch and turned
towards the Technical two frames before the port's. The replay's
first recorded mismatch moves from 6000 to 7100.

### Note 187

Radius damage skips a victim whose weapon has `NOT_AIRBORNE` in
`RadiusDamageAffects` when `isSignificantlyAboveTerrain` holds
(`reference/ea-Weapon.cpp:1375`). That height comes from
`Object::calculateHeightAboveTerrain`, which measures from the
object's own layer through `TheTerrainLogic->getLayerHeight`
(`reference/ea-Object.cpp:2775-2781`). The port measured from the
ground height map instead, so a unit on a bridge deck high over water
counted as airborne. In 00-31-22 at frame 8446 RadiationFieldSmall
1508, left by NapalmMissile 1482, fired its SmallRadiationFieldWeapon
(5 RADIATION, radius 15, `ALLIES ENEMIES NEUTRALS NOT_AIRBORNE`) at
Battlemaster 1002. The tank stood on bridge layer 4 at z 46.57 over
ground height 0. Retail dealt it 2.5, half the damage through
TankArmor, while the port skipped it. The test now uses the layer
height, the same one the chase code already used. 00-31-22's first
recorded mismatch moves from 8500 to 9600; the other replays are
unchanged.

### Note 188

`ActiveBody::attemptDamage` reads its members again after the damage
modules run: `m_curDamageState` for `onBodyDamageStateChange`, then
`m_prevHealth` and `m_currentHealth` for the fear-sound draw and the
death check (`ea-ActiveBody.cpp:610-673`). A regenerating mine hit
for more than its health loses every virtual mine, and its
`MinefieldBehavior::onDamage` raises it back to `MIN_HEALTH` through
`internalChangeHealth` (`ea-MinefieldBehavior.cpp:496-503`), which
also sets `m_prevHealth` to the zero it had. So the death check sees
0.1 after 0 and the mine lives on, masked. The port kept the values
from before the damage modules, so it killed the mine. In `366648` at
frame 8117 China mines 336 and 337, at 7 and 21.5 health, were hit
past zero; retail kept both at 0.1 and the port destroyed them. The
replay's first recorded mismatch moves from 8200 to 9900, and
12-11-35's from 11400 to 13200; the other replays are unchanged.

### Note 206

`WeaponSet::getAbleToUseWeaponAgainstTarget` skips a hero's
`DAMAGE_KILLPILOT` weapon only while `m_curWeapon` is the primary
and no slot was named: "Surgical fix so Jarmen Kell doesn't get a
targeting cursor on enemy vehicles unless he is in snipe mode"
(`reference/ea-WeaponSet.cpp:729-733`). In snipe mode the kill-pilot
weapon is current and counts. The port skipped it for any hero,
whatever weapon was current. The same loop checks only the current
weapon when the set is locked (`isCurWeaponLocked`,
`reference/ea-WeaponSet.cpp:706-720`); the port always checked every
slot. In 18-13-02, Jarmen Kell 2270 was sniping Scorpion 1839 on a
player's order, with his kill-pilot weapon locked as current. At
frame 12197 he asked for a new attack path, which came back empty. At
12198 his approach ended with success and his aim state's
`cannotPossiblyAttackObject` asked `getAbleToAttackSpecificObject`.
Retail found the attack possible and kept him attacking. The port
found no weapon, ended the attack and entered idle, drawing an extra
`AIIdleState::onEnter` offset: an `AIIdleState::onEnter` hook in the
rng oracle logged idle entries at 12198 for missile 2428 and for 290,
but none for 2270. Both checks now follow retail. The first recorded
mismatch moves from 12200 to 13200 in 18-13-02, from 12600 to 13200
in 05-01-50 and from 13200 to 16700 in 12-11-35; the other replays
are unchanged.

### Note 232

A turret remembers whether its target came from a forced attack:
the attack states call `setTurretTargetObject(tur, victim,
m_isForceAttacking)`, `transferAttack` passes TRUE and everything
else FALSE, and `TurretAIAimTurretState::update` then checks the
target with `ATTACK_CONTINUED_TARGET_FORCED` or
`ATTACK_CONTINUED_TARGET` accordingly
(`reference/ea-TurretAI.cpp:571-590,1004-1008`). The port's turret
had no such flag and always made the unforced check, which rejects a
player's attack on a unit that is not an enemy. In the Golden replay
at frame 17791 a player force-attacked his own Quad Cannon 2747 with
a selection; retail's Quad Cannon 2800 fired at 17793, while the
port's turret failed its aim every frame and the body waited on it.
The replay's first recorded mismatch moves from 17800 to 21200.

### Note 233

A weapon's shock wave is measured before its damage and applied
after it. `WeaponTemplate::dealDamageInternal` fills
`m_shockWaveVector` from the source's and the victim's positions and
then calls `attemptDamage` (`reference/ea-Weapon.cpp:1410-1453`);
`Object::attemptDamage` has the body take the damage first and only
then pushes the object along that vector
(`reference/ea-Object.cpp:1819-1860`). The port took the positions
after the damage, by which time a victim it killed may have moved: a
slow death's fling lifts the body one unit off the ground. Retail's
arithmetic for the push (0x5282e9-0x52837b) is also
`Coord3D::normalize` then `scale`, each component divided by the
length and the quotient multiplied by the magnitude, with the upward
force summed `(z² + y²) + x²`; the port multiplied by
`magnitude / length` and summed in source order. In 00-41-30 at
frame 16930 an Aurora's fuel air bomb killed Mini-Gunners 527 and
515 where they stood at height 8.75: retail pushed them along the
vector from there, the port from the 9.75 their deaths had lifted
them to, and a piece of debris hit by the same blast was one unit in
the last place off in z (retail positions and accelerations from the
transform logging patch). 00-41-30's first recorded mismatch moves
from 17000 to 21700, and 05-01-50's from 18800 to 19300.

### Note 235

`FireWeaponUpdate::isOkayToFire` holds a module with an
`ExclusiveWeaponDelay` until that long after
`Object::getLastShotFiredFrame`, the latest shot of any weapon in the
object's own set (`reference/ea-FireWeaponUpdate.cpp:114-134`,
`reference/ea-Object.cpp:1545-1559`). The port still compared against
a last shot at frame 0, from before weapon sets fired. The stock ECM
Tank pulses its missile jammer this way (`ExclusiveWeaponDelay`
1000), so the pulses' phase depends on when its disabler last fired.
In 12-11-35 ECM Tank 2726's disabler last fired at frame 21805;
retail's pulses then came every 20 frames from 21835 and the one at
23275 jammed Scorpion missile 6891, while the port's, on their
original phase, jammed it at 23273. 12-11-35's first recorded
mismatch moves from 23300 to 28900.

### Note 238

`UndeadBody` and `HiveStructureBody` derive from `ActiveBody` and
parse its fields, the subdual damage cap, heal rate and heal amount
among them. The port read those three only from an `ActiveBody`'s
data, so subdual damage against either body estimated 0, was never
added, and never healed (`ActiveBody::estimateDamage`,
`reference/ea-ActiveBody.cpp:288-317`). The Battle Bus has an
`UndeadBody` with a subdual cap. In the Golden replay at frame 21888
guarding ECM Tank 3872 scanned for a target; retail's found Battle
Bus 4060 for its vehicle disabler (`SUBDUAL_VEHICLE`), while the
port's rejected every candidate and went on returning to its post.
Golden's first recorded mismatch moves from 21900 beyond 21905.

### Note 252

`WeaponSet::getAbleToAttackSpecificObject` does not let stealth
prevent a forced attack (`ATTACK_NEW_TARGET_FORCED`,
`ATTACK_CONTINUED_TARGET_FORCED`) on an object the source's own
controlling player controls (`sameOwnerForceAttack`), nor a forced
attack on a disguised `DISGUISER`. The port's check had no attack type,
so a stealthed, undetected victim always failed it.
`is_able_to_attack_specific_object_forced` now takes whether the attack
is forced; `cannotPossiblyAttackObject` (the attack machine's
condition), a turret's continued-target check and `groupAttackObject`'s
forced rider check pass it. In Golden at frame 27603, player 2 ordered
Comanches 7362, 7029 and 5034 to force-attack their own stealthed
Stealth Fighter 7468 (taxiing). In range, 7362 and 7029 failed the check
on entering aim and went idle, drawing two idle offsets retail never
drew. Golden's first recorded mismatch moves from 27700 to 28000.

### Note 256

`ObjectWeaponStatusHelper` runs every frame in the final phase and calls
`adjustModelConditionForWeaponStatus`, which sets each weapon slot's
FIRING, BETWEEN_FIRING_SHOTS, RELOADING, PREATTACK and USING_WEAPON
conditions (`ea-Object.cpp:4707-4787`). These are logic-visible:
`OpenContain::monitorConditionChanges` redeploys a container's riders
when its model condition changes. The port's helper did nothing. In
18-13-02, Avenger 5246 fires every other frame, so retail's art
alternates and redeploys rider 5247 at 19871 and 19872. 18-13-02's
first recorded mismatch moves from 19900 to 26900.

### Note 260

`MissileLauncherBuildingUpdate::switchToState` ends with
`getObject()->clearAndSetModelConditionFlags(clr, set)`: each door
state clears the other `DOOR_1_OPENING` / `DOOR_1_WAITING_OPEN` /
`DOOR_1_WAITING_TO_CLOSE` / `DOOR_1_CLOSING` conditions and sets its
own (`DOOR_CLOSED` sets none). The port treated them as client state,
but `NeutronMissileUpdate::doLaunch` resolves the missile's launch
transform with `getProjectileLaunchOffset(PRIMARY, 0,
TURRET_INVALID)` against the launcher's current condition state. The
silo has fired, so it is in `DOOR_1_WAITING_TO_CLOSE`, whose model
(`NBNMissle_A3`) carries `WeaponLaunchBone = PRIMARY RockPos`.
Without the condition the port picked the `NONE` state, found no
launch bone and launched from the silo's own transform (identity
offset). That left the missile about 21 units off and lying on its
side, rather than standing upright at RockPos01. `switch_door` now
applies the conditions to the object's `module_conditions`, both from
the update and from `initiateIntentToDoSpecialPower`. The missile's
first transform now matches the oracle's bit for bit (or16 rng XF
log, frame 20312, object 8785). 00-31-22's first recorded mismatch
moves from 20400 to 22300.

### Note 271

`Object::fireCurrentWeapon` releases a temporary weapon lock when
`Weapon::fireWeapon` returns `reloaded`, which is true only when that
shot emptied the clip and it auto-reloaded (`ea-Object.cpp:1484-1491`,
`ea-Weapon.cpp:2650-2696`). Between the two, `m_firingTracker->shotFired`
can change a weapon bonus condition. A shot at a victim that is not
burning clears `TARGET_FAERIE_FIRE`, and `Weapon::onWeaponBonusChange`
then marks every slot of a shared-reload set `RELOADING_CLIP`
(`ea-Weapon.cpp:1959-1998`). The port's attack fire state decided from
the weapon's status after the tracker had run, so it released the lock
after such a shot. `fire_weapon_at_object` now returns retail's
`reloaded`, and the position fire state no longer checks the status a
second time (`fire_current_weapon_at_position` already releases the lock
itself, from its own `reloaded`). In 15-07-24, SupW Patriot Battery 253
was assisting with its secondary, locked temporarily by
`AssistedTargetingUpdate::assistAttack` with four rounds in the clip. Its
first shot at Quad Cannon 8793, at 23685, cleared the faerie-fire bonus
from its previous burning target. The port released the lock. At 23686
`chooseWeapon` picked the primary, the attack failed its locked-weapon
check and the battery went idle, which drew one idle sleep offset that
retail did not. 15-07-24's first recorded mismatch moves from 23700 to
25700.

### Note 276

A contact weapon's collision is looked up in 3D from the bare position.
`Weapon::isWithinAttackRange` against a structure with a contact weapon
(attack range under a pathfind cell plus a quarter) adds a collision
check: it walks
`PartitionManager::iteratePotentialCollisions(source->getPosition(),
source->getGeometryInfo(), 0.0f)` and accepts only the target. The call
omits `use2D`, whose default is `false`. So `getClosestObjects`
searches with `FROM_BOUNDINGSPHERE_3D` from the source's bare position,
with no object, out to 1.1 times the source's bounding-sphere radius.
That distance runs to the target's bounding-sphere centre (its position
plus `getZDeltaToCenterPosition`) less only the target's sphere radius.
Only objects inside that sphere reach `PartitionFilterWouldCollide`
(the z overlap, then the 2D shape test). The port tested the two
geometries directly. That accepted a target whose footprint overlaps
the source's but which stands higher. In 15-07-24, terrorist 14133
attack-moved up a slope to Patriot battery 11296. At 27741 its
10-radius cylinder overlapped the Patriot's 12-radius one in 2D (21.77
< 22). But the Patriot's centre was 12.6 above the terrorist's feet:
sqrt(21.77² + 12.64²) − 12 = 13.2, beyond 10 × 1.1. Retail kept
approaching. Its approach succeeded at 27744 and it detonated at 27746.
The port fired at 27742. The port now asks `potential_collisions` (the
existing port of `iteratePotentialCollisions`) with `use_2d = false`,
as `Weapon` does. Tests that call the range check must have the objects
in the partition. 15-07-24's first recorded mismatch moves from 27800
(recorded 27811) to 32500 (recorded 32511, 325 CRC checks).

### Note 307

p1 13801 (Missile Defenders): an or16 hook on setWeaponLock and
killSpecialObjects showed that retail re-locks PRIMARY whenever the
laser is removed. That includes `createSpecialObject` killing the old
laser as the next preparation starts, not only `endPreparation`
(ea-SpecialAbilityUpdate.cpp:1685-1720). The lock now lives in
`kill_special_objects` (MISSILE_DEFENDER only), so it runs at all 5
call sites. Test: special_ability_missile_defender.rs
`replacing_the_laser_for_a_new_preparation_locks_the_primary`.

### Note 311

A thrown away weapon fired from a shared-reload source sets that
source's weapons. `WeaponStore::createAndFireTempWeapon` and
`handleProjectileDetonation` allocate a weapon, call
`loadAmmoNow(source)` and fire it from `source`
(`reference/community-Weapon.cpp:1609-1638`). Neither call knows the
weapon is not in the source's weapon set: `reloadWithBonus` and
`privateFireWeapon` test `sourceObj->isReloadTimeShared()` and, when it
is set, give every weapon in the source's slots the firing weapon's
next shot frame and `RELOADING_CLIP` (`community-Weapon.cpp:1993-2027`
for the reload, `2743-2786` for the shot's delay or auto-reload,
`2625-2669` for a disarming shot's reload). So a new weapon's instant
load makes the source's whole set ready at once, and the shot then sets
it to `now + DelayBetweenShots` (or a clip reload for a clip of one
that reloads). `BunkerBusterBehavior::bustTheBunker` fires its
shockwave weapon from the victim, not the missile
(`community-BunkerBusterBehavior.cpp:186-248`). In crafted e2-air-2v2 a
stealth fighter's bunker buster struck Lazr patriot battery 493
(`ShareWeaponReloadTime = Yes`) at frame 13073, during its 2 s clip
reload: retail's three weapons all went from 13114 to 13073 and the
battery fired at 13074. An oracle hook on `reloadWithBonus` (rng build
0x5e52f0, called from `createAndFireTempWeapon` 0x5e3e50 by
`bustTheBunker` 0x66b110) confirmed the call with source 493, a new
weapon (ammo 0) and `loadInstantly`. The port's thrown away weapons
(`fire_temp_weapon_at_object`, `_at_position`, `_at_self`,
`handle_projectile_detonation`) now do the same: `load_temp_weapon`
before the damage-type switch, `after_temp_shot` for the delay or
reload, and `temp_disarm` for a disarming shot. Test:
`bunker_buster_die.rs`
`a_shockwave_from_a_shared_reload_victim_resets_its_weapons_to_the_shot_delay`.

### Note 317

**d5 22747: Highlander and Undead bodies bind a shared DamageInfo.**
`HighlanderBody::attemptDamage` (retail 0x6ce5f0) writes `min(amount,
health-1)` into the caller's `damageInfo->in.m_amount` (`[edi+0x24]`)
before `ActiveBody::attemptDamage`. UndeadBody.cpp:78-91 does the same.
ParticleUplinkCannonUpdate's pulse loop
(ea-ParticleUplinkCannonUpdate.cpp:663-671) reuses one damage info for
every victim. At 22746, palm tree 254 (HighlanderBody) at 1 hp zeroed
the pulse for the remnants after it. Retail evidence: an attemptDamage
hook at 0x6cc5b0 shows in.m_amount going 100 → 49 (tree at 50 hp, frame
22737) and 100 → 0 (tree at 1 hp, frame 22746) after victim 254. Code:
new body.rs `attempt_damage_shared` (with `bound_damage_amount`), used
by the uplink pulse. Test: structure_on_delete.rs
`a_highlander_body_binds_a_shared_damage_info_for_later_victims`. **d5
now matches the whole replay.** Not done: other loops that reuse one
DamageInfo may need the same helper. In the original, these are
StickyBombUpdate:265, FirestormDynamicGeometryInfoUpdate:257,
OpenContain:1451, NeutronMissileSlowDeathUpdate:366 and
TerrainLogic:2389. Weapon.cpp resets the amount for each victim, so it
is fine. A hive's slaves are not followed by the helper either.

### Note 324

**`FirestormDynamicGeometryInfoUpdate::doDamageScan` hands one
DamageInfo to every victim** (retail 0x68bbb9-0x68bc55: one info set
before the scan), so a Highlander or Undead body's bound carries to the
victims after it. The scan now uses `attempt_damage_shared`
(frame_updates.rs). Test: dynamic_geometry_firestorm.rs
`a_highlander_in_a_firestorm_binds_the_damage_for_later_victims`. Audit
of the other shared-DamageInfo loops: StickyBombUpdate,
NeutronMissileSlowDeathUpdate, TerrainLogic,
OpenContain::processDamageToContained, WaveGuide, Railroad, MissileAI,
Physics fall, GameLogicDispatch and Weapon.cpp set the amount for each
victim or use a new info, so they need no change.

### Note 328

f4 20991 (MissileDefenderMissile speed): matches all frames. The
missile's goal differed because the scatter random draws ran in a
different order. That came from a difference in update-heap order first
seen at frame 20883. At 20883, parachute rider Ranger 3732 lands while
still HELD. Its physics `onCollide` with the ground tells the chute,
and `ParachuteContain::onCollide` releases the rider. `onRemoving` then
has `positionRider` lift him 0.55 off the ground. Retail asks
`calcSleepTime` last, after all of that. It sees him above the terrain
and keeps the physics awake (wake 20884). The port computed `asleep`
before the landing collision and slept forever. `physics.rs` `update`
now evaluates `calcSleepTime` at the end, with retail's full condition:
vel and accel zero, no pitch/roll/yaw, not motive, on the ground layer,
not above terrain (cached height), both overlaps invalid, and
UPDATE_EVER_RUN set. Test:
`parachute_landing::a_rider_lifted_off_the_ground_on_landing_stays_awake`.
It fails without the fix (it gets 1073741823).

### Note 331

A turretless position shot sets the firing condition before it fires.
`AIAttackFireWeaponState::update` calls
`setFiringConditionForCurrentWeapon` before it fires
(`reference/community-AIStates.cpp:5276-5277`). It does this whether
the shot is at an object or at a position, "for FX to work correctly".
The condition matters to the logic as well.
`W3DModelDraw::getProjectileLaunchOffset` picks its state from the
drawable's current condition (`findBestInfo(condition)`,
`community-W3DModelDraw.cpp:3264`). From that state it takes the
pristine bones of the state's first animation (`:648-665`), so the
condition decides the launch transform. The port's
`fire_position_weapon`, the turretless position shot, left this call
out. The turret path and the victim path already make it. In: Golden
Toxin tunnel defender 32161 (`Chem_GLAInfantryTunnelDefender`) attacks
a position (goal 0). At 96607 the port fired its rocket while in
`ATTACKING | BETWEEN_FIRING_SHOTS_A | USING_WEAPON_A`. That state's
first animation is `UITunF_STA` (384 frames). Retail fired in
`FIRING_A`, whose first animation is `UITunF_ATA` (51 frames). The two
muzzle bones differ in the last bits: m[2][0] is 0x3C2A810E in the port
and 0x3C2A8132 in retail. So `Chem_StingerMissile` 44369 started a few
ulps off in its orientation. Its transform CRC first differs at 96608.
A patched oracle logged retail's XF/PH for 96604-96612: same position,
different rotation words. Change: `fire_position_weapon` calls
`set_firing_condition_for_current_weapon` before
`fire_current_weapon_at_position`, as the turret and victim paths
already do. Test: `crates/logic/tests/combat/position_shot_launch_bone.rs`
uses a synthetic art library. The default state's model has its muzzle
at (2, 0, 4); the `FIRING_A` model has it at (9, 0, 12). A turretless
position attack must launch its rocket from the `FIRING_A` muzzle.
Without the fix it leaves from (102, 100, 4). An end-of-frame condition
check would not catch the bug, because
`adjust_model_condition_for_weapon_status` sets `FIRING_A` later in the
same frame. Only the launch reads the condition mid-frame. Results:
**Golden:** first mismatch moves from 96700 (recorded 96732) to 103100
(recorded 103165), measured on origin/main 7dc114a plus this patch. The
96600-96704 window matches retail in draws and per-object CRCs. **Other
replays:** 366648 matches through all 134 CRC checks and 00-03-45
through all 208. **Checks:** fmt, workspace Clippy (`-D warnings`) and
the release logic suite pass. The patch is `git diff HEAD~1 HEAD` on
top of origin/main 7dc114a.

### Note 343

A turning turret sets and clears its object's `TURRET_ROTATE` model
condition. `TurretAI::friend_turnTowardsAngle` clears it when the
turret snaps to its angle and sets it while the turret turns
(reference/ea-TurretAI.cpp:392-417). The port did not keep that
condition. A container's `OpenContain::update` redeploys its riders
when its drawable's condition changes (`monitorConditionChanges`).
That update runs after the container's AI and locomotor, so the riders
land on the container's transform after it has turned that frame.
The turret's own `reactToTurretChange` redeploy happens before the
turn, and a turn under `isAngleDifferent`'s 0.01 does not redeploy.
Riders seen in ShockWave: the Paladin's separate laser turret object
in an `OverlordContain` with `PassengersInTurret`. In the ShockWave
oracle replay s1-homeland-ffa4, at frame 5948 the port placed rider
971 0.40 degrees off, the turn Paladin 970 made that frame.
`turn_towards_angle` (ai.rs) now keeps the condition in
`module_conditions`.

### Note 348

A module's weapon fired from a source whose weapon set shares its
reload time sets the set's weapons. `Weapon::privateFireWeapon` gives
every weapon in the source's slots the shot's next frame and
`BETWEEN_FIRING_SHOTS` whenever `sourceObj->isReloadTimeShared()`,
whatever weapon fired (reference/ea-Weapon.cpp:2680-2690), and its
`reloadAmmo` -> `reloadWithBonus` shares a reload as `RELOADING_CLIP`
(ea-Weapon.cpp:1901-1935). A FireWeaponUpdate's,
FireWeaponWhenDamaged's or other module's weapon is in no slot, but
`forceFireWeapon` runs the same `privateFireWeapon`. ShockWave's
SupW_AmericaPatriotBattery pairs `ShareWeaponReloadTime = Yes` with a
FireWeaponUpdate (SupW_DefenseEmitterWeapon, 750 ms between shots):
in s4 the battery's three missile weapons went from 884 to 2098 at
frame 2076 without firing (22 frames, the emitter's delay). The
port's `force_fire_weapon` and `disarm_module` now share the delay or
reload with the set (weapon.rs). The thrown away weapons' shared
delay (note 311's `after_temp_shot`) now sets `BETWEEN_FIRING_SHOTS`,
as the same retail lines do, not `RELOADING_CLIP`;
bunker_buster_die's shared-battery assertion is corrected to that
status (crafted e2-air-2v2 still matches on every frame). Test:
fire_weapon_update_shared_reload.rs. s4: 2076 -> 15964.

### Note 351

A firing tracker's coast starts from the next shot as re-timed by the
faerie-fire bonus. `FiringTracker::shotFired` sets or clears
TARGET_FAERIE_FIRE before anything else, and
`Object::setWeaponBonusCondition` re-times the weapon
(`Weapon::onWeaponBonusChange`, a between-shots weapon's delay is
redrawn as `REAL_TO_INT_FLOOR(delay / rateOfFire)` from now), so
`m_frameToStartCooldown = weaponFired->getPossibleNextShotFrame() +
coast` uses the new next shot (reference/ea-FiringTracker.cpp:89-132,
ea-Weapon.cpp:1959-1995). The port read the next shot frame into
`ShotInfo` before `shot_fired` changed the bonus. In s1 the laser
Paladin 35250 (ShockWave's Lazr_PaladinTankGun: 133 ms between shots,
a 100 ms coast) fired its first shot at a burning target at 15204:
retail's cooldown was 15209 (the 4-frame delay halved), the port's
15211. Its tracker then slept to 15240 at 15210 in retail and ran at
15211/15212 in the port, which changed the sleepy update heap's tie
order (found with the update-order hook target/tmp/upd/mkupd.sh on
the ShockWave tree, sampled every 512 frames and then per frame), and
at 15225 the Avenger point-defense and speaker tower decals were
created in the other order (objects 91980 and 91981 swapped).
`ShotInfo` now names the weapon's slot and `shot_fired` reads its
`when_we_can_fire_again` after the bonus change (firing_tracker.rs,
weapon.rs). Test: w58_weapon_bonus_change.rs
`the_coast_starts_from_the_shot_retimed_by_target_faerie_fire` (fails
without the fix: 7 against 5). s1: 15225 -> matches all 20000 frames.

### Note 384

Continuous fire sets its model conditions as well as its weapon
bonus.
`FiringTracker::speedUp` and `coolDown`
(`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/FiringTracker.cpp:255-340`)
change the object's `CONTINUOUS_FIRE_MEAN`/`_FAST` weapon bonus
and, in the same call, the drawable's
`MODELCONDITION_CONTINUOUS_FIRE_MEAN`/`_FAST`/`_SLOW`: speeding up
sets mean (from nothing) or fast (from mean) and clears the other
two; cooling down from either speed sets slow, and the second
cooldown (nothing left to clear) clears all three. The port changed
only the bonus. The model conditions are logic-visible because
`Weapon::calcProjectileLaunchPosition` takes its launch bone from
`findBestInfo(m_conditionState)`
(`community-W3DModelDraw.cpp:3248`). They are now kept in
`module_conditions` (`crates/logic/src/firing_tracker.rs`).
ShockWave case: a `Tank_ChinaReaperTank_Real` firing its chain gun
at full speed (`ContinuousFireTwo` reached, a shot every 2 frames)
is killed by a `MissileDefenderMissile` collision at the end of
frame 15580. Its AI still fires once at 15581, before `AIDeadState`
takes over. Its condition is then `RUBBLE ATTACKING FIRING_A
USING_WEAPON_A` (plus `CONTINUOUS_FIRE_FAST` in retail). Without
the fast bit, `RUBBLE` (no weapon bones) ties `ATTACKING` and wins
as the earlier state, so the shot left from the tank's origin. With
it, `CONTINUOUS_FIRE_FAST ATTACKING` scores two and the shot leaves
the `Muzzle01` barrel, as the oracle's transform log shows
(1984.219, 1131.845, 34.289).
Crafted sw14 z3 (AmericaSuperWeapon + ChinaInfantry vs GLAStealth +
ChinaTank, Golden Oasis, seed 14103): 15582 -> none (match to its
end, 25000 frames); z1, z2 and z5 still match. Test:
`continuous_fire_model_conditions.rs`
`continuous_fire_sets_and_clears_its_model_conditions`.

### Note 448

A visible payload is fired through any projectile module; braking holds z only for projectiles; a failed enter keeps its goal.
(1) `DeliverPayloadAIUpdate`'s DeliveringState asks every behavior
module of a visible payload for `getProjectileUpdateInterface()`
whatever its KindOf (`ea-DeliverPayloadAIUpdate.cpp:858-872`); the
port also required KINDOF_PROJECTILE, so ShockWave's V1FlyingBomb
was dropped as a bomb instead of fired, and `buildTransformMatrix`
leaves its matrix one ulp short of unit length (z axis 0x3F7FFFFF).
(2) `PhysicsBehavior::update` holds a braking object's z only if it
is `isKindOf(KINDOF_PROJECTILE)`, and `m_pui` comes from `getPui`,
which needs that kind too (`ea-PhysicsUpdate.cpp:673-687`,
`:240-252`); a dying V1FlyingBomb fell to the ground (25.0) a frame
earlier than the port's 25.49. (3)
`AIUpdateInterface::privateEnter` sets the machine's goal object
before `AI_ENTER` checks the capacity
(`ea-AIStates.cpp:6221-6230`); a full transport fails only
`onEnter`, and a temporary `AI_MOVE_TO` kept through `clear()`
heads for it (`AIMoveToState::update`, `:2091-2096`). The port kept
the enter goal only in its Enter state, so infantry sent to a full
Troop Crawler repathed to their old goals. Crafted b1-salvage-bot
15820 and b4-stealth-bot-urban 10222 -> match. Tests:
`a_delivered_missile_payload_without_the_projectile_kind_is_fired`,
`a_braking_missile_without_the_projectile_kind_still_moves_in_z`,
`an_enter_that_finds_the_transport_full_keeps_it_as_the_goal_object`.

### Note 450

A hive's slave given the hive's damage takes the hive's shock wave.
`HiveStructureBody::attemptDamage` hands a propagated hit to the
slave closest to the shooter with
`slave->attemptDamage(damageInfo)`, which is
`Object::attemptDamage` (`Object.cpp:1911-1951`): the slave's body
takes the damage, then the shock wave pushes the slave with
`applyShock`, spins it (`applyRandomRotation`, nothing for a
stick-to-ground body) and stuns it. The vector is the one
`dealDamageInternal` measured to the hive, and the hive's own
`attemptDamage` still applies it to the hive afterwards. The port
gave the slave only the body damage, so its physics was never
woken. The weapon's damage loop now leaves the shock wave with the
damage for the first body it reaches (port-only transient
`ObjectList::pending_shockwave`, never saved), and the hive applies
it to the slave after the slave's body. ShockWave a4: a nuke's
shock wave on a Stinger site at 20923 woke its soldier's physics in
retail. Test:
`a_hive_slave_given_the_damage_takes_the_hive_shock_wave`
(shockwave_source.rs).

### Note 463

A turret rider turns about the last draw module's pivot.
`Object::getSingleLogicalBonePositionOnTurret` (`Object.cpp:6033`)
takes the turret position from
`Drawable::getProjectileLaunchOffset` with no launch transform.
Every `W3DModelDraw::getProjectileLaunchOffset` then returns false
(`W3DModelDraw.cpp:3253-3399`), so the drawable asks every draw
module, and each one with a best state zeroes `turretRotPos` and
sets it from its own state's turret angle bone plus the attach-bone
offset. The last module's answer stands; the fire-point bone itself
is still the first module's that has it
(`Drawable::getPristineBonePositions`). ShockWave's Emperor
(`Tank_ChinaTankEmperor`) has a second module,
`ModuleTag_ArtArmor01`, whose NONE state names no turret bone, so
its `PassengersInTurret` gattling rider turns about the model's
origin. The port used the turret bone of the module holding the
fire point, (-5.85, 0, 8.31), so once the turret turned the rider
sat about 0.2 off. Checks: sw18craft c4-destruction-quit-3v3 16202
now matches (c1-c3 and c5-c8 match); sw15craft
a4-irondragon-4v4-long still matches. Test:
`overlord_turret_riders::a_last_draw_module_without_a_turret_bone_turns_riders_about_the_origin`.

### Note 513

Sticky-bomb tilt and the wave guide are unreachable in shipped maps.
Findings: forkSW47 (no code change).

- The only tilt-sensitive sticky-bomb site is `set_boobytrapped` (script actions
  NAMED/TEAM_SET_BOOBYTRAPPED), which transforms the perimeter offset by the target's
  orientation. Unit abilities (charges, TNT) use `place_on_target`: target position
  plus OffsetZ, no transform. Decompressing every ZH and ShockWave map shows only
  MD_CHI05, MD_USA04 and ShockWave GC_DemolitionGeneral use the script actions, all
  on frame 0 against upright structures (pure Z rotation), and those missions already
  match retail.
- No shipped map has a `WaveGuide1` waypoint, so `WaveGuideUpdate` never runs.
- Both are reachable only on custom maps, so they are closed without oracle checks.
