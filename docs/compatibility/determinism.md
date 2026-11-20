# Floating point and evaluation order

Where retail's compiled arithmetic differs from what the source suggests: x87
precision, extended intermediates, summation order, folded constants and
signed zeros. Read this before touching any logic arithmetic.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 19

`HeightMap` triangle interpolation is evaluated as the compiled
retail build does, `(correctionA + correctionB) + base`
(`reference/ea-BaseHeightMap.cpp:935,941`), and map objects at angle
`-0.0` keep `setOrientation`'s `+0.0` off-diagonal terms. These fix the
remaining one-ULP static map-object transforms on the corpus except the
terrain-slope-aligned `GLATrap`s and one bridge. `replay` with
`OXIDE_HOUR_REPLAY_CRC_EVERY_FRAME=1` computes the logic CRC on every
frame; patching a replay copy's `C=` interval to 1 makes the oracle build
log per-frame object CRCs to compare against it.

### Note 20

`Locomotor::rotateObjAroundLocoPivot`'s pivot branch computes
`stdAngleDiff(atan2(dy, dx), angle)` inline under the game's 24-bit x87
precision control (`reference/ea-GameLogic.cpp:203-218`), so the
unrounded `atan2` result is subtracted and rounded once
(`reference/ea-Locomotor.cpp:2137-2223`, `reference/ea-GameCommon.h:489-493`).
With it the wheeled dozers' pivot turns match the oracle's raw-bit log;
Kana matches its recorded CRCs at frames 100 and 200, and
`!Golden Replay #1` from 100 to 600.

### Note 21

The non-pivot turn uses the same once-rounded `atan2` difference, and
`locoUpdate_moveTowardsAngle`'s synthetic point takes the extended
`Cos`/`Sin` results with two `Real` roundings (multiply, then add),
matching the oracle's raw-bit `towardsAngle` and `rotate` lines
(`reference/ea-Trig.cpp:1640-1656`). `!Golden Replay #1` matches its
recorded CRCs from frame 100 through 1100; frame 1200 differs where a
`SupW_AmericaVehicleChinook` heads for a different path point. One
oracle `amount` at an exact `f32` midpoint (Golden frame 480) differs in
its last bit because x87 `fpatan`'s extended residual is not reproduced;
it does not reach any CRC.

### Note 24

Name keys are allocated in first-use order
(`reference/ea-NameKeyGenerator.cpp:126-146`), so the engine's code
registrations before the INI stores shift every later id: the
file-existence cache names, `TheFunctionLexicon`'s window, input,
init, update, shutdown and draw handlers, and the decorated module
factory names, created before `TheRankInfoStore`
(`reference/ea-GameEngine.cpp:446-448`); then the stock mapped images,
which `TheGameClient` loads after `TheUpgradeCenter`
(`reference/ea-Image.cpp:231-259`). The port's key ids now match the
oracle's `createNameKey` log through 3674, including retail's asserted
`DefaultUpgrade` 2265, so recorded `MSG_QUEUE_UPGRADE` keys resolve.
The oracle's lowercase lookup stores lowercased names where retail
1.04 stores them as written; only the ids reach the game. From 3675 the
order still differs: window-layout control names and the script
condition and action names come earlier in retail.
`!Golden Replay #1` matches its recorded CRCs through frame 1500.

### Note 29

`INI::scanPercentToReal` is written `value / 100.0f`, but the retail
binary multiplies by the `Real` constant `0.01f`: the oracle logs
`HealthBonus_Veteran = 120%` as `0x3F999999` (`120 * 0.01f`), where a true
division gives `0x3F99999A`. The port's scanner multiplies, and the INI
fixture generator compiles that one expression as the multiply.

### Note 34

Retail's VC6 build computes trig with the x87 `FPATAN`, `FSIN`,
`FCOS` and `FSQRT` instructions, and the 24-bit precision control
rounds only `FADD`, `FSUB`, `FMUL`, `FDIV` and `FSQRT`; the
transcendental instructions keep their 64-bit significand until the
result is stored as a float. The port's logic no longer calls the host
libm: `engine-core` `fast_math` provides deterministic `x87_atan2`,
`x87_sin`, `x87_cos`, `x87_sin_cos`, `x87_acos` and `x87_hypot`, evaluated
in double-double arithmetic and rounded to the x87 64-bit significand,
so the results no
longer depend on the host (a bridge angle in `w61_transform_crc` used
to differ by one ULP on Linux CI). `00-31-22` now matches its recorded
CRCs through frame 1300.

### Note 39

`Locomotor::moveTowardsPositionLegs` computes
`fabs(relAngle) / QUARTERPI`; the retail binary evaluates this
constant divide as a multiply by its reciprocal (`00-31-22` object
889, frame 1301: `rel` `BEFF6C7A` gives `coeff` `3F229B98`, where a
divide gives `3F229B99`).

### Note 43

The VC6 build inlines `Matrix3D` rotations, and where it keeps the
`FSIN`/`FCOS` results depends on the call site. In
`ToppleUpdate::update` the disassembly of the oracle build shows the
`fcos` result stored to a 32-bit float while the `fsin` result stays on
the x87 stack for the products; in `PhysicsBehavior::update`'s
`Rotate_X/Y/Z` both stay extended, and every product and sum is
rounded to `Real` by the 24-bit precision control. The port evaluates
each site that way (oracle matrices for a toppling tree in `00-31-22`
and debris in Golden match bit for bit). Golden now matches its
recorded CRCs through frame 1600.

### Note 48

The ground normal's vertical interpolation is evaluated in `Real` as
`left * (1 - fy) + fy * right`, left to right; a mixed double form
differs in the last bit for some samples, which tilted the mines in
entry 46. `00-41-30` matches its recorded CRCs through frame 2200.

### Note 53

`REAL_TO_INT_CEIL(x)` is `fast_float2long_round(fast_float_ceil(x))`,
and `fast_float_ceil` adds the largest float below one (`0x3F7FFFFF`) to
a non-negative value and truncates (`ea-BaseType.h` 222-243). An exact
whole value above about eight therefore rounds up to the next integer:
a 20-point kill with modifier 1.0 awards 21 skill points, as the oracle
build's `addSkillPoints` log shows in `05-01-50` at frame 3185. The port
uses one shared helper wherever retail uses the macro (skill points,
script timers and counters, delivery re-entry, delayed weapon damage,
bounties, minefields); sites where retail calls `ceilf` or `ceil` keep
the standard ceiling. `05-01-50` matches its recorded CRCs through
frame 3200.

### Note 65

`GameLogic::registerObject` puts each object at the front of `m_objList`
(`ea-GameLogic.cpp` 3887-3892) and `GameLogic::getCRC` walks that list
(4054-4059). A payload made by its container's `onObjectCreated`
registers before the container, so it comes after it in the list
although its ID is higher: `OverlordContain::createPayload` makes the
`AmericaTankAvengerLaserTurret` while the Avenger is being constructed
(`ea-OverlordContain.cpp` 112-146). The port walks its registration
order in reverse rather than the object vector. In `00-41-30` the
oracle lists object 504 (the tank) before 505 (its turret) at frame
2600, and the replay matches its recorded CRCs through frame 2700.

### Note 74

`Vector3::Normalize` scales by `WWMath::Inv_Sqrt(len2)`
(`ea-vector3.h` 417-428), the fast inverse square root of `wwmath.h`,
not `1 / sqrt`. The port's projectile normalisation uses the same
approximation; in `05-01-50` it makes missiles 517 and 518's transforms
match the oracle's per-frame CRCs at frames 3396-3398.

### Note 76

`tryToRotateVector3D` builds its rotation from the x87 `FSIN`/`FCOS`
results still on the stack (`ea-Locomotor.cpp` 115-173; oracle build
`0x607eb9`-`0x607f96`): under the 24-bit precision control each
product and sum rounds to `Real`, but the 64-bit trigonometric values
enter the first multiplies unrounded (`x*x + (1-x*x)*cos`,
`(1-cos)*y*x`, `z*sin`). Its dot product adds the z and y products
before x, and `Matrix3D::Rotate_Vector` adds the z and x products before
y (`0x607d2a`-`0x607d3e`, `0x8b7150`). The port follows that sequence;
in `05-01-50` missiles 517 and 518 match the oracle's frame-3399 and
frame-3400 transform bits, and the replay matches its recorded CRCs
through frame 5100.

### Note 83

`Matrix3D::Rotate_Vector` (0x8b7150) does not associate its rows alike:
rows 1 and 2 are `(R·2·vz + R·0·vx) + R·1·vy`, row 0 is
`(R02·vz + R01·vy) + R00·vx`. `tryToRotateVector3D` uses it for a
thrust locomotor's turn. With row 0 associated as the others, Kana's
missile 413 has its x axis one ulp low at frame 3517.
`NeutronMissileUpdate::doAttack` calls the same function. The
out-of-line `Vector3::Normalize` (0x42eaa0) adds (x² + y²) + z², while
copies inlined into `tryToRotateVector3D` add z² + y² before x²;
`moveTowardsPositionThrust` normalizes its thrust direction with the
out-of-line one (`call 0x42eaa0` at 0x6078d6).

### Note 85

`makeAlignToNormalMatrix` (0x4ea430) normalizes the x axis with the
slope term it has just computed squared first, (z² + y²) + x²
(0x4ea499-0x4ea4b1), and the y axis x first. `MinefieldBehavior::setScootParms`
puts a scooting mine at its start, and on the ground at its end, with
`Thing::setPosition`, which aligns a STICK_TO_TERRAIN_SLOPE object on the
slope there; the port moved the mine without re-aligning it, keeping the
slope of the point it was made at. With both, 00-41-30's China mines
match retail on every frame from 3700 to 3800 and the replay matches its
recorded CRCs through frame 4100.

### Note 86

`Matrix3D::mul` (0x443070) and the product inlined into
`Thing::convertBonePosToWorldPos` (0x55cdc0) add row 0's first and third
products before the second and rows 1 and 2's second and third before
the first; `Matrix3D::postMul` (0x5e8df0) adds row 0 column 0 in order,
row 0 columns 1 and 2 and rows 1 and 2 second and third first, and row 0
column 3 first and third first. `Weapon::calcProjectileLaunchPosition`
uses all three. `MissileAIUpdate::projectileFireAtObjectOrPosition`'s
second inlined `Normalize`, after raising z, adds z² last.

### Note 89

D3DX chooses `D3DXVec4Transform` by processor; on any SSE machine it is
`sse_D3DXVec4Transform` (0x8de730), which sums
`(x·row0 + y·row1) + (z·row2 + w·row3)` in single precision.
`BezFwdIterator::start` (0x7ca930) then sets
`dq = (c·d + b·d²) + a·d³`, `ddq = 2·(b·d²) + (a·d³)·6` and
`dddq = (a·d³)·6`. A dumb projectile's victim-following path shift uses
`Coord3D::normalize` (divide by the square root).

### Note 96

A braking projectile's 3-D distance is summed as `(dz² + dx²) + dy²`
(`0x60590b-0x60591d`). `dz` comes from the position before the move
(`reference/ea-Locomotor.cpp:1004-1006`).
`getVelocityMagnitude` sums `(z² + y²) + x²`, both out of line
(`0x5a66c0`) and inlined in `onCollide`. `getAerodynamicFriction` adds
the extra friction and clamps it to [0, 0.99]. This adds 0.5
(ultra-accurate) to the air friction of a flyer without
`Apply2DFrictionWhenAirborne`. The test Chinooks' `Rotor` now sets that
flag, as the retail `ChinookLocomotor` does. A copy of the oracle
logging physics velocity in place of the transform showed that the
missile velocities matched, so the fault lay in the distance. With
these changes 15-07-24's full logic CRC matches every frame through
5000, and its first recorded mismatch moves from 4000 to 5100.

### Note 97

More three-term sums follow the compiled order:
- `getForwardSpeed3D` sums z, y, then x, for both the speed and the
  dot (0x5a6792-0x5a67b8).
- The thrust braking target check sums `z² + y² + x²` (0x6079a6).
- The missile's no-turn distance sums `(z² + y²) + x²` (0x6a51ed).
  So does the neutron missile's (0x6a6981).
- `projectileHandleCollision`'s height check sums `(y² + z²) + x²`
  (0x6a48e8).
- The neutron missile's straight-down speed sums `(z² + x²) + y²`
  (0x6a68c8).

A Haiku sweep found these candidates, and each was checked against
the disassembly. No corpus first-mismatch moves.

### Note 102

Precision control rounds the x87 arithmetic to `Real` but not `FSIN`
and `FCOS`. `AISkirmishPlayer::buildAIBaseDefenseStructure` keeps both
on the stack and multiplies the offset by them there
(`0x76f042`, `0x76f07f`-`0x76f0a7`), so each product takes the extended
sine and cosine; `adjustBuildList` stores them to `Real` first
(`0x76fdde`, `0x76fde4`) and keeps the rounded values. A script-built
ChinaPowerPlant in `00-03-45` was one ULP off in Y; the replay's
first recorded mismatch moves from 2100 to 2500. The retail `Sin` and
`Cos` (`0x8cc040`, `0x8cc050`) are `flds; fsin; ret`, so every caller
that multiplies the returned value before storing it does the same.
`fast_math::x87_sin_cos_ext` and `x87_mul_ext` model those callers, each
checked in the disassembly: `PartitionManager::tryPosition` (and its
network-start and build-assistant copies), `DeliverPayloadNugget::create`
(which also folds `dx*c + dy*-s + dx` into `dx*(c + 1) - s*dy`), the
weapon scatter, `maintainCurrentPositionWings`, the rappel start,
parking places and flight decks, minefield rings, container scatter,
`GarrisonContain::exitObjectViaDoor`, the `SlavedUpdate` wander and
guard points, `getHelicopterOffset`, `Matrix3D::Rotate_X` (`0x8b77e0`),
the cosine in `moveObjectsForConstruction` and
`isLocationClearOfObjects`, and the sine in `flattenTerrain`, which also
sums two box corners in its own order. Callers that store the value
first (topple direction, countermeasure volleys, `doRectFill`,
`iterateFootprint`, helicopter slow death) keep the rounded sine and
cosine. Still to do from the same audit: the structure-topple crush and
damage lines, `classifyFence` steps, `get2DBounds`, `isPointOnWall`, the
rectangle-collision helpers, the particle uplink swath and slow-death
rotations.

_Later: note 183 corrects which sine and cosine stay extended in this placement._

### Note 103

Pristine bones follow the compiled `HTreeClass` updates.
`Matrix3D::Multiply` (`0x8b7b40`) groups each row's sums as
`Matrix3D::mul` does, `Anim_Update` (`0x842680`) inlines the motion's
translate with the z and y products added before the x one
(`0x84277a`-`0x8427e3`), and turns the pivot with the out-of-line
`postMul` (`0x5e8df0`). `AdaptiveDeltaMotionChannelClass::Get_QuatVector`
always slerps towards the next frame, even with a ratio of 0
(`motchan.cpp:1245-1272`); raw channels at a whole frame return the
stored quaternion (`HRawAnimClass::Get_Orientation`, `0x8948d0`).

### Note 106

`classifyFence` and `internal_classifyObjectFootprint` store the
cosine as a `Real` but multiply the half-cell step by the extended
sine (`0x4fa296`-`0x4fa2bd`, `0x4fa9fa`-`0x4faa26`), and compute every
cell index as `(x + 0.5f) * 0.1f`, the compiler's reciprocal of the
divide by `PATHFIND_CELL_SIZE_F` (`0x948c0c`). Every other pathfinder
divide by the cell size compiles the same way: `worldToCell`
(`0x4fe3dd`), `allocateCells`, `classifyCells`, `isPointOnWall`,
`newMap`, `processPathfindQueue`, `clip`, `updateGoal`, the circle
footprint, the inlined `getRadiusAndCenter` (`0x507305`) and
`validMovementPosition`. Divides by the cell size outside the
pathfinder keep the divide until their compiled code is checked.

### Note 108

`TurretAIAimTurretState::update` divides the pitch's `v.z` by a
`v.length()` that adds y² and z² before x² (`0x77ff7a`-`0x77ff91`);
the length tested against zero and the ground pitch's length add x²
and y² first. Kana's first Dragon tank flame projectile, 421, otherwise
leaves one ulp off at frame 3538, and Kana matches its recorded CRCs
through frame 4800.

### Note 113

`ToppleUpdate::onCollide` topples at the crusher's `vel.length()`,
inlined as (y² + z²) + x² (`0x6bf0e0`-`0x6bf0fc`). With x² first,
00-41-30's TreePalm03 394 started two ulps slow, which showed after its
bounce at frame 4197; the replay now matches its recorded CRCs through
frame 4400.

### Note 141

`AIMoveToState::update` leads a missile's moving target by
`(0.5*delta.length()) * goalSpeed / mySpeed`, double arithmetic in
the source. The game runs the x87 at 24-bit precision, so every step
rounds to `Real`. Replay 12-11-35's missile 602 leads 41B303A9 at
frame 5730, not the double result's 41B303AA.

### Note 143

`Locomotor::maintainCurrentPosition` circles a hovering aircraft by
`angleTowardMaintainPos = atan2(dy, dx)` then `+= aimDir`. The sum
adds to the `FPATAN` result still in an x87 register, so it rounds
to `Real` once rather than after each step. Replay 15-07-24's raptor
547 aims at 409FCD47 at frame 6725, not 409FCD46.

### Note 145

`calcRandomForce` (`ObjectCreationList.cpp` and
`SlowDeathBehavior.cpp`) builds its force with the out-of-line
`Matrix3D::Rotate_Z` and `Rotate_Y`, which multiply by the unrounded
`FSIN`/`FCOS` results like the physics rotations. Debris 576 in
replay 15-07-24 takes force z 4157DA98, not 4157DA99. The or16
oracle (DLL runtime) rounds the sine and agrees with the old port.
This was the "or16 artifact" in 00-31-22, Kana, 18-13-02 and 366648.

### Note 146

`JetTakeoffOrLandingState::update` ramps a jet's lift with the
distance to the runway's end, an inlined `Coord3D::length` whose
compiled sum adds z² + y² before x². Replay 00-31-22's MIG 1000
takes max lift 3DD958DA at frame 6873, not 3DD958D8.

### Note 152

`Locomotor::fixInvalidPosition` normalizes its correction by
multiplying by the length's reciprocal, not by dividing. The
velocity oracle (`generalszh-or16-vel.exe`) shows a fire wall
segment's push to the last bit only that way. With this change the
Kana replay matches all 78 CRC checks to its end at frame 8028.

_Later: superseded by note 199, which follows the rng build instead of the or16 oracle._

### Note 181

`xy_collideTest_Rect_Rect` tests each box's corners against the
other box. Retail's `rectToFourPoints` (`0x51a520`) and
`testRotatedPointsAgainstRect` (`0x51a460`) store `Cos` as a
`Real` but multiply `Sin` straight off the x87 stack: `Sin` and
`Cos` are bare `FSIN` and `FCOS` (`0x8cc040`, `0x8cc050`), whose
results precision control does not round. So `exs`, `eys` and both
products with the inverse sine take the unrounded sine. The compiled
corners also add `exs + eyc + y` and `eys + x + exc` in that order.
The port rounded the sine first. In `12-11-35` at frame 9627
Technical 584 trailed Scorpion 683 with one corner 9.4e-5, about one
ulp, inside the Scorpion's box in the port and just outside in
retail. The port reported a collision, so 584's `processCollision`
asked `needToRotate`, a `computePointOnPath` that retail never
made, and the two units' blocked state drifted from there. The port
now also logs `needToRotate`'s CRC debug line as retail does. The
replay's first recorded mismatch moves from 9700 to 11400; the
other replays are unchanged.

### Note 183

Note 102's placement in `AISkirmishPlayer::buildAIBaseDefenseStructure`
followed the community-built or8 executable, which keeps both `FSIN`
and `FCOS` on the x87 stack (`0x76f042`, `0x76f07f`-`0x76f0a7`). The
rng build, whose CRCs track the recordings longest, compiles it
differently (`0x76c8db`-`0x76c946`): `FSIN`'s result is stored to the
`Real` `s` (`fstp [esp+0x2c]`) before `FCOS` runs, and only the cosine
stays extended. So `offset.x*c` and `offset.y*c` take the extended
cosine, while `offset.y*s` and `offset.x*s` take the rounded sine. In
`05-01-50` at frame 8706 a script had player 5 place a power plant on
its right flank. With both values extended the site's y was
`0x4469D268`; retail's was `0x4469D269`, which only the rounded sine
gives. The plant appeared at frame 8860 one ulp apart in y. The
or16 oracle, also community-built, reproduces the port's value, so it
agrees with the port through frame 8930 while the recording does not.
Every other base-defense site in that replay keeps its bits, and
00-03-45, whose site note 102 fixed, still matches past it.
`05-01-50`'s first recorded mismatch moves from 8900 to 9700, and
00-31-22's from 8000 to 8500; the other replays are unchanged.

### Note 185

`CountermeasuresBehavior::launchVolley` aims each flare along the
aircraft's facing in the plane, `Vector2::Normalize`d and then
`Rotate`d by the flare's angle in the volley's arc. `Normalize`
multiplies by `WWMath::Inv_Sqrt`, which the community-built executable
inlines as the fast bit-guess and three Newton steps (`0x65a89e`-
`0x65a926`, the port's `fast_math::inv_sqrt`), and `Rotate` takes the
rounded `FCOS` and `FSIN` (`0x65a92d`-`0x65a966`). `vel.scale` also
multiplies the zero z, so a slow aircraft's negative factor makes it
-0. The port divided by the length, which for a facing a hair under
unit length kept it, while `Inv_Sqrt` gives 0x3F7FFFFF and a vector
one ulp shorter. In `00-41-30` a Raptor launched a three-flare volley
at frame 8749; the middle flare, 2206, flies straight back, and its
x position was one ulp lower than retail's from frame 8752. The
replay's first recorded mismatch moves from 8800 to 10200; the other
replays are unchanged.

### Note 186

The rng build inlines `calcRandomForce` and both of its rotations
into `ApplyRandomForceNugget::create` (`0x609a38`-`0x609ac5`).
`Rotate_Z` keeps `FSIN` and `FCOS` on the x87 stack, as the
out-of-line `Matrix3D` rotations do, but the inlined `Rotate_Y`
stores its `FSIN` result to the `Real` `s` (`fstp [esp+0x64]`) before
`FCOS` runs. Its sine products therefore take the rounded sine, and
only the cosine products stay extended, as in note 183. The
out-of-line callers keep both values extended: the generic
`CreateObject` force and `SlowDeathBehavior`'s fling (`0x65afc7`,
which calls `0x510b30`/`0x60b710`). In `15-07-24` at frame 8813 an
`ApplyRandomForce` flung Technical chassis wreck 480 with angle
`0x40998D93`, pitch `0x3FBE3326` and magnitude `0x42C6B54E`. With the
sine extended, the force's z was `0x42C5FE41`; retail's was
`0x42C5FE40`, which only the rounded sine gives. From frame 8828 the
wreck's transform z was one ulp apart. The debris it spawned at 8839
inherited the offset, and the recorded CRC at 8900 disagreed. The
same site's force at frame 6731 also changes by an ulp in z; the
other random forces in the replay keep their bits. `15-07-24`'s first
recorded mismatch moves from 8900 to 10400; the other replays are
unchanged.

### Note 199

Note 152 followed the or16 velocity oracle and normalized
`Locomotor::fixInvalidPosition`'s correction by multiplying by the
length's reciprocal. The rng build, whose CRCs track the recordings
longest, compiles the function differently (`0x6051de`-`0x6052f7`).
The correction is `getMass() * dx` times `0.2`, the folded `/ 5`.
The inlined `Coord3D::normalize` divides each component by the
length (`fdiv st,st(1)`, `0x605251`-`0x605265`), the dot adds the y
product first, and each push component is `getMass() * normalized *
root`, where the port took `normalized * (root * mass)`. Both the
division and that product order change the last bit. Note 152's Kana
push at frame 7161, `41FEA41E`, comes from the division only with
retail's product order. The port's old division used the other order
and gave `41FEA41D`, so the reciprocal looked right. In 366648 at
frame 10074, fire wall segment 4657 stood one cell into invalid
ground in x and three in y while drifting in at velocity
(`BF4FFC28`, `3E8CE28C`). Retail's push was (`BF820B52`,
`C04310FC`); the reciprocal gave (`BF820B72`, `C043112B`). Positions
agreed until the hidden velocity difference rounded x one ulp lower
at frame 10086, as the rng oracle's per-frame object CRC shows. An
unordered dot now also takes the push, as the compiled `test ah,0x1`
does. 366648's first recorded mismatch moves from 10100 to 11600,
and Kana still matches to its end; the other replays are unchanged.

### Note 207

`DumbProjectileBehavior::calcFlightPath` measures the shot with an
inlined `targetVector.Length()`. The rng build sums it as
(y² + z²) + x² (`0x659281`-`0x6592b4`), where the port took
`Coord3D::length`'s x² + y² + z². The normalize that follows already
sums z² + y² + x², and only its x and y are used. The distance scales
both inner control points, so a one-ulp difference moves the curve.
In 00-41-30, Scorpion 2803 fired `ScorpionTankShell` 2886 at frame
12408. Retail's distance was `431E874F`, and the port's was
`431E8750`. A cave in the rng build logged the shell's matrix at its
per-frame object CRC (hook `0x52b29d`). Its first flight path point
had y `4487F22A` in retail and `4487F229` in the port, and later
points stayed one or two ulps apart in y. The direction to that point
sets the shell's orientation, so its matrix differed from its first
update at 12409. The poison field it left at 12419 then stood
elsewhere. With retail's order, the port's matrices match the logged
ones from 12409 through 12418. 00-41-30's first recorded mismatch
moves from 12500 to 12900; the other replays are unchanged.
`BezierSegment::getApproximateLength` (`0x7b2660`) also sums its
lengths z² + y² + x². It only sets the number of segments through
`ceil`, and it is not changed here.

### Note 219

Retail has almost no run-time divide by a constant. A scan of every
`fdiv` with a read-only operand in the 1.04 executable finds only the
static initializers of `1.0f/30` and two script audio timers
(`ScriptEngine::isSpeechComplete`, `isAudioComplete`); everywhere else
the compiler turned `x / C` into a multiply by the rounded `float`
reciprocal, often after folding or reordering neighbouring constants.
Notes 138 and 217 found single cases. The port still divided in these
places, each now written as retail computes it:
- `BaseRegenerateUpdate::update`: `(max * percent) * 0.1f`, the heal
  rate 3 and the 30 folded into one constant (0x67d0e3).
- `RebuildHoleBehavior::update`: `(percent * (1.0f/30)) * max`
  (0x677620).
- `PropagandaTowerBehavior::effectLogic`: `(max * percent) *
  (1.0f/30)` (0x66c73a).
- `MinefieldBehavior::update` and `OverchargeBehavior::update`:
  `max * percent * (1.0f/30)` (0x678663, 0x66295a).
- `TransportContain::update`: `max * regen * SECONDS_PER_LOGICFRAME_REAL
  * 0.01f`, the frame time before the percent (0x66673e).
- `ParkingPlaceBehavior::update` and `FlightDeckBehavior::update`:
  `(SECONDS_PER_LOGICFRAME_REAL * healAmount) * 6.0f` (0x67124f,
  0x6745fd).
- `DozerActionDoActionState::update`: `max * repairRate * (1.0f/30)`
  (0x6894d5); `SlavedUpdate::doRepairLogic`: `rate * (1.0f/30)`
  (0x6afeef).
- `HelicopterSlowDeathBehavior::update`'s self spin and
  `ParticleUplinkCannonUpdate::update`'s manual drive speed:
  `* (1.0f/30)` (0x65dd6f, 0x69e069).
- `PartitionManager::tryPosition`, `Pathfinder::validMovementTerrain`,
  the object creation list's cell lookups, `TerrainLogic::
  flattenTerrain`, `createCraterInTerrain`, `isClearLineOfSight` and
  `isCliffCell`: `* 0.1f` for the cell size and `MAP_XY_FACTOR`
  (0x51f0fa, 0x4fbae2, 0x4ec51c, 0x4ed6a2, 0x41b417, 0x41b8f6);
  `flattenTerrain` multiplies by `1.6f` for `/ MAP_HEIGHT_SCALE`
  (0x4ecd13).
- `AISkirmishPlayer::adjustBuildList`: `bounds * (1.0f/3)` and
  `bounds * (2.0f/3)` (0x76fcf6); `AIPlayer::
  getPlayerSuperweaponValue` and `computeSuperweaponTarget`: `* 0.1f`
  (0x773791, 0x7734f9); `canPursue`: `ourMaxSpeed * 0.1f` (0x5cf125);
  `RailroadBehavior::onCollide`: `speed * 0.1f` (0x6ad006).
- `ScriptActions::doTeamPartialUseCommandButton`: `(size *
  percentage) * 0.01f` (0x625d23); `evaluatePlayerHasComparison
  PercentPower`: `percent * 0.01f` (0x619b5a).
- `AdaptiveDeltaMotionChannelClass`'s filter table: `i * (1.0f/240)`,
  then one multiply by the double `PI/180` (0x8aa950).

The same scan over double operands finds the source's double
literals that retail keeps unrounded: `Pathfinder::
segmentIntersectsTallBuilding` multiplies the radius by `0.98` and
compares the length with `0.1` (0x506774, 0x506790),
`Locomotor::moveTowardsPositionClimb` subtracts `0.1` (0x6070ef) and
`StructureToppleUpdate::beginStructureTopple` multiplies by `0.9`
(0x6bc7d5). The port now computes those in double before rounding.
Each difference is one unit in the last place and only for some
operands: a 100-health structure regenerating at 5% heals 0x3EFFFFFF
in retail where three times the product over 30 gives 0x3EFFFFFE.
No replay's first recorded mismatch moves; the sites are latent.

### Note 223

Two more of note 219's divides, which that note's search missed
because their divisor has a fractional part.
`Locomotor::moveTowardsPositionWheels` and `moveTowardsPositionTreads`
compute the braking distance from `actualSpeed/1.5f`; retail
multiplies by the rounded reciprocal `2.0f/3` (0x60621c, 0x605c23).
The wheels' look-ahead turn `PROJECT_FRAMES * turnFactor * turnRate /
4` is `turnFactor * turnRate * 3.75f` in retail (0x6062a2). The
distance only feeds comparisons, but those choose how hard the unit
brakes. In the Golden replay at frame 14766 sentry drone 1765, on a new
path, took a braking acceleration of (3E5FDC64, BD0A3E85) in retail
and (3E5FDC5E, BD0A3E82) in the port; two frames later its x was
43F04936 against 43F04935 (retail values from the rng build with a
transform and physics logging patch, as its CRC lines carry only a
hash). With the reciprocal the Golden replay's first recorded
mismatch moves from 14800 to 16600.

### Note 228

`ParticleUplinkCannonUpdate::update`'s automatic swath keeps more
on the x87 stack than the source shows (0x69dda3-0x69e196). The
swath's sine is multiplied by `SwathOfDeathAmplitude` before anything
rounds it to `Real`. The distance to the initial target sums
`(dz² + dy²) + dx²`. Both `Vector2::Normalize` calls are the inlined
fast inverse root (`WWMath::Inv_Sqrt`), not a divide by the length.
The angle the CRT's `acos` returns is never stored: it stays in a
register at `FPATAN`'s 64-bit significand through both negations and
into the inlined `Rotate_Z`, whose cosine is stored as a `Real` and
whose sine is multiplied by the distance while still on the stack.
(The CRT routine at 0x8eb23d keeps the caller's precision control,
so `(1 + x) * (1 - x)` and its root do round to `Real`.) The port
rounded the angle and both results to `Real` first, divided by the
lengths and summed the squares in source order. In 05-01-50 the
trail remnant left under the beam at frame 17184 (object 3302) stood
at x 451FD98E in retail and 451FD98D in the port (found by matching
the transform hash). 05-01-50's first recorded mismatch moves from
17200 to 17300.

### Note 230

The same update's next scorch and damage pulse frames are
`orbitalBirthFrame + nextFactor * (orbitalDeathFrame -
orbitalBirthFrame)` assigned to an unsigned: retail multiplies, adds
the birth frame to the product on the x87 stack (`fmul`, `fiadd`,
0x69e5db) and only then truncates, so the sum is rounded to `Real`
first. The port truncated the product and added the frame as an
integer. In 05-01-50 the cannon firing from frame 17175 to 17535 had
made 13 of its 40 pulses: 13/40 of 360 frames is 116.99999, which
the 17175 in front rounds up to 17292, where retail made the next
pulse and its trail remnant; the port made them at 17291. 05-01-50's
first recorded mismatch moves from 17300 to 18800.

### Note 234

`PhysicsBehavior::update`'s pitch damping for a `CenterOfMassOffset`
keeps `atan2`'s result on the x87 stack in retail (0x5a5149-0x5a51af
in the rng build): pi/2 less the angle (or the angle less pi/2) is
the first value rounded to `Real`, and the sine of that multiplies
the pitch rate before the product is rounded. The port rounded the
angle and the sine to `Real` first. In 12-11-35 at frame 23266 a
falling Anthrax Bomb (object 6688, `CenterOfMassOffset` 2) turned to
a rotation with BEDBFAC3 and BEF291B0 in two elements where the port
had BEDBFAC2 and BEF291B1 (retail values from the transform logging
patch); the bomb burst before the next recorded check, so no
frontier moved.

### Note 240

`Thing::getUnitDirectionVector3D` normalizes the transform's x axis
with `Vector3::Normalize`, which the retail build inlines with
`Length2` as z² + y² before x² and the fast `WWMath::Inv_Sqrt`
(`0x55c2c0` in the community build). The port divided by the exact
length. For an axis whose squared length rounds to 0x3F800001 the
fast inverse is 0x3F7FFFFD and the direction shrinks by up to three
ulps. In 00-41-30 at frame 21982 a jet's four-flare volley started
from the axis (0xBF7A8162, 0xBE5304B4, 0); `launchVolley` normalizes
the shrunken direction again and rotates it, and flare 5679's force
came out three ulps short in x. Its x position was one ulp off from
frame 21990. The Spectre gunship's exit point and the payload
deliverer's facing use the same direction. 00-41-30's first recorded
mismatch moves from 22000 to 22900, and 15-07-24's (its Patriot
missile one ulp off at frame 15349) from 15400 to 15500.

### Note 262

`Thing::setOrientation`'s folded cross products compute `x.y` as
`+0 - y.x` for every object, not only map objects: a zero sine of
either sign leaves m10 `+0` (`reference/ea-Thing.cpp:222-235`). The
port built `Sin(angle)` there, so `setOrientation(-0.0)` kept `-0`. In
`18-13-02` player 2's dozer builds war factory 14530 at frame 26802
from a `MSG_DOZER_CONSTRUCT` whose angle is `-0.0`
(`DozerAIUpdate::construct` calls `obj->setOrientation(angle)`); its
transform CRC at frame 26803 was `98B9F246` against retail's
`9879F246`, and only clearing m10's sign bit gives retail's value.
`map_object_rotation` now is `orientation_rotation`. The replay's first
recorded mismatch moves from 26900 to 28800.

### Note 266

`Locomotor::moveTowardsPositionClimb` turns the way the legs locomotor
does in retail. The `FPATAN` result is stored to `Real` for the desired
angle (`fsts` at 0x607171), but the orientation is subtracted from the
unrounded value, so the angle left to turn is rounded once. Also,
`fabs(relAngle) / QUARTERPI` multiplies by the rounded reciprocal
1.2732395 (`fmuls` at 0x6071d1). The port subtracted from the stored
angle and divided. In 00-03-45, Colonel Burton 6758 (a cliff climber)
turned BF20DCFC instead of BF20DCFB on frame 18713. Its motive force went
one ulp off retail's BD094027 BDB6E3C5 (shown by a PhysicsBehavior
logger hook in the oracle, filtered to that object). The velocity stayed
one ulp off from then on, and on frame 19795 a tied `pos += vel` rounded
its x the other way. 00-03-45's first recorded mismatch moves from 19800
to 20400.

### Note 267

`PhysicsBehavior::update` applies the pitch, roll and yaw rates with
`Rotate_X`, `Rotate_Y` and `Rotate_Z` inlined (rng build
`0x5a51b3`-`0x5a5335`): each product and sum stays in an x87 register,
which the precision control rounds to a 24-bit significand but which
keeps the extended exponent; only the `FSTP` to the matrix rounds to a
`Real`. `applyYPRDamping`'s `*=` likewise rounds the register's 24-bit
product and then stores it. The port rounded every product straight to
`f32`, which differs only once a value falls below `f32::MIN_POSITIVE`
(a second rounding into a subnormal). In 00-31-22, Gattling tank
9230's rates had decayed to about 1e-37: at 22228 `sin(pitch)·m[0][0]`
underflowed and the port's m[0][2] was 01DAF2A6 for retail's
01DAF2A7; at 22237 its subnormal roll rate damped by 0.85 was 00720BFD
for retail's 00720BFC. The b0031-rng22200 window now matches every
draw and per-frame CRC through 22304. 00-31-22's first recorded
mismatch moves from 22300 to 24100.

### Note 279

A neutron missile normalizes its heading z first.
`NeutronMissileUpdate::doAttack` normalizes the missile's forward
vector, `trueDir.Normalize()`
(`reference/ea-NeutronMissileUpdate.cpp:365-366`), before it builds
`m_accel = speed * trueDir - damping * m_vel`. Retail inlines that
`Normalize` at VA 0x6a424d, and the inlined copy sums the squares as
`z*z + y*y + x*x`. That is the reverse of `Length2`'s source order and
of the out-of-line `Vector3::Normalize` at 0x42ea50, which
`calcTransform` calls and which sums `x*x + y*y + z*z`. Each partial
sum rounds to 24 bits, so the two orders can give lengths an ulp apart.
The inverse square root is the same fast `0xbe6eb508` routine with
three Newton steps that the port's `inv_sqrt` already follows. The port
now uses a z-first `normalize_vector_inlined` for `trueDir` only.
`calcTransform`'s two normalizations keep the x-first order. In
00-31-22, NeutronMissile 18303 (player 2, launched at frame 42485)
matched retail's transform bit for bit through 42597. At 42597 the
x-first sum gave `trueDir` (3F792450, BE6B2133, 3C3FA0A1), while
retail's z-first sum gives (3F79244F, BE6B2132, 3C3FA0A0). The
velocity's y then came out C0928C40 instead of C0928C3F, so at 42598
the transform's y translation was 44266E3A where retail has 44266E3B.
That was the first logic CRC difference. The rotation and the x and z
translations still matched. Retail transforms are from the `mkxf.sh` XF
logger (frames 42590-42598); the rng draws match through the window.
Test:
`ai::missile::tests::the_neutron_missile_normalizes_its_heading_z_first`
(in `crates/logic/src/ai/missile.rs`) pins both orders' bits for that
vector. Old first mismatch: `CRC MISMATCH computed frame 42600 recorded
frame 42611 player 2 expected 4FE99BFA actual A0C10BB9` (crc checks
426). New: no mismatch; the replay runs to the end with `crc checks
554`.

### Note 281

**Neutron missile blast distance sums y², z², x².**
`NeutronMissileSlowDeathBehavior::doBlast` (1.04 at 0x65e6a9) inlines
`forceVector.length()` as `sqrt(y*y + z*z + x*x)`, not in x, y, z
order. The falloff damage `maxDamage * (1 - (dist - inner) / (outer -
inner + 0.01f))` therefore takes a distance that can differ by one f32
ulp. In 12-11-35 a neutron missile's sixth ring dealt 2138.0388
(retail) instead of 2138.0391 to GLAArmsDealer 159 at frame 79757,
which left its health 8 ulps off (0x43C63C48 against 0x43C63C40). The
port now sums in retail's order. Regression test:
`neutron_missile_slow_death.rs`
`the_blast_distance_sums_y_then_z_then_x_squared`, which fails with the
old order. 12-11-35: first mismatch was 79800 (recorded 79811); the
replay now matches to its end (991 CRC checks).

### Note 282

**`WWMath::Float_To_Int_Floor` wraps its integer mask as the x86 build
does** (wwmath.h:1038-1052). It is the bit-twiddling floor, not an x87
`fistp`: `imask = (1<<(31-exponent))-1`. On x86 `shl` takes the count
modulo 32, and for |f| in [1, 2) (exponent 0, count 31) `1<<31` is
INT_MIN, so the subtraction wraps to INT_MAX; for |f| in [2^-32, 2^-31)
the count 63 likewise becomes 31. The port already shifted with
`wrapping_shl` but subtracted with `-`, which panics in debug builds
(port-tools `retail_kana_replay_crcs_match`, art.rs:708) and wraps only
in release. It now uses `wrapping_sub`, so both builds give retail's
value; results are unchanged in release. Test:
`art::tests::float_to_int_floor_wraps_its_mask_for_magnitudes_from_one_to_two`
(1.0, ±1.5, -1.0, -2.0, 0.5, ±2^-32; panics without the fix in debug).

### Note 290

Inlined length and normalize summation order. Retail inlines
`Coord3D::length`, `Coord3D::normalize` and `Vector3::Normalize` at
most logic call sites, and the compiler picks the order of the squared
terms per site. Only the out-of-line `Vector3::Normalize` keeps source
order (x, y, z). At PC24 each partial sum rounds to 24 bits, so a site
matches only if the term added last is the same. The audit is in
`target/tmp/forkAP3-audit.md`. It scanned the rng build's disassembly,
so or16 itself was not re-checked. These sites now follow retail: **x
added last** (`(z*z + y*y) + x*x`): spectre gunship deployment,
override and strafe distances, plus its normalize; railroad distances;
tensile formation `initLinks` length and the per-link tensor normalize;
parking place and flight deck runway takeoff distance; stealth vision
distance; both `SlavedUpdate` normalizes and `MobMemberSlavedUpdate`'s
`nuPos.length()`; the pathfind layer's bridge direction normalize; dumb
projectile flight-path adjust, which retail also re-takes the sqrt for.
**y added last** (`(x*x + z*z) + y*y`): `computeAttackPath`'s
goal-offset length and `MobMemberSlavedUpdate`'s `goalDelta.length()`.
**Radius damage:** the damage vector is normalized z-first and the dot
product sums z, y, then x. Fork AG separately fixed
`NeutronMissileSlowDeath::doBlast`, which sums y², z², then x². Three
retail sites are still unmapped (0x658a88, 0x6899ab, 0x6c0429), and
squared-distance compares were not audited.

### Note 312

Locomotor pivot turns keep denormal products in x87 registers.
`Locomotor::rotateTowardsPosition` with a turn pivot offset turns the
object by `mtx.mul(tmp, *obj->getTransformMatrix())`
(`community-Locomotor.cpp:2279-2285`; `Matrix3D::mul`, rng build
0x443070). The vc6 build sums each element on the x87 stack: precision
control rounds every product and sum to a 24-bit significand but keeps
the extended exponent, and only the `FSTP` rounds to `Real`. A ground
vehicle's Z axis drifts by denormal steps (the physics pitch and roll
rates are themselves denormal), and there `f32` arithmetic rounds each
product to a denormal before summing. Crafted e2's Humvee 4314 at frame
19777: `f32` gives 0x8E6 for the Y row's Z, the x87 0x8E5, which the
frame's `Rotate_X/Y/Z` carry to the oracle's 0x8EC (the port had 0x8ED;
oracle transform log, `mkxf.sh`). `Matrix3D::multiply_retail_x87` keeps
`multiply_retail`'s summation order with that rounding (identical to
`f32` whenever no intermediate is below `f32::MIN_POSITIVE`); the pivot
turn uses it. The same drift explained crafted e5's dozer 237 at 15329.
Tests:
`art::tests::x87_multiply_keeps_denormal_products_until_the_store`,
`x87_multiply_turns_a_denormal_z_axis_as_retail`.

### Note 313

Double-double x87 arithmetic keeps IEEE zero signs. `X87Dd::mul` and
`add` (`crates/engine-core/src/fast_math.rs`) lost a negative zero: the
error terms (`two_prod`'s, `two_sum`'s) are `+0` and `-0 + +0 = +0`.
The x87 follows IEEE: a zero factor gives the product's signed zero,
and an exact zero sum is `-0` only for `-0 + -0`. Crafted e5's quad
cannon 644 (no terrain slope) at frame 16913: `setOrientation` gives a
Z column of `(+0, +0, 1)`, physics `Rotate_X` of a denormal roll makes
row 0's Z `-0`, and `Rotate_Y(+0)`
(`reference/community-matrix3d.h:834-850`, `Row[0][2] = s*tmp1 + c*tmp2
= -0 + -0`) keeps it `-0` in retail (oracle transform 80000000 at
16914); the port's `x87_rotate_element` made it `+0`. `mul` with a zero
factor now returns the IEEE product and `add` an exact zero with IEEE's
sign; nonzero results are unchanged. Test:
`fast_math::tests::double_double_arithmetic_keeps_zero_signs`.

### Note 318

e5 21717: fire points use Matrix3D::mul's summation order. **Lead:**
e5 (toxin FFA4) first diverged at 21717. Avenger 5320 carries an
AmericaTankAvengerLaserTurret (5321), and the turret's transform was
one bit off. In the XF hook, the rotation and x/y match; z is 42DB84A7
in retail and ...A8 in the port. **Cause:**
`OpenContain::containReactToTransformChange` calls
`getMultiLogicalBonePosition(..., TRUE)`, which goes through
`Thing::convertBonePosToWorldPos` (0x55cdc0). That function inlines
`Matrix3D::mul`'s order: row 0 is (k0+k2)+k1 and rows 1–2 are
(k1+k2)+k0. The port summed left to right. **Fix:**
`put_at_fire_points` now uses `Matrix3D::multiply_retail`. So do the
other pristine-bone → world sites, which are the same retail call:
parking_place `bone_position_and_angle` spawn-point bones combat-drop
rope ends **Test:**
`overlord_turret_riders::a_fire_point_on_a_tilted_container_sums_as_retail`
uses that frame's Avenger rotation and a bone where the two orders
differ. It fails on the old code. **Result:** e5 now matches through
40000.

### Note 321

e4 15425: signed zeros in the inlined Rotate_X/Y/Z (physics.rs).
Scorpion 3095 at frame 15424 runs `Rotate_Y(+0)` on a y row of
(BF7F1C83, 3DAA7E68, -0). Its element is `+0*t1 + 1*(-0)`, which is -0
+ -0 = -0 on the x87. Retail's XF at 15425 has m[1][2] = 80000000. The
port gave +0 twice over: The double-double product's error term made
the -0 product +0. `X87Dd::add` (quick_two_sum) turned -0 + -0 into +0.
Fix: New `x87_rotate_product`: a zero factor gives the plain product,
which carries FMUL's sign. `x87_rotate_element`: with a zero term, the
sum is the exact `first + second`. Test: physics.rs
`a_rotation_by_zero_keeps_a_negative_zero`. Result: e4 now diverges at
22081 (was 15425).

### Note 329

forkAS6: the toppled-rubble turn in
StructureToppleUpdate::doToppleDoneStuff keeps the acos and sine
extended. `StructureToppleUpdate::doToppleDoneStuff` stands the
building upright at its orientation, then calls
`In_Place_Pre_Rotate_Z(toppleAngle - origAngle)`
(`reference/community-StructureToppleUpdate.cpp:307-327`). In the
retail rng build the function is at `0x6baa70`, with `Coord3D::toAngle`
and the rotation both inlined: **The angle.** The length and `x / len`
are rounded to `Real` (the precision control is single). The CRT `acos`
(`0x8c89e0`, then `0x8e7bd0`) returns its `FPATAN` result on the stack
and it is not stored. `fchs` and `fsub origAngle` then round the exact
difference once (`0x6bab71`). The port rounded `toAngle()` to `Real`
before subtracting. **The rotation.** `fcos` is stored as `Real`, while
the `fsin` result stays on the stack. Per column, `row0 = c*a - b*s`
and `row1 = b*c + a*s`, so each sine product is rounded from the
extended sine (`0x6babda`-`0x6bac54`). The port's generic
`pre_rotate_z` stores both trig results. The fix adds
`topple_angle_minus` (built on `x87_acos_ext`) and
`Matrix3D::pre_rotate_z_x87_sin`. They are used only at this call site.
Evidence, Golden frame 57422: TallTower02 (68) finished toppling at
orientation `0x40097703`, toward `(0xBF5848FB, 0xBF08F491)`. The port
turned it by `0xC097332A`, giving a rubble transform with CRC
`AB63432B`. Retail's CRC was `A96343AB`. The turn `0xC0973329` (the
difference rounded once) gives `[BF5848F9 3F08F495; BF08F495
BF5848F9]`, whose CRC is exactly `A96343AB`. Test:
`structure_topple::tests::the_rubble_turns_by_the_unrounded_topple_angle`
pins the turn and the four rotation words. Mismatches: Golden: old
57500 (recorded 57534), new **59000** (recorded 59034). 366648 and
00-03-45 still complete (13501 and 20866 frames). Window bgold-rng57400
now matches through 57504.

### Note 344

`PartitionSolver::solve` orders its lists with the retail build's VC6
`std::sort` (`_Sort` partitions above `_SORT_MAX` 16 around a
median of three, then `_Insertion_sort`), which is not stable. It
reverses a run of more than 16 equal sizes. `doLoadAllTransports`
for a team of 13 infantry and 5 drones, all one slot, into 13 places
sends the 5 drones and the last 8 infantry, last first. The port's
stable sort sent the first 13 infantry. This is from the ShockWave
oracle replay s3-armor-vs-stealth at frame 11871: the queued path
requests' CRC equals retail's with the VC6 order.
`partition_solver.rs` now ports `_Sort`, `_Median`,
`_Unguarded_partition` and `_Insertion_sort`. Test:
`more_than_sixteen_equal_sizes_are_reordered_as_retail_does`.

### Note 359

A FROM_CENTER_3D distance sums its squares z first.
`distCalcProc_CenterAndCenter_3D` (rng build 0x51ac80, audited: three
differences stored as floats, then `dz*dz + dy*dy`, then `+ dx*dx`),
behind every `getDistanceSquared` and range query measuring
`FROM_CENTER_3D`, adds `(dz² + dy²) + dx²`. The port summed x first in
the delivery dive, the partition scan, supply docking costs and the
slaved-spawn helpers. In w1-twilight-ffa7 an A10's dive distance at
12992 came out one ulp high, which moved its strafe point and turned
the Vulcan shell at 12993. w1 12993 -> none. Test
`partition::tests::center_distance_3d_sums_the_squares_z_first`.

### Note 372

A turret fire point's transform sums as retail's `Matrix3D::mul`.
`Object::getSingleLogicalBonePositionOnTurret` builds the bone's logic
transform with `Matrix3D::mul` (`boneLogicTransform.mul(turnAdjustment,
boneOffset)`) and takes it to world space through
`convertBonePosToWorldPos`, which inlines the same product. As compiled,
both sum row 0 as (first + third) + second, and rows 1 and 2 as
(second + third) + first. The port summed left to right. In
sw12craft x2-twilight-3v3-long, the Paladin laser turret 38992 (an
OverlordContain rider with PassengersInTurret) came out one bit off in
its transform. x2 13134 -> 14833. Test
`overlord_turret_riders::a_turret_fire_point_on_a_tilted_container_sums_as_retail`.

### Note 376

`PhysicsBehavior::getForwardSpeed2D` and `getForwardSpeed3D` square
the last velocity component on the x87 stack.
The compiled body (0x5a5c20 in the rng build; 3D at 0x5a5c70)
stores each `m_vel * dir` product to `Real`, but squares the last
one (`vy` in 2D, `vz` in 3D) as the register value times its stored
copy (`fst [esp]; fmul [esp]`), adds the other stored squares, and
runs `FSQRT` there. Every caller then stores the result to `Real`.
Precision control rounds each step to 24 bits, but the extended
exponent keeps a square below about 1e-38 from underflowing. In
`f32` a component of a few subnormals squares to 0 and the speed
reads 0. Retail reads the subnormal speed, and a wheeled
locomotor's `turnAmount = turnFactor * maxTurnRate` turns the
vehicle by a subnormal angle. Observed in ShockWave batch 13 y3
(`y3-urban-inf-2v2`, Tournament Urban, seed 13103) at frame 17558.
A Stealth quad cannon (`Slth_GLAVehicleQuadCannon`, object 2249)
stopped on its goal faces 0xA6 (a subnormal angle) with a velocity
of (0, 0x3CCB132A). Retail's forward speed is 4 subnormals, the
turn amount 1 subnormal, and its facing goes 0xA6 -> 0xA5 -> 0x11C.
The port read 0 and kept 0xA6, so the physics spin left the
transform's [1][0]/[0][1] one unit high (0x11E/-0xA6 against
0x11D/-0xA5), confirmed with the XF transform logger.
`x87_forward_speed` (crates/logic/src/ai/ locomotion.rs) does the
squares, sum and root at 24 bits with an f64 exponent, and stores
once. In the normal range this equals the f32 arithmetic. The test
`a_subnormal_forward_speed_survives_the_square` covers it.
y3-urban-inf-2v2: first mismatch 17559 -> 20508.

### Note 379

A fire point's transform rounds as the x87 does.
Retail computes `Thing::convertBonePosToWorldPos` (0x55cdc0, with
`Matrix3D::mul` inlined) and
`getSingleLogicalBonePositionOnTurret`'s `boneLogicTransform.mul`
on the x87 at 24-bit precision, so a product or sum below
`f32::MIN_POSITIVE` keeps its full significand and is rounded only
when stored. An Overlord's tilt drifts to denormal entries in its Z
row (the ground-vehicle drift of note 312, which added
`multiply_retail_x87`), and its turret rider takes the whole fire
point transform. The port rounded each product to `f32`. In
sw12craft x2-twilight-3v3-long the propaganda tower 48076 on an
Overlord came out with Z row 0x004D6B6D 0x8117CF3A against retail's
0x004D6B6C 0x8117CF3B (oracle transform log, `mkxf.sh`; frames
15730-15732 now equal in all 12 dwords). Both the turret path and
the plain fire point path (`put_at_fire_points`) now use
`multiply_retail_x87`, which equals `multiply_retail` whenever no
intermediate is below `f32::MIN_POSITIVE`. x2 15731 -> 17407. Test
`overlord_turret_riders::a_turret_fire_point_on_a_denormal_tilt_rounds_as_the_x87`.

### Note 396

Railroad turn: extended Z rotation and folded identity.
`updatePositionTrackDistance` takes `stdAngleDiff(desiredAngle,
Get_Z_Rotation())`. `Get_Z_Rotation` returns its `FPATAN` on the
x87 stack (`0x8b7140`), so the difference rounds once from the
extended angle (`0x6ae804`-`0x6ae810`). This was a 1-ulp sine on
MD_USA01's locomotive at frame 2. The inlined `tmp(1)` translations
and `In_Place_Pre_Rotate_Z` fold over the identity
(`0x6ae81e`-`0x6ae93a`): `tmp[0][1] = 0 - sin`, the z column's tops
are literal `+0`, and the back translation adds the y product
first. A generic pre-rotation left `-0` there in the second and
third quadrants, which reached each car's matrix at frame 3. Test:
`railroad.rs` `the_turn_matrix_keeps_retails_positive_zeros`.

### Note 402

A landmark bridge's corners use 1.04's sums, not the source's.
`Bridge::Bridge(Object*)` (`reference/ea-TerrainLogic.cpp:350-353`)
writes `pos->y + halfsizeY*c + halfsizeX*s` for `toLeft.y` and
`pos->x + halfsizeX*c + halfsizeY*s` for `toRight.x`. 1.04 rounds
each product once and adds the two products before adding the
position (0x4e7cca-0x4e7d91). The other six sums keep the source's
order, and `Sin` and `Cos` are bare `fsin` and `fcos` (0x8cc040,
0x8cc050). The normalized `toLeft - toRight` places every tower, so
the source's order put MD_GLA01's four bridge towers one ulp off in
y at frame 1. `landmark_corners` now uses the binary's order, and
MD_GLA01 matches retail for 300 frames.

### Note 444

A climbing infantryman's probe divides by the root.
`moveTowardsPositionClimb` reads the ground one unit toward its goal
along the flat way there normalized by an inlined
`Coord3D::normalize`: `sqrt(y*y + x*x)`, each part divided by it
(0x6057f9-0x60584c in the rng build). The port used
`Vector3::Normalize`'s `Inv_Sqrt` product, an ulp off at times; on a
cliff that moves the probed ground by thousandths and the climbing
speed with it (crafted r6-urban-infantry-2v2 26410 -> match). Test:
`the_climb_probe_divides_by_the_square_root` (locomotion.rs unit
test).

### Note 451

A turret rider's turn adjustment has a folded +0.0 third column.
`Object::getSingleLogicalBonePositionOnTurret` builds
`turnAdjustment` from the literal identity, and the inlined
`In_Place_Pre_Rotate_Z`'s third column (`c*0 - s*0`, `s*0 + c*0`)
is `+0.0` in retail; the generic sums give `-0.0` in the second row
when the turret's sine and cosine are both negative. The zero was
confirmed against retail's transform log (XF logger): a flat
Overlord's propaganda tower had `-0.0` where the port ended its
first row in `+0.0`. That the compiler folds the columns to a
constant is an inference from this result, not read from the
binary. Only the CRC sees it: a4 differed at 32300, 32305 and 32307
and matched in between; a4 now matches to the end. Test:
`a_turret_turned_past_a_quarter_back_keeps_retail_signed_zeros`
(overlord_turret_riders.rs).

### Note 462

A launch offset goes to world space on the x87.
`Weapon::calcProjectileLaunchPosition` ends in
`Thing::convertBonePosToWorldPos` (0x55cdc0), whose inlined
`Matrix3D::mul` keeps each product and sum in a 24-bit x87 register
with the extended exponent; only the `FSTP` to a `Real` rounds onto
the `f32` denormal grid. The port multiplied in `f32`, so a ground
launcher whose Z row has drifted into denormals rounded those
products early. Crafted13 s8-twilightflame-4v4: Humvee 6648's
missile 56111 at 59940 took 800022F8 in [2][0] where retail has
800022F9 (59941 now matches; all of crafted13 matches). The port
now uses `Matrix3D::multiply_retail_x87` there, as it already did
for a container's fire points and a turret bone. Test:
`weapon::normalize_tests::a_launch_offset_through_a_denormal_tilt_
rounds_at_the_store`. The other callers of the same function's
`worldTransform->mul` branch (`Thing.cpp:341`) now use it too,
after checking each retail call site:
`Object::getSingleLogicalBonePosition` for parking-place runway and
helipad bones (parking_place.rs), the spawn points of
`SpawnPointProductionExitUpdate.cpp:163` (spawn.rs) and the
Chinook's combat-drop rope ends, `ChinookAIUpdate.cpp:523`
(ai/combat_drop.rs). They differ from `f32` only for an object with
a denormal tilt. Checks: crafted13 8 of 8 match; crafted5
g6-airforce-6ffa, g2-usa-air-3v3 and crafted c4-airforce-v-nuke
match, with 104, 145 and 17 parking-bone conversions. None of the
three issues a Chinook combat drop and no replay with one was
found, so the combat-drop site is covered only by unit tests
(combat_drop_airfield.rs, combat_drop_player_target.rs) and the
product itself by art.rs's `multiply_retail_x87` tests.

### Note 505

A parachute puts its bones in the world in `Thing::convertBonePosToWorldPos`'s summation order.
Patch: forkSW44b.patch (7e6f046a).

- `Thing::convertBonePosToWorldPos` (rng build 0x55ca20, worldPos branch at
  0x55cb5e) inlines `Transform_Vector` in its own order: row 0 is
  (z*m02 + y*m01) + x*m00 + t, row 1 is (x*m10 + z*m12) + y*m11 + t, row 2 is
  (x*m20 + y*m21) + z*m22 + t, each step rounded to a Real by the x87 under
  24-bit precision control. The port summed left to right.
- `Matrix3D::bone_pos_to_world_retail` models it, and
  `ParachuteContain::updateOffsetsFromBones` (parachute.rs `position_rider`)
  uses it for both the chute's bone and the rider's bone. The stored
  `m_riderAttachOffset` after frame 34027 was BF477000 BE47C048 in retail and
  BF477000 BE47C04C in the port; ShockParaBomb 429317 (rider of
  ShockBombParachute 429318) then differed in y by one ulp (3F3727EA vs
  3F3727E9). Test `art::tests::bone_pos_to_world_sums_in_convert_bone_pos_order`.
- Same order as retail, no departure. Other port sites that model
  `convertBonePosToWorldPos(bone, NULL, &worldPos, NULL)` still use
  `transform_vector` and are candidates (no replay has caught one): death.rs
  and contain/exit.rs exit bones, parking_place.rs HeliPark01, contain/fire_points.rs fire
  points, bonefx.rs, ai/deliver.rs, dock.rs. Check each first: some are
  `Drawable::` or `transformPoint` calls compiled differently.

Batch 21: f3-fallenempiregen-base-2v2 34028 -> matches to its end (60000),
so batch 21 is 8/8.

Progress-log line: ShockWave batch 21 is 8 of 8 (f3: a parachute's bones in
convertBonePosToWorldPos's summation order).

### Note 506

Every `convertBonePosToWorldPos` point site sums in that function's own order.
Patch: forkSW45.patch.

- Retail's `Thing::convertBonePosToWorldPos` is one out-of-line function (rng build
  0x55ca20, 29 call sites) and `Drawable` inherits it, so every caller's point goes
  through the order of note 505: row 0 (z*m02 + y*m01) + x*m00 + t, row 1
  (x*m10 + z*m12) + y*m11 + t, row 2 (x*m20 + y*m21) + z*m22 + t.
  `getSingleLogicalBonePosition` takes its position from that point branch on the
  pristine position, not from the product's translation.
- Changed to `bone_pos_to_world_retail`: OpenContain single and multi logical bones
  (garrison stations and fire points, exit paths, TransportContain and MobNexus exit
  bones), dock approach, enter, dock and exit positions, BoneFX and TransitionDamageFX
  OCL positions, the helicopter slow-death blade, DeliverPayload's visible payload,
  the Chinook rope start, and parking-place, flight-deck and HeliPark01 positions.
  Matrix-only sites (turret fire points, SpawnPoint exits, weapon launch offsets, the
  Chinook drop matrix) are unchanged.
- Only a tilted transform can differ (an upright one has at most two non-zero products
  per row, which add exactly in any order), which is why no replay caught these.
  Sticky bomb's perimeter offset and the wave guide's `transformPoint` are different
  inlined transforms, not checked in the binary, and remain candidates if a tilted
  case ever diverges.
- Same order as retail, no departure. Test
  `a_tilted_helipads_bone_reaches_the_world_in_convert_bone_pos_order` (1 ulp in y
  without the fix). No replay moves: the crafted sweep (184) and the 10 corpus
  replays are identical.

### Note 508

Decided f64 fast paths for angle differences and rotation products.
Patch: forkPERF12.patch (2b10e87a).

- `x87_atan2_diff` first evaluates `atan2_approx(y, x) - angle` in f64 and returns
  that f32 when every value within `(|atan| + |diff|) * 2^-36` rounds to the same
  normal f32; otherwise the double-double series runs as before (cancelling cases
  still take it). Rotate_X/Y/Z products and `towards_angle_desired` /
  `circle_over_position` use `decided_mul_sin/cos` and `mul_sin/cos` the same way
  (a decided product of magnitude at least 2*MIN_POSITIVE equals the f32; else the
  series product rounds to reg24 as before). The sum step is unchanged.
- `update_module` borrows module names (`Cow`) instead of allocating per update.
  `wake_enemies_in_range` looks each player's relationship up once and walks slots
  in place (order-free field stores).
- Identical results, no departure; no platform libm, no operation-order change in
  any kept value. Every-frame CRC streams of the 10 corpus replays and ShockWave
  sw20craft e1-e8 are md5-identical to c127.
- Timing (user seconds): 1.04 corpus 560.8 to 518.1 (0.92x; Golden 0.90, babai
  0.91, Emkill 0.91); ShockWave sw20craft about 0.99x (noise).
- Tests: `decided_arctangent_differences_round_as_the_series_does`,
  `decided_rotation_products_match_the_series`, `helper_names_are_their_debug_names`.
