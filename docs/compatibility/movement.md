# Locomotors and physics

Locomotors, the physics behaviour, braking, bouncing and turning.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 18

`PhysicsBehavior` (and `RailroadBehavior`) constructors call
`setWakeFrame(UPDATE_SLEEP_NONE)` (`reference/ea-PhysicsUpdate.cpp:72,234-236`),
so a new object's physics first runs on the next frame rather than at
its creation frame's priority, which otherwise reorders the sleepy
update heap under a factory's production update. Movement uses the
x87 `Sin`/`Cos` (double precision rounded once to `Real`) in
`Thing::getUnitDirectionVector2D`, the physics rotations and
`Locomotor::locoUpdate_moveTowardsAngle`, whose
`desiredPos += Cos(goalAngle) * 1000.0f` is one extended-precision
multiply-add rounded once (`reference/ea-Locomotor.cpp:871-921`).
`!Golden Replay #1` then matches its recorded CRCs at frames 100 to 400;
frame 500 differs in the transforms of wheeled dozers. These trig
helpers use the platform `f64` sine and cosine; a platform-independent
implementation is still needed for cross-platform determinism.

### Note 49

`PhysicsBehavior::handleBounce` reads the object's stored transform,
which is still the previous frame's while the update spins its local
matrix, and rights it with `setAngles(yaw, 0, roll)`, built as
`In_Place_Pre_Rotate_X(-roll)`, `_Y(0)`, `_Z(yaw)`
(`community-PhysicsUpdate.cpp` 500-550, `ea-PhysicsUpdate.cpp`
1082-1093). The update writes its local matrix back unless the bounce
produced a force, so the righting is discarded on zero-force bounces.
`m_originalAllowBounce` is never assigned and the pool zeroes it, so the
first zero-force ground contact clears `ALLOW_BOUNCE`. Golden's debris
matches the oracle bit for bit from frame 1594 to 1686, and Golden
matches its recorded CRCs through frame 1900.

### Note 67

The locomotor measures a unit's height above the surface with
`getLayerHeight(x, y, obj->getLayer())` (`ea-Locomotor.cpp` 1022-1029),
and `Object::isAboveTerrain` goes through `calculateHeightAboveTerrain`,
which resolves the object's layer too (`ea-Object.cpp` 2775-2782). On a
bridge this is the clipped bridge height, not the ground beneath. The
port uses it for the locomotor height, the physics airborne checks, the
airborne-target height, the `WINGS` maintain-position check and the
enter state's above-terrain checks. Kana's bulldozer 332 otherwise looks
airborne on a bridge at frame 2808 and skips its final small rotation.

### Note 72

`PhysicsBehavior::update` does not integrate a braking projectile's
velocity at all; only a braking non-projectile still moves in z
(`ea-PhysicsUpdate.cpp` 673-687), as the locomotor's braking cheat moves
a projectile straight to its goal. In `05-01-50` the TunnelDefender
missiles 504 and 505 otherwise sink by their z velocity from frames 3279
and 3280 and detonate at 3281 instead of the oracle's 3283.
`tools/retail_per_frame_crc.sh` produces the oracle's per-frame object
CRCs that showed it.

### Note 78

`PhysicsBehavior::onCollide` computes the 3-D distance squared as
`sqr(delta.z) + sqr(delta.y) + sqr(delta.x)`, although the source writes
the x term first (`ea-PhysicsUpdate.cpp` 1308). The oracle build loads
and squares z and y, adds them, then adds the square of x
(`0x5a6e62`-`0x5a6e8c`), and the final grouping decides the low bit. In
`12-11-35`, debris 237 against 234 at frame 3186 gets the retail
distance `3F9B18A4`, and the replay matches its recorded CRCs through
frame 4000.

### Note 92

The locomotors' motive forces (`accelForce = mass·acceleration`, the
clamp `mass·speedDelta`, the Z behaviour and the stuck correction), the
missile launch and payload delivery forces, and `applyMotiveForce`'s
division all take `PhysicsBehavior::getMass`, which adds the contained
items' mass. A combat bike carries its rider's mass, so its first motive
acceleration rounds differently; the oracle's pivot amounts showed the
turn rate scaled by a forward speed a few ULP slower (15-07-24 bike 292,
frames 3193-3197).

### Note 123

`setLocomotorGoalNone` is virtual, and `JetAIUpdate`'s override aims a
jet that is taking off or landing on its air locomotors, and may not
circle, 1000 units ahead instead. Every place that drops the goal goes
through it: `destroyPath`, a completed move, the idle and dead
states. Entering its takeoff path destroys the old one, so the jet
rolls on the frame its pause ends. 00-41-30's Raptor 566 left a frame
late at 4570; the replay now matches its recorded CRCs through frame
4600.

### Note 165

`PhysicsBehavior::onCollide` with the ground (`other == NULL`) passes
the collision to a contained object's container
(`ea-PhysicsUpdate.cpp:1179-1187`). A parachute's rider hangs below
the chute, so its physics lands first: when `WAS_AIRBORNE_LAST_FRAME`
is set and it is no longer above the terrain
(`ea-PhysicsUpdate.cpp:846-855`), the rider's `Object::onCollide`
reaches the chute's. `ParachuteContain::onCollide` then removes the
rider and kills the chute (`ea-ParachuteContain.cpp:682-696`). Each
`Object::onCollide` stops when its object has
`OBJECT_STATUS_NO_COLLISIONS`, and an opened chute with a rider
clears that flag on both. The port acted only when the chute itself
landed. In 05-01-50, retail killed LargeParachute 975 at frame 7893
while the chute was still about 14.8 high; the port kept it falling.
The replay's first recorded mismatch moves from 7900 to 8100.

### Note 173

A flung slow death turns the body with
`physics->setAngles(orientation, 0, 0)` (`ea-SlowDeathBehavior.cpp`
308-309), not `setOrientation`. `setAngles` sets a whole new transform:
an identity at the object's position, then `In_Place_Pre_Rotate_X(-0)`,
`_Y(0)` and `_Z(yaw)` (`ea-PhysicsUpdate.cpp:1082-1093`). Those
pre-rotations leave a negative zero in the z column when the yaw faces
backwards (row 0 when its sine is positive, row 1 when negative), and
the transform CRC sees the sign. The port used `setOrientation`, whose
cross products keep both zeros positive. In `05-01-50` a tunnel
defender, 1060, was flung at frame 8199 with a yaw of about -1.85, and
its row 1, column 2 was `-0` in retail and `+0` in the port. The
replay's first recorded mismatch moves from 8200 to 8700.

### Note 189

`Locomotor::moveTowardsPositionTreads` sets `m_brakingFactor =
slowDownDist/onPathDistToGoal` while braking
(`ea-Locomotor.cpp:1231-1235`). When a tank stops exactly on its goal,
both are zero, so the factor becomes NaN and stays NaN on the
locomotor. The next time the tank brakes outside that branch,
`-m_brakingFactor*getBraking()` is a NaN acceleration force. Every
locomotor then clamps it with `if (fabs(accelForce) >
fabs(maxForceNeeded)) accelForce = maxForceNeeded;`
(`ea-Locomotor.cpp:1266, 1505, 1696, 1829, 2416, 2577`). That
compiles to `fcompp` of |maxForceNeeded| against |accelForce| and
`test ah,0x1`, which also takes the branch when the compare is
unordered (0x605e23 and, for `moveTowardsPositionOther`, 0x608f26 in
the community build; the same in the build that tracks the
recordings). So a NaN force becomes the finite `maxForceNeeded`. The
port's `>` was false for NaN and kept it, and
`PhysicsBehavior::applyMotiveForce` added it. Retail's `applyForce`
would drop a NaN force anyway (`ea-PhysicsUpdate.cpp:324-327`); the
port now does that too, while still marking the object motive. In
00-03-45 Scorpion 942, which had stopped on its goal at frame 4334,
braked at frame 9905. The port moved it to a NaN position, so it
went off the map and froze. Retail slowed it down. The replay's
first recorded mismatch moves from 10000 to 11100.

### Note 209

`Locomotor::locoUpdate_moveTowardsPosition` sets `IS_BRAKING` when
the straight distance to the goal is more than twice the on-path
distance, and only then takes its blocked branch, whose
`rotateObjAroundLocoPivot` reads the flag: a braking locomotor turns
in place, not around its pivot
(`reference/ea-Locomotor.cpp:1004-1059, 2145`). The port's blocked
branch passed a copy of the locomotor taken before the distance
check, so a blocked unit that had just started braking still swung
around its pivot and moved. In 00-41-30, Listening Outpost 2869 was
blocked 15.7 from its goal with 0.49 left on its path at frame
12847. Retail turned it where it stood; the port pivoted it, and its
transform (with those of the three Tank Hunters inside) differed in
the rng oracle's per-frame object CRCs from frame 12848, the RNG
logs and debug lines still matching. Forcing an in-place turn there
gave retail's transform CRC, and with the fix the port matches the
oracle on every frame from 12800 to 12905. The blocked branch now
reads the locomotor after the check. 00-41-30's first recorded
mismatch moves from 12900 to 14500; the other replays are unchanged.

### Note 229

`changeVisualDisguise` calls `PhysicsBehavior::resetDynamicPhysics`
when the disguise comes off as well as when it goes on
(`reference/ea-StealthUpdate.cpp:1009,1064`). The reveal branch does
not keep the drawable `newDrawable` returns and tests the pointer to
the one it has just destroyed, which is not NULL, so its body runs.
The port only stopped the physics for a new disguise. In the Golden
replay Bomb Truck 2193, driving, reached the half point of its reveal
at frame 16535 and lost its velocity in retail. With this and note
226 the replay's first recorded mismatch moves from 16600 to 17800.

### Note 334

An airborne locomotor target takes its height from the cached
`getHeightAboveTerrain()` (reference/ea-AIUpdate.cpp:2299-2303).
`finish_locomotor` (ai/moving/locomotor.rs) and the goal-None branch of
`do_locomotor` (ai.rs) now use the cache. `MissileAIUpdate::update`
calls `setLayer` after it (ea-MissileAIUpdate.cpp:742-746), and
`setLayer` keeps the cache, so physics on the next frame still measures
from the old layer. In g6, missile 2643 changed layer at 8500; at 8501
the port's height of 0.44 above the bridge layer applied 2D friction
where retail used the cached height and did not, so retail's vel_y at
8502 was BFC33E80 against the port's BFC33E7F. There is no unit test: a
synthetic missile flight crossing a deck at the right height was hard
to build, and the replay is the evidence.

### Note 347

`PhysicsBehavior::resetDynamicPhysics` ends with
`setWakeFrame(getObject(), calcSleepTime())` under SLEEPY_PHYSICS
(reference/community-PhysicsUpdate.cpp:420-436). The port only zeroed
the motion, so a unit whose physics had gone to sleep at rest on the
ground stayed asleep after the reset. `AIRappelState::onEnter` resets
the rappeller's physics. In Golden Replay #1, Ranger 57943 leaves
Chinook 31978 on its rope at 132267, and retail's gravity moves it from
132269. The port's Ranger hung at the top of the rope, so the CRC at
132300 differed. `physics::reset_dynamic_physics` (physics.rs) now
wakes or sleeps the module from `calc_sleep_time`, which the update's
tail shares. Every caller gets the wake: rappel, delivery, disguise and
special-ability facing. Golden's first mismatch moves from computed
132300 (recorded 132327) to computed 136500 (recorded 136524). Test:
`a_rappeller_asleep_at_rest_wakes_to_fall` (combat_drop_fallback.rs).

### Note 401

A map's Locomotor block changes every locomotor of that type.
`Locomotor::m_template` is a `LocomotorTemplateOverride`, and every
read goes through `friend_getFinalOverride()`
(`reference/ea-Locomotor.h:438`). So a `map.ini` override, read
under `INI_LOAD_CREATE_OVERRIDES` (community `GameLogic.cpp:2496`,
`:2506`; `ea-Locomotor.cpp:587-638`), reaches locomotors that
already exist and any made later. In 1.04 the parse is at 0x604ad0,
and the getter it uses is at 0x526210. The port loads its stores
afresh for each game, so it reads the override into the stored
template in place, as it already does for special powers and
crates. Before this fix the port copied the template under a new
key and dropped it. As a result MD_USA01's CINE combat bike turned
1.2 times as far as retail's at its first pivot. MD_USA01 now first
differs at frame 181, not frame 4. Stock maps with a Locomotor
override in `map.ini`: GC_ChinaBoss (6), MD_GLA02 (1),
MD_GLA02_CINE (1), MD_GLA05 (3), MD_USA01 (3), MD_USA01_CINE (2),
MD_USA02 (1), and the skirmish map Hovercraft (2).

### Note 410

A changed current locomotor has its group recompute its speed.
`chooseGoodLocomotorFromCurrentSet` calls
`getGroup()->recomputeGroupSpeed()` when the locomotor changes
(`ea-AIUpdate.cpp:857-891`), and `chooseLocomotorSetExplicit` empties
`m_curLocomotor`, so a new set always counts as a change. The port
never marked the group, so GC_DemolitionGeneral's group 1 `m_dirty`
differed at frame 208. The port compares locomotor indexes, which is
equivalent within one set. Set changes now report a change through
`AiState::choose_locomotor_set_noting_change` and the callers mark the
group (`ObjectList::recompute_group_speed_of`). This touches skirmish
AI paths (mob members, panic, jets, chinooks, bikes, upgrades).

### Note 502

A stunned object killed by its bounce dies upside down where it was.
Patch: forkSW43.patch (fc134274).

- `PhysicsBehavior::handleBounce` rights a falling object with `setAngles(yaw,
  0, roll)`. The roll is 0 when its z axis points up and PI when it does not.
  `setAngles` writes the object's own matrix at the position the object still
  has (`getPosition`), and this happens before `testStunnedUnitForDestruction`
  (`reference/ea-PhysicsUpdate.cpp:528-540`). A stunned object killed by that
  test therefore dies with the rolled matrix, and its die modules read that
  matrix. One example is a `CreateObjectDie` whose creation list uses
  `LIKE_EXISTING`, such as ShockWave's
  `OCL_InfantryEmergingFromTransportInvulnerability` on the Overlord, Technical,
  Battle Bus and Humvee. The port kept the righted matrix in a local, so the
  killed object still had last frame's tilted matrix. The update's final
  `setTransformMatrix` overwrites the matrix either way, so only the die
  modules see the difference.
- ShockWave batch 20 e3 (fortress [gen], observer 4v3): a ShockWave Overlord
  (889232) was thrown nearly on its end and was still stunned when it hit the
  ground. Its `InfantryEmergingFromTransportInvulnerabilityObject` (913571) now
  copies retail's rolled matrix (the oracle's XF hook logs
  `3F4EFA8A 3F16A6C0 335CF645 ...`). The first mismatch at 34743 is gone: e3
  now matches the oracle to its end, so ShockWave batch 20 is 8/8.
- Test: `a_stunned_object_killed_by_its_bounce_dies_rolled_upside_down_where_it_was`
  (crates/logic/tests/pools/pool_physics.rs).
