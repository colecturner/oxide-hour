# AI state machines and orders

How `AIUpdateInterface`, its state machines and AI groups handle orders: move,
attack, guard, hunt, idle and the mood checks.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 25

`AIAttackMoveToState` and the attack-follow states reset their
attack sub-machine on entry and exit, and each reset enters that
sub-machine's `AIIdleState`, which resets the mood check and draws its
sleep offset (`reference/ea-AIStates.cpp:1314-1336`, `:3575-3594`,
`:4421-4432`, `:4499-4503`). Where retail's sub-machine exit runs before
a main-machine idle entry the port has already drawn, the port exchanges
the two stored offsets: both draw `GameLogicRandomValue(0,
IDLE_COUNTDOWN_DELAY)`, so the values and the stream match retail, but
the order of the two draws in a random-number log differs. Kana's
random draws now match retail through frame 451 (from 347). Clearing an
attack-follow move still enters the main idle state where retail's
`StateMachine::clear` does not, and the attack-move command button path
does not yet make the sub-machine draw.

### Note 28

Retail's `AIStateMachine::clear` keeps the temporary state
(`reference/ea-AIStates.cpp:1025-1035`; the community tree drops it only
without `RETAIL_COMPATIBLE_CRC`), so a temporary `AI_MOVE_TO` whose own
update continues converts to `AI_ATTACK_MOVE_TO` again every frame.
`privateAttackMoveToPosition` clears the machine first
(`reference/ea-AIUpdate.cpp:3582-3600`), so each conversion runs the
attack sub-machine idle `onEnter` on exit and again on entry: retail's
two `AIIdleState::onEnter` draws per frame. With it Kana, `00-03-45` and
`18-13-02` match their recorded CRCs through frame 500 and `15-07-24`
through 600.

### Note 32

Retail's state machine keeps one instance of each state in its state
map, so `setTemporaryState(AI_MOVE_TO)` and a later normal move share the
same `AIMoveToState`, and re-entering `AI_ATTACK_MOVE_TO` keeps its
`m_pathGoalPosition`, `m_blockedRepathTimestamp` and `m_pathTimestamp`
(`AIAttackMoveToState::onEnter` and `AIMoveToState::onEnter` do not reset
them; `reference/ea-AIStates.cpp:927-965,2023-2045,3575-3587`). The port
stores states by value and carries those fields across the re-entry.
Kana now matches its recorded CRCs through frame 1500 and `12-11-35`
through 900.

### Note 36

`BunkerBusterBehavior::update` stores the AI's current victim in
`m_victimID` and `onDie` uses that stored id
(`reference/ea-BunkerBusterBehavior.cpp:135-148,198`), because
`AIIdleState::doInitIdleState` clears the current victim
unconditionally on an idle object's first idle update
(`reference/ea-AIStates.cpp:1335-1342,1386`). The port now clears it
there too. A victim set on an idle object before that first update is
therefore cleared, so the bunker buster and Chinook tests set theirs
after it.

### Note 37

`StateMachine::clear` calls the current state's `onExit` and leaves the
machine without a state; it does not enter the idle state
(`reference/community-StateMachine.cpp:344-363`). `AIDockState::onExit`
only cancels the dock and clears the pathing flags
(`reference/ea-AIStates.cpp:6133-6152`), so clearing a docking unit for
a new command draws no idle sleep offset. With it `00-03-45` matches its
recorded CRCs through frame 1700 and `00-41-30` through 1400.

### Note 42

`AIUpdateInterface::privateIdle` clears the machine and sets `AI_IDLE`
even when the unit is already idle
(`reference/ea-AIUpdate.cpp:3091-3116`). The state change from none to
idle makes `AIStateMachine::setState` call
`friend_notifyStateMachineChanged`, which wakes the sleeping AI update
(`reference/ea-AIStates.cpp:1050-1060`,
`reference/ea-AIUpdate.cpp:999-1002`), so an idle command on an idle
unit draws its idle offset, resets its mood check and lets it update on
the next frame. Kana now matches its recorded CRCs through frame 2000.

### Note 45

A hunt command button that fires a special power checks the power's
`getPercentReady` and rejects the command while it is below 1.0, before
any state change. Kana matches its recorded CRCs through frame 2600.

### Note 47

`AIUpdateInterface::computeAttackPath` returns TRUE only when it
produced a path; otherwise `doPathfind` falls back to `computePath` for
the victim's adjusted position (`ea-AIUpdate.cpp` 446-455 and
2010-2020). Units whose attack-path search fails therefore still move,
which keeps their physics awake and the sleepy-update heap in retail's
order (tunnel defenders in `00-03-45`, frame 2057; 366648 now matches
through frame 2000).

### Note 51

`AIUpdateInterface::privateIdle` clears the machine and then sets
`AI_IDLE` (`ea-AIUpdate.cpp` 3091-3098), so an idle command also ends
`AI_BUSY`. A unit left busy woke every frame and changed the order of
equal-priority entries in the sleepy-update heap. With the fix the
port's heap matches the oracle's entry for entry at frames 3165 and 3166
of `05-01-50`.

### Note 57

A retail state machine builds each state object once, so a state's
members persist between entries. `AIFollowPathState` keeps
`AIInternalMoveToState::m_adjustDestinations`, and entering a follow
path does not reset it: a follow path entered after a multi-point one
inherits the `false` that the earlier one left and does not snap its
first waypoint to a cell (`ea-AIStates.cpp` 3253-3311 and 3332-3400).
The oracle's `computePointOnPath` for the tunnel defenders in
`00-03-45` matches the port at frames 1999-2002.

### Note 58

`AIUpdateInterface::privateBusy` changes state through
`setState(AI_BUSY)` (`ea-AIUpdate.cpp` 4026-4031). `internalSetState`
clears the machine's `m_sleepTill` (`ea-StateMachine.cpp` 568), and
`AIStateMachine::setState` wakes the AI update (`ea-AIStates.cpp`
1050-1059, `ea-AIUpdate.cpp` 980-1002). A unit that is ordered busy
while idling therefore runs on the next frame instead of sleeping to its
mood check; in Golden this keeps object 311's update in the heap
position the oracle shows at frame 3672.

### Note 60

`AIAttackState::onEnter` first asks its attack parameters' `shouldExit`
and succeeds at once when the conditions already hold
(`ea-AIStates.cpp` 5494-5508). A guard stage passes its exit conditions
(no unit, expired duration, outside the radius, and for retaliation the
standard guard range; the tunnel network guard tests only the expiry),
so an inner guard attack whose target already lies outside the inner
radius goes straight on to the outer stage without asking for a path.
The pursue and approach states are `AIInternalMoveToState`s whose
constructor does not set `m_waitingForPath` (`ea-AIStateMachine.h`
250-259); only the base `onEnter` copies `ai->isWaitingForPath()`, after
the attack's own `computePath`. The flag starts clear for every attack
(note 171), which reproduces `12-11-35`'s frame-3042 guard attack.

### Note 66

`AIAttackApproachTargetState::onEnter` and
`AIAttackPursueTargetState::onEnter` skip their chase bail-outs (a human
player's unit on an AI-sourced order, a computer player's unit after an
airborne aircraft) while the AI's current state is `AI_GUARD_RETALIATE`
(`ea-AIStates.cpp` 2607-2629 and 2969-2982). In `366648` human-owned
object 249 retaliates at frame 2902 and approaches its attacker, and the
replay matches its recorded CRCs through frame 3100.

### Note 77

`AIFollowWaypointPathState::update` issues
`aiAttackFollowWaypointPathAsTeam` for an attack-move follower and does
not return; it falls through to the skirmish group check
(`ea-AIStates.cpp` 4120-4135, 4166-4186), which can create a temporary
AIGroup. The port runs that check in the attack-move branch too; in
`00-41-30` this creates team 14's AIGroup 4879 at frame 3480.

### Note 80

`StateMachine::clear` calls the current state's `onExit(EXIT_RESET)` and
leaves no current state (`ea-StateMachine.cpp` 351-370); it does not
enter the main `AI_IDLE`. `AIFollowWaypointPathState::onExit` and the
wander state's exit only end the move (`ea-AIStates.cpp` 4100-4110), so
clearing them draws no idle offset; that draw belongs to a real
transition to `AI_IDLE`. In `05-01-50` the extra draw for object 495 at
frame 5229 changed object 511's wander goal at 5237; without it the
random stream matches the oracle through frame 5250.

### Note 81

`AIUpdateInterface::computePath` and `computeQuickPath` begin with
`destroyPath` (`ea-AIUpdate.cpp` 1645, 1675-1680), which clears the
path, `m_waitingForPath` and the locomotor goal (`:2025-2036`); the move
state sets a new goal only once it stops waiting (`ea-AIStates.cpp`
1876-1877). In `15-07-24`, object 234's queued request builds a quick
path while its Enter state still waits, so retail leaves it without a
locomotor goal from frame 1742 to 1787. The port cleared only the path
and kept moving on the old goal; with `destroy_path` the replay matches
its recorded CRCs through frame 2200.

### Note 93

`AIUpdateInterface::processCollision`, for two units at rest less than
half a pathfinding cell apart, returns first if the colliding unit's
state is `AI_BUSY` (then if it is using an ability), before either idle
unit is moved aside. In 15-07-24 a busy rebel (222) touching one that
had just been idled by its ability's preparation (210, frame 3645)
left it in place.

### Note 99

Script orders to a named unit leave its AI group before its
locomotor set is chosen, as retail's `leaveGroup` calls do:
- move to a waypoint, attack a unit, attack an area or a team;
- enter, exit all, guard;
- follow waypoints, plain or exact;
- the four face actions.

`Player::setUnitsShouldHunt` makes each unit leave its group before
the AI is looked up, and a hijacker leaves its group on entering the
vehicle. No corpus first mismatch moves. `doNamedFireWeaponFollowingWaypointPath`
is still not ported.

### Note 100

The machine's one `AIAttackMoveToState` object keeps
`m_pathGoalPosition`, `m_blockedRepathTimestamp` and `m_pathTimestamp`
from its last use, whatever states ran since. Before, the port
carried them only from an attack move straight into another.

At 15-07-24 frame 4641, a Hard AI dozer's move to its build dock
became an attack move after a plain move. The attack move then waited
600 frames behind a temporary move out of the way, and its path came
back empty at 5243. Retail kept the path goal of the dozer's previous
attack move, a cell from the dock. The dozer was close enough, so the
move failed instead of retrying, the dozer went idle, and it started
building. The full logic CRC now matches every frame through 5300,
and the first recorded mismatch moves from 5300 to 5500.

### Note 101

`AI_FOLLOW_PATH` and `AI_FOLLOW_EXITPRODUCTION_PATH` are two
`AIFollowPathState` objects. Each keeps its own `m_adjustDestinations`
and `m_retryCount`: the constructor sets 10 retries and `onEnter`
never resets them, so a machine gets ten failed points in all, not ten
per path (`reference/ea-AIStateMachine.h:814-819`,
`reference/ea-AIStates.cpp:3342-3344`). The port's one shared adjust
flag became one per state object. `!Golden Replay #1`'s first recorded
mismatch moves from 4400 to 7900. A jet's wrapped follow path is still
made fresh.

### Note 105

A temporary `AI_MOVE_TO` heads for the machine's goal object.
`privateMoveToPosition` from the AI on a busy unit only sets the goal
position and starts the temporary state
(`reference/community-AIUpdate.cpp:2904-2913`), and `privateDock` set
the goal object with `setGoalObject` (`3805-3814`). `AIMoveToState`'s
`onEnter` and `update` take `getMachineGoalObject` before the goal
position, so a supply truck docked at a warehouse and moved for a
construction drives to the dock. The port keeps the goal object in
the attack, exit, enter and dock states, so the move reads it through
`machine_goal_object`. In `00-03-45` frame 3563, supply truck 390 had
driven to the construction point instead of on its supply run.

### Note 117

Every `aiIdle` that reaches `AIUpdateInterface::privateIdle` also
tells each contained object with an AI to `aiIdle` from the same
source, so a script stopping a team idles a combat bike's rider too
and draws its idle sleep offset after the bike's. A projectile's
`privateIdle` does nothing. 15-07-24's GLA bike 450 drew one offset
per team order instead of two; the replay now matches its recorded
CRCs through frame 5800.

### Note 118

`AIUpdateInterface::transferAttack` moves the AI machine's goal object
from the destroyed victim to its replacement, and an `AIAttackState`
in that machine attacks that goal, so attackers of a GLA building go on
firing at its rebuild hole instead of going idle. 12-11-35's China
tank hunters in a bunker kept shooting barracks 110's hole; the replay
now matches its recorded CRCs through frame 4700.

### Note 119

A human player's retaliation order (`aiGuardRetaliate` from
`ActiveBody::attemptDamage`) goes through `aiDoCommand` like any other
command, so `JetAIUpdate::aiDoCommand` keeps it for a parked jet that
may not fly yet and sends the jet to wait for takeoff clearance
instead of turning it on its pad to fight. 00-41-30's parked Raptor
566 turned at frame 4472; the replay now matches its recorded CRCs
through frame 4500.

### Note 124

`AIStates.cpp` is compiled with `ALLOW_BACKTRACK`, for
`AIFollowWaypointPathState` as well as for wandering:
`hasNextWaypoint` is any link at all, and `getNextWaypoint` always
draws one uniformly from all its links (a single link draws 0 to 0),
even the one straight back to the prior waypoint, and leaves the
machine's goal at the waypoint reached. A team at the end of a
two-way path turns back instead of stopping. In 05-01-50, quad cannon
548 reached the end of its path at frame 5825 without the draw; the
replay now matches its recorded CRCs through frame 5900.

### Note 125

`AIUpdateInterface::processCollision` has two branches the port
lacked. Panicking infantry (`AI_PANIC`) blocked by another unit bounce
off it. A unit at rest whose AI is dead, if it is infantry the other
unit can squish (`TEST_SQUISH_ONLY`: a crusher that is neither ally
nor unmanned, against a `SquishCollide`), lets physics push it, so
crushers shove corpses aside. In 00-03-45, quad cannon 524 drove into
dead tunnel defender 399 at frame 4414 and slid it west.

### Note 127

`aiTightenToPosition` enters its own `AI_MOVE_AND_TIGHTEN` state.
Its `onEnter` gives up the old goal and asks for an approach path
(`requestApproachPath`), the destination unadjusted. `doPathfind`
answers it with `findClosestPath`, its cost counted at 0.2, updating
the goal and requested destination but not waking the AI. Once the
path is in, the state adjusts its destination; its `computePath` keeps
the path, repaths once when blocked and stuck, then fails. Like any
`setState`, entering it ends the machine's sleep. `StateMachine::clear`
runs only its `onExit`, entering no idle state and drawing no idle
offset. Golden Replay's tighten order at 7838 now matches retail's
paths, and the replay matches its recorded CRCs through frame 8200.

### Note 129

`AIAttackMoveToState` enters through `AIMoveToState::onEnter`, so a
formation member told to attack-move by its group also takes the
group's slowest speed. In Golden Replay, the two terrorists of an
attack-moving formation at frame 8242 ran ahead of their rebels; the
replay now matches through frame 8300.

### Note 130

`AIGroup::groupMoveToPosition`, like `groupIdle`, puts off a combat
stealth unit's next mood check when a player orders it: one neither
stealthed nor detected, that does not auto-acquire while stealthed,
waits out its stealth delay plus `GameLogicRandomValue(0, 30)`, drawn
before its move. In 00-03-45 a player's group move at frame 4786
drew four such values; the replay now matches through frame 4800.

### Note 131

`CommandButtonHuntUpdate::scanClosestTarget` passes each candidate
through `ActionManager::canDoSpecialPowerAtObject` before weighing it.
A capture hunt skips garrisoned buildings, ones under construction or
sold, hidden ones, those immune to capture and anything not a
structure. Every other power has its own case in that switch, and kinds
the switch does not list are never chosen. In 15-07-24 a minigunner
hunting captures at frame 6039 rejected a GLA palace, which retail
never considers, and went for the arms dealer instead (both scored 19,
but the palace won on priority). The replay now matches through frame
6600.

### Note 132

`AIUpdateInterface::privateAttackMoveToPosition` gives the command's
shot limit to the weapon that is current once the state is entered.
Every caller passes no limit except `Object::doCommandButtonAtPosition`,
which passes its button's `MaxShotsToFire`.

### Note 133

`getNextMoodTarget` adds `AI::WITHIN_ATTACK_RANGE` and `AI::UNFOGGED`
for a human's unit only when `calledByAI` is set. An attack-move whose
victim has just died retargets with `calledByAI` false, so it searches
its whole mood range. In Golden at frame 8312, six of a human player's
attack-moving GLA infantry lost their ranger target. In retail they
picked new victims outside weapon range, and `AIAttackState::onEnter`
reset their shot limits. The replay now matches through frame 9500.

### Note 136

`State::friend_checkForTransitions` keeps one static nesting counter
and fails once it reaches 20. Within one attack machine the first
check is at depth 1, so only 19 nested checks run. A unit that cycles
aim, pursue and approach in a single frame fails out before its
seventh range test, not after it (replay 366648, frame 3947).

### Note 150

A position attack's `AttackStateMachine` starts in `AIM_AT_TARGET`;
only `outOfWeaponRangePosition` moves it to the approach. A unit
ordered to fire at a position already in range aims without
destroying its path or queueing an attack path, which would
otherwise shift the pathfinder queue (Kana, frame 5949).

### Note 155

`State::friend_checkForTransitions` counts its nesting in one
function-static counter shared by every state machine, and a check
entered at 20 fails. An attack machine set inside a guard machine's
transition starts one level deeper, so it gets 18 checks, not 19.
The port keeps this depth on the object list; the guard,
tunnel-guard and attack machines read and extend it (18-13-02,
frame 5705).

### Note 158

`AIGuardRetaliateIdleState::update` returns failure as soon as a scan
finds no inner target. It does not sleep until the next scan, and it
never checks whether a guarded object moved. The idle state's failure
is `EXIT_MACHINE_WITH_SUCCESS`, so `AIGuardRetaliateState` ends and
the main machine enters `AI_IDLE`, drawing its idle-entry random value
that frame. This was seen in 12-11-35 at frame 5972, where object 599
enters idle through `friend_checkForTransitions`. The evidence is an
idle-entry log in the or16 oracle that records the machine vtable and
the return addresses.

### Note 160

An AI-sourced `privateMoveToPosition` for a unit that is not idle
only calls `setTemporaryState(AI_MOVE_TO)`. That neither clears the
machine nor sets its state, so nothing calls
`friend_notifyStateMachineChanged` and the sleeping AI module is not
woken. It wakes when its path arrives (`setPath`'s `wakeUpNow`). In
00-03-45 at frame 7404, guards recruited by `AIPlayer::queueUnits`
first updated at 7406, not 7405. That moved them in the sleepy-update
heap, and the different update order showed up in the random draws
at frame 7408. The evidence is a hook in the rng build's sleepy loop
(0x4ba7eb) that logs each module it updates.

### Note 166

`AIGroup::queueUpgrade` revalidates each selected member and skips
one without a production update ("producer must have a production
update", `ea-AIGroup.cpp`), as well as one that cannot afford, use or
produce the upgrade, or whose queue is full. The port's
`MSG_QUEUE_UPGRADE` dispatch handed every member to `queue_upgrade`,
which then panicked on a member with no production module. 00-31-22
and the Golden replay reached that after their first recorded
mismatch.

### Note 170

`AIUpdateInterface::getGoalObject` is the AI state machine's own goal
(`AIUpdate.h:655`). An attack move's attack keeps its victim on the
attack move's sub-machine (`m_attackMoveMachine->setGoalObject`,
`ea-AIStates.cpp:3641-3646`), and `privateAttackMoveToPosition`
clears the outer machine first (`ea-AIUpdate.cpp:3593`), so the
outer goal names no victim. `TurretAIAimTurretState::update`'s
`isPrimaryEnemy` is therefore false. The turret aim fails while no
controlled weapon is in range (`ea-TurretAI.cpp:997-1020`). The
pursue state hands the turret its victim on entry, but the turret
stays still until the victim comes into range. The port took the
attack move's victim as the goal object. In 18-13-02, Scorpion 633
went after 350 at frame 7180, and the port's turret began turning
at once. Retail's turret stayed at 0 until 7214 and then turned one
step (-0.058178, 100 degrees a second). The Scorpion fired at 7215,
so missile 752's launch yaw differed by 0.002 radians from 7216
(the turret angle is not in the object CRC). The replay's first
recorded mismatch moves from 7300 to 9000, and 12-11-35's from 9300
to 9700. The same goal feeds the hijacker/collide, crate, minefield
and rider-validity checks, which now also see no goal during an
attack move, as retail does.

### Note 171

Every `AIAttackState::onEnter` builds a new `AttackStateMachine`
(`ea-AIStates.cpp:5523`), and its `AIAttackPursueTargetState` and
`AIAttackApproachTargetState` come from `newInstance`, which takes a
zeroed pool block (`GameMemory.h:619`, `ea-GameMemory.cpp:1700-1704`).
Their `AIInternalMoveToState` constructor leaves `m_waitingForPath`
unset (`ea-AIStateMachine.h:257-265`), so it starts false, also for an
attack inside a hunt, attack-move or follow path. The approach's first
`computePath()` (`ea-AIStates.cpp`, `AIAttackApproachTargetState`) then
asks `requestAttackPath` even while the AI waits for an earlier move's
path. The port had kept the AI's pending wait for those embedded attacks,
so in `15-07-24` the hunting tunnel defender 317 skipped its frame-8135
request, asked at frame 8137 within three frames of its last path, waited
two seconds with no locomotor goal and stood still while retail kept
moving. The replay now matches through frame 8500 (first mismatch
8600, was 8200); the other replays are unchanged.

### Note 174

`AIUpdateInterface::isAttacking` is the state machine's
`isInAttackState` (`ea-AIUpdate.cpp:3130-3133`). `AIGuardRetaliateState`
and `AITunnelNetworkGuardState` ask their own machines
(`ea-AIStates.cpp:6830-6836, 6967-6973`), but no state of an
`AIGuardRetaliateMachine` or `AITNGuardMachine` overrides
`State::isAttack` (`AIGuardRetaliate.h`, `AITNGuard.h`,
`StateMachine.h:157`). So a retaliating or tunnel guard is never
attacking, even while its attack aggressor state fires. Only a plain
`AIGuardMachine`'s inner, outer and attack aggressor states pass on
their attack's answer (`AIGuard.h:148, 199, 261`). The port counted
any guard with an attack. `Pathfinder::moveAllies` skips allies that
are attacking (`ea-AIPathfind.cpp:10171-10181`, the same in the
community build's disassembly at 0x508786). In 00-03-45 at frame
9363, quad cannon 1711's path was blocked by its ally, quad cannon
1990, which was retaliating against Crusader 970. Retail moved 1990
out of the way, a 28-cell search, and the port left it firing. The
same answer gates `AAS_IDLE_NOT_WHILE_ATTACKING` in
`getNextMoodTarget` and a deploy-style unit's `isTryingToAttack`.
The replay's first recorded mismatch moves from 9400 to 9500;
the other replays are unchanged.

### Note 179

`AIUpdateInterface::privateAttackFollowWaypointPath` ends by putting
the command's shot limit on the current weapon, after entering the
state (`ea-AIUpdate.cpp:3608-3628`), as the other attack commands do.
A locked machine refuses the clear and the state but still sets the
limit. `AIFollowWaypointPathState::update` turns a computer's
waypoint path into an attack-follow one with
`NO_MAX_SHOTS_LIMIT` when its mood matrix asks for an attack move
(`ea-AIStates.cpp:4126-4131`), so a limit left by an earlier attack
is lifted. The port's attack-follow command took no shot limit and
left the weapon's as it was. In `00-41-30` a script sent rebel 1288
along a waypoint path at frame 6516, and at 6517 its mood turned
that into an attack-follow path. In retail, its gun's
`m_maxShotCount` went from 2147483608 back to 2147483647; the port
kept 2147483608. The replay's first recorded mismatch moves from
6600 to 8800.

### Note 182

`AIGuardAttackAggressorState::onEnter` and
`AITNGuardAttackAggressorState::onEnter` build their `AIAttackState`
with `follow` true (`AIGuard.cpp:840`, `AITNGuard.cpp:813`); every
other attack state, a retaliating guard's included
(`AIGuardRetaliate.cpp:802`), passes false. With `m_follow` and an
object victim, `AIAttackApproachTargetState::update` turns any ending
of the approach into `STATE_CONTINUE` while the attacker can move and
the victim is not `KINDOF_IMMOBILE`; the ending only clears
`m_isInitialApproach` (`ea-AIStates.cpp:2759-2774`). So a guard
answering an aggressor keeps following it, in range or not, and does
not drop into the aim state from the approach. The port had no
`m_follow` and let the approach succeed. In `366648` at frame 7074
Dragon Tank 420, guarding, reached flame range of the attacking quad
cannon 377; the port's attack entered its aim state, and from frame
7077 its flame projectiles differ, while retail went on approaching. The replay's first recorded mismatch moves from 7100
to 8200.

### Note 184

The `privateGuard*` handlers return at `!getObject()->isMobile()`
(`ea-AIUpdate.cpp:4040-4044, 4074-4078, 4094-4098, 4120-4124`), and
`Object::isMobile` is false for an `IMMOBILE` object and for one
disabled in any way (`ea-Object.cpp:2902-2911`). The port refused
only an `IMMOBILE` unit. In `18-13-02` at frame 9059 a generic script
started team 47's sequential attack script, which group-idles the
team; its four Crusaders were `DISABLED_UNDERPOWERED`, so the moves
did nothing, `checkReadyTeams` found the team idle and activated it,
and at frame 9061 its OnCreate script ordered a guard of the outer
perimeter. Retail ignored the order; the port started four guards
and drew eight more random values. Separately, a missile diverted to
countermeasures sets `m_noDamage` (`ea-MissileAIUpdate.cpp:668`) and
its `detonate` passes `!m_noDamage` as `inflictDamage`
(`ea-MissileAIUpdate.cpp:395`), which skips `dealDamageInternal` and
the delayed damage (`ea-Weapon.cpp:1052-1087`). The port dropped the
flag, so at frame 9097 three tunnel-defender missiles that hit the
same flare splashed each other down to 75 health where retail left
them at 100. The replay's first recorded mismatch moves from 9100 to
10100.

### Note 190

`AIUpdateInterface::joinTeam` clears the state machine and only sets
a state again when the team has another member with an AI
(`reference/ea-AIUpdate.cpp:2550-2591`). With no such member,
`StateMachine::clear` leaves `m_currentState` NULL
(`reference/ea-StateMachine.cpp:351-370`). `updateStateMachine` then
fails on every call, whether it is sleeping or not
(`reference/ea-StateMachine.cpp:422-474`). `AIUpdateInterface::update`
takes any result that is not a sleep as `UPDATE_SLEEP_NONE`
(`reference/ea-AIUpdate.cpp:1022-1035`), so the AI updates every
frame until a command sets a state. `isInIdleState` still counts the
stateless machine as idle (`reference/ea-StateMachine.h:267`), while
`getCurrentStateID()` is `INVALID_STATE_ID`. The port kept the idle
state instead. Its `AIIdleState` and turret sleeps backed the AI off
to 1, 2, 4 and then 8 frames. In 05-01-50 the AI player's
reinforcement Quad Cannon 1395 joins its team alone at frame 9540.
Hooks in the rng build show its machine cleared there with no
`internalSetState` after it, and its AIUpdate returning 1 on every
frame from 9540 on. Missing one heap entry reordered the sleepy
updates, and at 9601 dock 179's approach queue advanced three
dockers instead of two. That added a third `findPositionAround`
draw, which moved Chinook 503 from 9604 and broke the recorded CRC
at 9700. The port now has an `AiStateId::Stateless` machine that
fails before any state update and is idle for `isIdle`. Its first
recorded mismatch moves from 9700 to 9900; the other replays are
unchanged.

### Note 191

A temporary `AI_MOVE_TO` runs on after its owner dies. Only
`AIMoveOutOfTheWayState::update` returns `STATE_SUCCESS` for an
effectively dead owner; `AIMoveToState::update` has no such check
(`reference/ea-AIStates.cpp:2076-2155, 2177-2182`). The AI's death
check calls `AIStateMachine::clear` and enters `AI_DEAD`, but `clear`
leaves the temporary state (`reference/ea-AIUpdate.cpp:1109-1117`,
`reference/ea-AIStates.cpp:1025-1035`). While that state returns
`STATE_CONTINUE`, `updateStateMachine` returns before
`AIDeadState::update` and its `setLocomotorGoalNone` can run
(`reference/ea-AIStates.cpp:868-881, 1515-1520`). The port ended
either kind of temporary state for a dead owner. In 18-13-02,
AmericaJetCargoPlane 1556 was shot down at frame 10012 during a
temporary move. Its B52Locomotor works when dead, and its
`JetSlowDeathBehavior` set its turn rate to zero. Retail kept it on
its path at its damaged speed of 75. The port gave it no goal, so it
circled toward its maintain position at its least speed of 60. Both
brake at the same rate from 109, so their positions agreed until the
plane reached 75 at frame 10064. There retail stopped braking and the
port braked on, and the transforms differed from frame 10065 until
the plane was destroyed at 10072. Only the move out of the way now
ends for the dead. A Chinook killed while it heads off the map
likewise keeps its temporary move, and keeps `OBJECT_STATUS_RIDER8`:
`ChinookHeadOffMapState::onExit()` takes no `StateExitType`, so it
does not override `State::onExit` and never runs
(`reference/ea-ChinookAIUpdate.cpp:185-189`,
`reference/ea-StateMachine.h:153`). The Chinook test that expected
the status to clear now expects it kept. 18-13-02's first recorded mismatch
moves from 10100 to 12200; the other replays are unchanged.

The same rule holds for a command that clears the leg: it leaves the
status set and the locomotor's allow-invalid-position flag on, so
`AIInternalMoveToState::onEnter` skips `adjustDestination`
(`reference/community-AIStates.cpp:1667`). In MD_USA02 the
`IDLE_ALL_UNITS` of the `Lose_END_Start_` script sent four Chinooks parked
off the map to an adjusted on-map point in the port; retail stops them
where they are. Stock MD_USA02 (was 15595) and ShockWave MD_USA02 (was
15568) now match to retail's end. Separately, `AIWanderState::update`
moves on through `AIInternalMoveToState::computePath`, which calls
`friend_startingMove` after `requestPath`
(`reference/community-AIStates.cpp:1606-1615`). The port's wander and
panic leg only requested the path, so after a temporary `AI_MOVE_TO` the
old path was destroyed that frame (`reference/ea-AIUpdate.cpp:1042-1066`)
and the unit stood still. MD_USA04's panicking terrorist 3503 diverged at
20213; it now matches to 30002.

### Note 193

`AIUpdateInterface::destroyPath` clears `m_isAttackPath` along with
the path (`reference/ea-AIUpdate.cpp:2025-2036`), and the movement
completed branch of `update` destroys the path the same way
(`reference/ea-AIUpdate.cpp:1040-1048`). `doPathfind` sets the flag
again after a successful `computeAttackPath`, which destroys the old
path first (`reference/ea-AIUpdate.cpp:441-453`). The port's
`destroy_path` and movement completion kept the flag.
`AIAttackApproachTargetState::updateInternal` reads it on every update
to choose whether to stop as soon as the weapon is in range and in
view (`reference/ea-AIStates.cpp:2673-2701`).
`privateMoveAwayFromUnit` destroys the unit's path before taking the
move-away path (`reference/ea-AIUpdate.cpp:3251-3256`). In 366648,
tunnel defender 2558 was approaching Dragon tank 1235 on an attack
path. At frame 9895 it was asked to move out of the way while already
moving away, and the temporary state's exit lost the new path. At
9896 retail aimed at once, since it was in range and in view, and
logged its `outOfWeaponRangeObject` check. The port still read an
attack path, asked for another one and walked on, so the pathfinder
queue differed from 9897. Both `destroy_path` and movement
completion now clear the flag, and `doPathfind` sets it again after
a successful attack path. The first recorded mismatch in 366648
moves from 9900 to 10000; the other replays are unchanged.

### Note 196

A docking unit that is deleted gives up its dock. `~AIUpdateInterface`
halts the AI machine before deleting it, so the current state's
`onExit` does not run (`reference/ea-AIUpdate.cpp:640-661`,
`StateMachine::halt` in `Common/StateMachine.cpp:755-765` of the EA
checkout). Deleting the states runs `~AIDockState`, which halts a
live dock machine, and `AIDockMachine::halt` calls `cancelDock` on
its dock (`GameLogic/AI/AIStates.cpp:6030-6036` and
`GameLogic/AI/AIDock.cpp:70-86`). `cancelDock` frees the unit's
approach place and, if it was the active docker, the dock
(`reference/ea-DockUpdate.cpp:380-408`). The port released the dock
only when the AI's death check or another command exited the dock
state. In 366648, GLA worker 388 was waiting at supply dock 214's
first approach place when it was killed, and its slow death removed
it at frame 9477 before its AI ran again. `DockUpdate::update` then
made the deleted worker the dock's active docker, so worker 4127,
which reached the second place at frame 9997, never got clearance
(`reference/ea-DockUpdate.cpp:415-428`). In retail it was let in and
asked for its path at frame 9998, the extra pathfind request that
moved the queue head from frame 9999. `process_destroy_list` now
cancels the dock of an object deleted in its dock state. The first
recorded mismatch in 366648 moves from 10000 to 10100; the other
replays are unchanged.

### Note 197

`AIAttackState::update` tells an object attack from a position
attack by `m_isAttackingObject`, not by its goal. An object attack
whose machine goal is null finds no victim, calls
`notifyVictimIsDead` and succeeds
(`reference/ea-AIStates.cpp:5594-5602`). `AIHuntState::update` hands
its `AIAttackThenIdleStateMachine` the scan's victim, null when the
scan finds no one (`reference/ea-AIStates.cpp:7154-7232`), so the
hunt's attack ends on that update. The sub-machine goes to its idle
state, and `AIIdleState::onEnter` draws its sleep offset
(`reference/ea-AIStates.cpp:1328`). The port took an attack with no
goal for a position attack, so the hunt's attack went on aiming at no
one, without the draw. Only an object attack records its victim's
team on entering (`reference/ea-AIStates.cpp:5529-5539`), and one
entered without a live victim fails at once, so the port now uses
that team to mark an object attack. In 15-07-24, Tank Hunter 765 was
hunting Tunnel Network 218 and died at frame 10364. At 10365 its scan
found no one, since a dead unit cannot attack. Retail's update-order
and idle-entry log shows the hunt machine's idle draw for 765 before
its AI's death check, and the port's RNG was one draw short from
there on. The first recorded mismatch in 15-07-24 moves from 10400 to
12200; the other replays are unchanged.

### Note 198

`CommandButtonHuntUpdate`'s weapon, special-power and enter hunts
ask `AIUpdateInterface::isIdle` before they act
(`reference/community-CommandButtonHuntUpdate.cpp:183, 200, 229`).
That is true when the machine's current state is `AI_IDLE`
(`reference/community-AIUpdate.cpp:3124-3132`). `getCurrentStateID`
and `isInIdleState` read `m_currentState` only
(`reference/community-StateMachine.h:255-256`); a temporary state is
held apart in `m_temporaryState` (`AIStateMachine.h:161, 182` in the
community checkout). So a unit whose move out of the way still runs
over its idle state counts as idle. The port's hunts used a helper
that also required no temporary state. In 00-31-22 at frame 9883 a
script told team 48 to hunt with its capture button. Red Guard 1003
was moving out of the way, a temporary state due to end at frame
10182. `setCommandButton`'s `aiIdle` leaves a temporary state in place
(`reference/community-CommandButtonHuntUpdate.cpp:135`). Retail then
found the unit idle, scanned, and started its ability on a target,
whose `aiIdle` drew a second `AIIdleState::onEnter` offset
(`AIStates.cpp:1333`). The port skipped the scan, so every later draw
moved by one. An `AIIdleState::onEnter` hook in the rng oracle logged
both of 1003's entries in that frame, each through
`AIUpdateInterface::privateIdle`. The hunts now use the AI's
`isIdle`. 00-31-22's first recorded mismatch moves from 9900 to
11300; the other replays are unchanged.

### Note 200

`StateMachine::isInAttackState` is `m_currentState ?
m_currentState->isAttack() : true` (`reference/ea-StateMachine.h:268`):
a machine with no current state counts as attacking, just as
`isInIdleState` counts it idle. `AIUpdateInterface::isAttacking` asks
it (`reference/ea-AIUpdate.cpp:3130-3133`), and `Pathfinder::moveAllies`
leaves an attacking ally where it is
(`reference/ea-AIPathfind.cpp:10112-10180`). The port's
`is_in_attack_state` was false for a stateless machine. In 05-01-50,
quad cannon 1395 joined its team alone and was left without a state
(note 190). At frame 10804, ally 1486's new path was blocked by an
ally and ran through 1395's cell, and the port told 1395 to move out
of the way. Retail left it where it was: its transform stayed the
same while the port's quad cannon drove off. 1395's moving goal then
changed the later searches of that frame, so the frame's pathfinder
cell count was 1915 in the port against retail's 1892 (rng oracle,
every frame). A stateless machine (or one not made yet) now counts as
attacking, which also applies to `getNextMoodTarget`'s
`AAS_Idle_Not_While_Attacking` check and `DeployStyleAIUpdate`'s
`isInAttackState`. 05-01-50's first recorded mismatch moves from
10900 to 11400; the other replays are unchanged.

### Note 204

`AIUpdateInterface::doPathfind` looks up its requested victim and
calls `computeAttackPath(pathfinder, victim, &m_requestedDestination)`
(`reference/ea-AIUpdate.cpp:441-446`). When the victim has gone the
pointer is null, but the position is not, so `computeAttackPath`
returns false only when both are missing (`:1815-1819`). Otherwise it
checks the position's range and view, then searches for a place in
range of it, at the ground layer's height (`:1853-1866, 1924-1927`).
The port gave up on any attack path whose requested victim no longer
resolved, so `doPathfind` fell back to an ordinary path onto the
position. In 00-03-45 at frame 11673, Scorpions 507, 715 and 964 had
attack paths queued for GLA arms dealer 299, which had become rebuild
hole 3110. Retail's three position attack searches took 1028 cells,
where the port's ordinary paths took 2425 (the decoded
`m_cumulativeCellsAllocated` of the rng oracle, every frame). The
queue head and tail agreed, and the Scorpions' transforms differed
from frame 11675. A gone victim now takes the position's attack
search. 00-03-45's first recorded mismatch moves from 11700 to 12300;
the other replays are unchanged.

### Note 205

A temporary `AI_MOVE_TO` that the mood matrix has turned into an
attack move also runs on after its owner dies. `AIMoveToState::update`
calls `aiAttackMoveToPosition` and then `AIInternalMoveToState::update`,
and neither checks for a dead owner (`reference/ea-AIStates.cpp:
2076-2139, 1767-1803`). Note 191 removed the port's dead check from the
plain temporary move, but the branch for a move that has become an
attack move still ended it. In 15-07-24, aggressive Tank Hunter 709
was on such a move, with `AI_ATTACK_MOVE_TO` its current state, when
delayed damage killed it at frame 12134. At 12135 its AI ran the
temporary move before the death check entered `AI_DEAD`. Retail kept
the temporary state, which returns `STATE_CONTINUE`, so
`AIDeadState::update` and its infantry slowdown (`scrubVelocity2D` to
0.8 of its speed, `reference/ea-AIStates.cpp:1515-1540`) never ran.
The port ended the move, and its dead state slowed the body from
12136. A search of the transform hash matched retail's frame 12137
only with the undamped velocity: x `4480A15D`, y `4522B493` and the
ground height `428177D3`. The first object difference was 709's
transform at 12137 (rng oracle, every frame), and the port matches
through 12205 with the fix. 15-07-24's first recorded mismatch moves
from 12200 to 13800; the other replays are unchanged.

### Note 208

A unit guarding a tunnel network comes out for what its tunnel's own
weapon attacks, and it leaves in a hurry. `AITNGuardMachine::
lookForInnerTarget` takes `currentTunnel->getAI()->getGoalObject()`.
For an armed tunnel attacking, that is its victim, which the port
keeps in its attack state, not in the machine's goal, so the port
read it as `machine_goal_object`. `AITNGuardIdleState::update` then
calls `exitObjectInAHurry`, not `exitObjectViaDoor`
(OpenContain.cpp:1060-1136). It does the same start: remove, door
countdown, start bone, orientation, layer, pathfind map, the idle
vehicle container, `ignoreObstacle(NULL)`, a second of ignored
collisions and `adjustToPossibleDestination`. But it has no physics
allowToFall toggle. Its path is [end bone, adjusted end] plus the
rally point, not [end, end]. And it gives the path to `doQuickExit`
(AIUpdate.cpp:3875-3888). That sets the goal path and the temporary
state `AI_FOLLOW_EXITPRODUCTION_PATH` for 10 seconds, and the
guard state stays current. `AIStateMachine::updateStateMachine` runs
the temporary state first and returns while it continues, so the
guard does not update until the path is done or the time runs out.
The port now keeps that `AIFollowPathState` in `TemporaryState::
follow`. In 00-03-45, Scorpions sat in tunnel 378 while it shot at
1236. Retail logged a `requestPath` for 1290 at frame 12241, and the
units came out one by one from that frame. The port first differed
at 12242, in 1290's transform. With the goal read, it came out, but
with the door's [end, end] path. Retail searched 2770 cells at 12242
and the port 2731, and a brute force of 1290's transform CRC at
12243 gave retail's yaw as -2.4609, turning the other way. Retail's
first path point was (4055, 1305), the end bone, and the port's was
(4055, 1295). With the hurried exit, the port's per-frame CRCs match
retail's from 12200 through 12306, and each frame's RNG draw count
matches. 00-03-45's first recorded mismatch moves from 12300 to
12500; the other replays are unchanged.

### Note 210

`AIAttackFireWeaponState::onExit` cancels a pre-attack only while
the current weapon's `getStatus()` is still `PRE_ATTACK`
(`reference/ea-AIStates.cpp:5320-5336`), the bayonet case of a target
that leaves range before the shot. `getStatus` is `PRE_ATTACK` while
the frame is before `m_whenPreAttackFinished`, or while the stored
status still is; a shot sets it to between shots or reloading
(`reference/ea-Weapon.cpp:2700-2776`). The port zeroed any nonzero
`pre_attack_finished_frame` on the exit, so a weapon that had just
fired lost the frame its pre-attack finished, which the object CRC's
weapon line carries. In 05-01-50 a SCUD launcher's
`DEMO_SCUDLauncherGunExplosivePlusOne` fired at frame 13123 as its
pre-attack finished; retail's weapon line at 13124 keeps
`m_whenPreAttackFinished 13123` where the port's had 0 (rng oracle,
every frame from 13100). The exit, and a turret's fire-state exit,
now ask the weapon's status at the current frame. The first recorded
mismatch moves from 13200 to 14500 in 05-01-50, from 14500 to 15100
in 00-41-30 and from 16700 to 17000 in 12-11-35; the other replays
are unchanged.

### Note 215

`MobMemberSlavedUpdate::update`'s catch-up branch compares the
member's goal with its moving nexus's through
`AIUpdateInterface::getGoalPosition`, which is the state machine's
goal position (`reference/ea-MobMemberSlavedUpdate.cpp:227-241`,
`reference/ea-AIUpdate.h:656`). Only a member whose goal is more than
five cells from the nexus's is sent to the nexus's goal. The port
read `Pathfinder::goalPosition`, the middle of the pathfinder's goal
cell, for both. In 00-03-45 at frame 13053, rock-throwing mob member
3429 lagged behind its moving nexus while it moved out of the way
toward (2195, 985), 10 from the nexus's goal (2195, 995). Retail left
it to its move. The port found no goal cell for the member, measured
from the origin, and sent it to the nexus's goal, which queued a path
retail never asked for: the pathfinder queue's head and tail were
one ahead at the frame 13054 CRC while the objects and RNG still
matched (rng oracle, every frame). Both goals are now the machine's.
00-03-45's first recorded mismatch moves from 13100 to 13300.

### Note 218

`AIUpdateInterface::privateAttackObject` sets the command's shot
limit on the current weapon once `AI_ATTACK_OBJECT` is set
(`ea-AIUpdate.cpp:3438-3441`), whether or not `AIAttackState::onEnter`
got that far. When `chooseBestWeaponForTarget` finds no weapon that
can hurt the victim, `onEnter` returns `STATE_FAILURE` before its own
reset (`ea-AIStates.cpp:5549-5556`), and the primary stays current.
Its limit is still lifted to `NO_MAX_SHOTS_LIMIT`. The port set the
limit only for orders with an explicit one, so a plain
`aiAttackObject` whose attack failed on entry left the old limit in
place. In 18-13-02 at frame 15045, Jarmen Kell 2270's mood picked
Crusader 3371. His `SNIPER` rifle does no damage to it, and his
pilot-killing slot does not accept the AI source. Retail logs the
attack and lifts the rifle's `m_maxShotCount` from 2147483646 to
2147483647; the port kept 2147483646 from frame 15046. The objects
now match through frame 15085. There, the port's `SlavedUpdate`
drone respawn draws differently: retail draws `SlavedUpdate.cpp:384`
where the port draws `ocl.rs:829`. The port then makes three more
objects, so its Hellfire drone ids are 3 higher.

### Note 220

`AIGroup::queueUpgrade`, which `MSG_QUEUE_UPGRADE` runs on the
selection, asks `UpgradeCenter::canAffordUpgrade` for each member in
turn and skips one whose player cannot pay
(`GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:
3068-3107`, `reference/ea-Upgrade.cpp:433-456`). `ProductionUpdate::
queueUpgrade` asks only for a player upgrade (`reference/
ea-ProductionUpdate.cpp:273-306`); for an object upgrade it withdraws
whatever is left. The port called it for every member without the
group's check. In 18-13-02 at frame 14936 a player with 2,370 credits
ordered the 500-credit Hellfire drone on seven selected Humvees.
Retail queued four; the port queued seven, the fifth for the last 370
credits and two for nothing. Money and production queues are not in
the CRC, so nothing showed until the upgrades finished at frame 15085:
retail made drones 3931 to 3934, the port three more, and every later
id was off by three. The dispatcher now makes the group's check.
18-13-02's first recorded mismatch moves from 15100 to 15900.

### Note 222

`AIUpdateInterface::aiDoCommand` drops every command for an
effectively dead object (`isAllowedToRespondToAiCommands`,
`reference/ea-AIUpdate.cpp:2596-2629`), so `privateAttackObject` and
its closing `setMaxShotCount` never run. The port's attack entry
returned early for a dead object but reported the attack as started,
and its callers then set the order's shot limit. In 00-03-45 at frame
13462 `MobMemberSlavedUpdate` ordered the dying mob member 3432 onto
its nexus's remembered victim with 999 shots (note 217). Retail's rock
weapon kept `m_maxShotCount` 2147483647; the port's took 999. The
entry now reports that no attack started. 00-03-45's first recorded
mismatch moves from 13500 to 14900.

### Note 239

`AIGroup::groupAttackPosition` orders each rider of a container whose
passengers may fire to attack the position when the position form of
`WeaponSet::getAbleToUseWeaponAgainstTarget` allows it
(`AIGroup.cpp:2223-2282`, `reference/ea-WeaponSet.cpp:574-760`). That
form treats the target as ground (`WEAPON_ANTI_GROUND`), tests only the
current weapon's range (a rider of an enclosing garrison from the
free fire point closest to the position), rejects an immobile or
contained source out of range, and with a damage weapon that can hit
the ground allows the attack with no damage estimate. The port stopped
the replay there instead. Golden reached it at frame 22907; its first
recorded mismatch is now 24800.

### Note 242

`AIUpdateInterface::isMovingAwayFrom` and `privateMoveAwayFromUnit`'s
early return count the two units being made way for only while the
temporary state is `AI_MOVE_OUT_OF_THE_WAY`
(`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate.cpp:3180-3188`).
The port accepted any temporary state, so a unit on a temporary
move, busy, or leaving a tunnel by its exit path ignored another
request from a unit it had last made way for. No corpus replay
changes.

### Note 243

`AIUpdateInterface::setCanPathThroughUnits(true)` also clears
`m_isBlockedAndStuck` (`AIUpdate.h:574`), and apart from the
constructor every write of `m_canPathThroughUnits` goes through it. The
port set the flag alone, so a unit made stuck while moving out of the
way (`AIMoveOutOfTheWayState::computePath` allows pathing through units
when stuck) stayed stuck. In 00-03-45, Quad Cannon 6179 became stuck at
16930. When its temporary state ended at 17145, its guard went
Return, Inner and then Outer, whose attack's `AIAttackPursueTargetState::computePath`
returned false for the stuck unit. Each nested check then bounced it
between aim, pursue and approach until the transition depth limit
failed the attack, and Return was entered again with an extra draw.
Retail's transition log (a `friend_checkForTransitions` hook) shows the
pursuit continuing at the third nested check. 00-03-45's first
recorded mismatch moves from 17200 to 18600.

### Note 245

A nested `AIAttackState` (an attack move's, hunt's or guard's) reads
its victim from the sub-machine that runs it, whose goal object
`AIUpdateInterface::transferAttack` does not change: it moves only
`m_currentVictimID`, the AI machine's own goal and the turrets
(`reference/community-AIUpdate.cpp:4200-4220`). The fire state's
patch 1.01 retarget then points the attack machine at the current
victim (`reference/community-AIStates.cpp:5289-5299`). So when a shot
kills a GLA building, the attack machine aims at the rebuild hole, but
the owner's goal is still the building. The next
`AIAttackState::update` finds that goal gone, calls
`notifyVictimIsDead` and succeeds
(`reference/community-AIStates.cpp:5643-5648`). The attack move's
sub-machine goes idle, drawing its idle offset, and a new attack's
`onEnter` resets `m_maxShotCount` to `NO_MAX_SHOTS_LIMIT`. The port
kept a single goal for both machines and went on firing at the hole.
`AttackState::owner_goal` now holds the owner's goal while the two
differ. In 15-07-24 at frame 15427, Colonel Burton 2263, attack-moving,
killed a Stinger site (its hole is 3556); retail drew an `AIIdleState`
offset between two dock approach searches, and Burton's sniper rifle
showed `m_maxShotCount` 2147483647 against the port's 2147483594.
15-07-24's first recorded mismatch moves from 15500 to 15800. The
other replays are unchanged.

### Note 250

`StateMachine::isInGuardIdleState` asks the current state's
`isGuardIdle`, which only `AIGuardState` overrides (`AIGuard.h`), so a
retaliating guard (`AIGuardRetaliateState`) and the tunnel network's
guard are never guard-idle. The port counted a retaliating guard in its
idle stage, so `DeployStyleAIUpdate` unpacked the unit, and the deploy's
busy state kept the guard from scanning. In 00-31-22, Nuke Launcher
5325 reached its retaliate guard's idle at 16551; retail scanned at
16563 and attacked 5949, which failed at 16578 into Outer, GetCrate and
Return with a draw. 00-31-22's first recorded mismatch moves from 16600
to 18700.

### Note 254

Every check of a move's adjust-destination flag goes through
`AIInternalMoveToState::getAdjustsDestination`, which says no for a
parachuting object or one whose AI is not allowed to adjust
(`ChinookAIUpdate::isAllowedToAdjustDestination`: landed, or a
locomotor allowing invalid positions). The port tested parachuting only
on entering the move. In 00-03-45, AmericaParachute 7491 claimed
aircraft-goal cells when its path arrived at 18394 and its move ended at
18403, which retail never does (hooks on updateGoal and
updateAircraftGoal); a cell info it kept left the pool 8 short from
18500. 00-03-45's first recorded mismatch moves from 18600 to 19800.

### Note 259

`AIGroup::groupDoSpecialPower`, which runs `MSG_DO_SPECIAL_POWER`,
calls a member's `doSpecialPower` only if
`ActionManager::canDoSpecialPower(obj, template, CMD_FROM_PLAYER,
options)` allows it (`AIGroup.cpp:2660`). That call uses the default
`checkSourceRequirements = true`, so the object needs a module of the
power's type (`hasSpecialPower`, its construction-time
`m_specialPowerBits`) and the power's module must be fully charged
(`getPercentReady() >= 1`). Only the no-target kinds pass: remote
charges, CIA intelligence, communications download, dirty-nuke
detonation, battle plans and the Baikonur launch. A member that uses
its power then calls `friend_setUndetectedDefector(FALSE)`. The port
checked only the required science, so every click fired. In
`!Golden Replay #1`, player 2 clicked its strategy center's (377) CIA
intelligence at 27989 and again at 27994. Retail ignored the second
click because the power was recharging. The port ran
`activateSpyVision` again, and its `setVisionSpied` refreshes gave
player 2's bit to the looks of 1654 cells' worth of enemy objects.
27995 is the first differing frame: all objects and rng draws matched,
but the partition CRC did not (retail 916C32E2, port 798EDAAC). The
`generalszh-part.exe` row digests for 27995 show the same rows. The
at-location and at-object forms (`canDoSpecialPowerAtLocation` and
`canDoSpecialPowerAtObject`) still check only the science. Golden's
first recorded mismatch moves from 28000 (recorded 28027) to 28800
(recorded 28834).

### Note 261

`AIHuntState` and `AIAttackAreaState` run an `AIAttackThenIdleStateMachine`
whose idle state (`DO_NOT_LOOK_FOR_TARGETS`) is entered when an attack
ends. Its first update calls `doInitIdleState`, which, the outer machine
not being idle, skips the ground fix-up but still ends with
`setLocomotorGoalNone` and `setCurrentVictim(nullptr)`
(`AIStates.cpp:1340-1389`, `:1395-1398`); the hunt calls the sub-machine
every frame (`:7301`). The port's hunt idle did nothing, so the
locomotor goal of the ended attack stayed. In 15-07-24, the attacks of
MiG 5052 and two other hunters on Stinger Site 251 ended at 17870; at
17871 retail's MiG lost its goal and turned at its full rate to circle,
while the port's kept flying at the victim's old position, and its
transform differed from 17872. 15-07-24's first recorded mismatch moves
from 17900 to 21500.

### Note 263

`AIGroup::groupToggleOvercharge` calls `OverchargeBehavior::toggle`,
which is `enable(!m_overchargeActive)`. Turning an overcharge on
extends every `PowerPlantUpdate`'s rods, gives the controlling player
the template's `EnergyBonus` (`Player::addPowerBonus`) and wakes the
module every frame (`setWakeFrame(UPDATE_SLEEP_NONE)`); turning it off
retracts the rods, takes the bonus back and sleeps the module forever.
`update` turns it off the same way once health falls below
`NotAllowedWhenHealthBelowPercent`, but its own `UPDATE_SLEEP_NONE`
return overrides that sleep. `onDelete` takes an active overcharge's
bonus back, and `onCapture` moves it from the old owner to the new
one unless the object is disabled (`OverchargeBehavior.cpp`). The
port's `MSG_TOGGLE_OVERCHARGE` only flipped `m_overchargeActive`, so
the module, asleep since construction, never drained health and the
player got no bonus. In `!Golden Replay #1`, player 6 overcharged
Tank_ChinaPowerPlant 491 and from 28774 retail drained
`1500 * 3% / 30` = 1.5 health a frame from it. Golden's first recorded
mismatch moves from 28800 (recorded 28834) to 40800 (recorded 40831),
and its rng window bgold-rng28700 now matches every draw and
per-frame CRC through 28804.

### Note 269

A position attack's `APPROACH_TARGET` exits the attack sub-machine with
failure (`EXIT_MACHINE_WITH_FAILURE`, `ea-AIStates.cpp:367-373`), in
range or not: `AIAttackApproachTargetState::updateInternal` returns
the internal move's result for a position, and
`AIInternalMoveToState::update` fails a move that was waiting for a
path when none came. The port kept a workaround from when its
position orders entered the approach directly: a failed approach at a
position in range went to aim instead. Both attack constructors now
start in aim, as `initDefaultState` does, so the workaround only hid
the failure. In `!Golden Replay #1`, Aurora 9338's attack path to
(3907.7, 1390.7) came back empty at 40705; at 40706 retail's
approach failed, the attack failed and the jet entered idle
(`AIIdleState::onEnter` drew its sleep offset), while the port aimed
and fired again. Its transform differed from 40708. Golden's first
recorded mismatch moves from 40800 (recorded 40831) to 43800
(recorded 43831).

### Note 270

`AIDeadState::onEnter` ends with
`TheScriptEngine->notifyOfObjectCreationOrDestruction()`
(`ea-AIStates.cpp:1508`), so the frame a unit's AI goes dead moves
`m_frameObjectCountChanged` and every cached unit-count condition
(`evaluatePlayerHasUnitTypeInArea` and the like) counts again. The
port's dead-state entry did not, so such a condition kept its cached
answer until the object was destroyed a frame later. In 00-31-22,
player 3's last Artillery in `CombatZone` (10309) went dead at 24073;
retail's China "Guard Base After Artillery" generic script for team
291 counted none there at once and ran `TEAM_GUARD_AREA` that frame,
drawing Gattling tank 10872's two guard scan offsets at 24073, while
the port's reused its cached false until 24074. 00-31-22's first
recorded mismatch moves from 24100 to 36400, and its rng window
b0031-rng24000 matches every draw and per-frame CRC through 24104.

### Note 277

Blocked speed within a formation.
`AIUpdateInterface::calculateMaxBlockedSpeed`
(reference/ea-AIUpdate.cpp:1286-1291) scales the speed a blocked unit
may keep by 0.55 when the blocker shares its non-zero formation ID
("don't let formations crowd each other"), and only then applies the
current cap. The port omitted the factor ("no unit is in a formation
yet"), although group moves now assign formation IDs. Evidence (Golden,
window bgold-rng49200, rng xf hook): radar van 9212 is blocked at 49264
with `m_curMaxBlockedSpeed` 0.05787. The port scrubbed its velocity to
the bumped limit 0.05498 (0.05787 × 0.95), but retail scrubbed it to
0.0302 (0.05787 × 0.55 × 0.95). Retail PH at 49265 shows vel y
BCF7438F. The y position split at 49265 (retail 44F32C45, port
44F32B7A). Change: `physics::calculate_max_blocked_speed` applies the
formation factor in a new helper, `max_blocked_speed`, using the
source's comparison (`maxSpeed > cap` returns the cap). Regression
test:
`physics::tests::a_unit_blocked_by_its_own_formation_keeps_to_55_percent`.
First mismatch: Golden 49300 (recorded 49328) → 53200 (recorded 53235).
366648 (13501 frames) and 00-03-45 (20866) still complete.

### Note 285

Stealth mood delay and special-power stealth.
`AIGroup::groupMoveToPosition` and `groupIdle` (AIGroup.cpp:1759-1779,
2105-2125) put off a combat stealth unit's next mood check, with a
`GameLogicRandomValue(0, LOGICFRAMES_PER_SECOND)` draw, only when
`AIUpdateInterface::canAutoAcquireWhileStealthed` is false. That
function (AIUpdate.cpp:4483-4488) is true when the object's stealth is
`GrantedBySpecialPower`, before it looks at the AI's `Stealthed` flag.
Every unit that is a GPS Scrambler candidate inherits
`DefaultThingTemplate`'s `ModuleTag_DefaultStealthUpdate`
(`GrantedBySpecialPower = Yes`), so a unit the scrambler has given
`CAN_STEALTH` never takes the delay. The port read only the data flag
("a special-power grant is not modelled"). Evidence (Golden, window
bgold-rng55100): at 55196 a player moves inferno cannons 17970 and
17686, which hold `CAN_STEALTH` from the scrambler. The port drew twice
from `group.rs` (the stealth delay); retail drew nothing there, and the
random stream split. Change: `ai::group::delay_stealth_mood_check`
answers `canAutoAcquireWhileStealthed` from the stealth module's
`granted_by_special_power` first, as `ai::mood` already does.
Regression test:
`w58_dispatch_orders::a_special_power_stealth_grant_does_not_delay_the_mood_check`
(fails without the fix). First mismatch: Golden 55200 (recorded 55234)
→ 56600 (recorded 56631). 366648 (13501 frames) and 00-03-45 (20866)
still complete.

### Note 293

A player's located or targeted special power waits for its recharge.
`AIGroup::groupDoSpecialPowerAtLocation` and `...AtObject`
(reference/checkouts/ea/GeneralsMD/.../AI/AIGroup.cpp:2676-2756) fire a
member's module only when it has one for the power and
`ActionManager::canDoSpecialPowerAtLocation` / `...AtObject` with
`CMD_FROM_PLAYER` and `checkSourceRequirements` pass
(Common/RTS/ActionManager.cpp:1460-1660): `hasSpecialPower` of the
type, `getPercentReady() >= 1` (which starts a shared power's player
frame), then the kind rules (location: no drop into water, damaging
kinds not into the shroud, spy satellite / radar scan / spy drone /
helix napalm only `isPointOnMap`, Baikonur always, object-target kinds
never; object: live target first, then the charge, then
`isObjectShroudedForAction` and the per-kind target rules), and the
member then clears its undetected defector flag. The port's
MSG_DO_SPECIAL_POWER_AT_LOCATION / _AT_OBJECT handlers went straight to
the module, so a command center's spy satellite scan clicked again 90
frames after the first made a second SpySatellitePing (c1 and c4, frame
181). The client-side checks in client_action.rs now share their kind
rules with the logic gates, and `isPointOnMap` is now
`Region3D::isInRegionNoZ` of `getExtent` (strict, from the origin)
instead of "inside a partition cell". Kept: the at-object form still
adds COMMAND_FIRED_BY_SCRIPT to the options (retail passes the
message's options to `mod->doSpecialPowerAtObject`); unchanged, not
measured. Tests: special_power_dispatch_readiness.rs
`a_location_power_waits_for_its_recharge_before_a_click_uses_it`,
`a_spy_satellite_off_the_map_is_not_used`.

### Note 296

**`aiEvacuate` goes through `aiDoCommand`** (`AIGroup.cpp:2475-2508`,
`ea-AIUpdate.cpp:2759`). New `AiCommand::Evacuate`.
`ai::evacuate::ai_evacuate` and `evacuate_command_passes` first ask
`isAllowedToRespondToAiCommands`, then pass the command to the
overrides (`jet::intercept_command`). An assault transport's default
arm resets the transport for a non-AI source
(`AssaultTransportAIUpdate.cpp:83-115`). So a Listening Outpost told to
attack-move and then evacuate no longer resumes the attack move. This
was the extra idle draw at d3 frame 3995. The script team-evacuate uses
the same gate. Test:
`assault_transport_follow_path::a_player_evacuate_forgets_an_attack_move`.

### Note 305

Tunnel guards (d5 10620; 5 return draws, AITNGuard.cpp:578):
lookForInnerTarget asks as ATTACK_TUNNEL_NETWORK_GUARD. That type skips
the range rejection WeaponSet.cpp:736-740 applies to contained,
immobile and spawn-weapon sources. New
`is_able_to_attack_specific_object_as_tunnel_guard`. Test: new
tests/contain/tunnel_guard_attack_range.rs.

### Note 308

d3 24450 (hunt): `AIHuntState::update`'s scan does
`m_huntMachine->setGoalObject(victim)`. That is the owning machine's
goal, which AIAttackState::update passes on to its attack
(ea-AIStates.cpp:5596-5656). The port now sets `owner_goal`; before, it
overwrote the attack's own goal. That left a hunter attacking a dead
structure's rebuild hole. Test: attack_move_transferred_victim.rs
`a_hunt_that_scans_after_the_kill_attacks_the_hole` (fails without the
fix).

### Note 310

Clear the goal object and position when an AI idles. d5 18051 (mob
member 3361). Cause: `privateIdle` calls `StateMachine::clear()`, whose
`internalClear` forgets the goal object and zeroes the goal position
(ea-StateMachine.cpp:326-331). `ai_idle_from` kept both. What diverged:
a mob member idled by its idle nexus kept the position of the aircraft
it had tried to attack. `MobMemberSlavedUpdate`'s catch-up check
(`goalDelta.length() > 5 cells`) therefore saw it as already headed
near the nexus's goal, and it asked for no path. Retail's zeroed goal
made it move. Evidence: or16 hooks on the catch-up (0x6ae9e2) and on
`AIStateMachine::clear` (0x5cbe00) showed retail's goal at 0 after each
`aiIdle`. Test: team_stop_idles_slaves.rs
`idling_a_slave_clears_its_goal`. Result: d5 now diverges first at
22747.

### Note 326

f6 33119 (mood wake): matches all 40000 frames. Retail's awaken hook
(friend_awakenUpdateModule) caught the AI's wake at 33115. The wake
moves to 33116 and comes from `AIUpdateInterface::joinTeam` (call
0x5ab680, from AIPlayer's reinforcement path at 0x774356). The cause is
`AIStateMachine::clear`. It ends with
`friend_notifyStateMachineChanged`, whose `wakeUpNow` (0x5a8e90) wakes
an AI that was asleep past the next frame. `ai_team.rs` `join_team` now
calls `ai::moving::wake_up_now` after the clear. Test:
`reinforcement_join_team::joining_a_team_wakes_a_sleeping_reinforcement`.
It fails without the fix (left 14, right 1).

### Note 340

A waypoint attack-follow path that ends in the same update as its
attack draws idle offsets three times. Object 13435 is a
Tank_ChinaInfantryTankHunter on an attack-follow waypoint path. At
frame 31127 its sub-machine attack ended, and the path ended in the
same update. Retail draws three idle offsets, in this order: (1) The
attack's end puts `m_attackFollowMachine` into `AI_IDLE`. This is the
first draw. (2) The main machine goes to `AI_IDLE`, which runs
`AIAttackFollowWaypointPathState::onExit`. That calls
`m_attackFollowMachine->setState(AI_IDLE)`
(`reference/ea-AIStates.cpp:4499-4503`).
`StateMachine::internalSetState` exits and re-enters the idle state
even though it is already idle (`reference/ea-StateMachine.cpp:563`),
so this draws a second time. (3) The main `AIIdleState::onEnter` draws
the third offset. The port draws the main idle before
`leave_attack_idle`'s sub-machine draw, and then exchanges the two
offsets. It skipped that exchange when an attack had been running at
the start of the update (`follow_attacking`, and
`attack_move_attacking` / `early_jet_end` for attack-move). The reason
given was that the attack's end had "already drawn the sub-machine's
offset first". That ignores the second draw from `onExit`. As a result,
the main idle took offset 51 where retail's was 12. The unit slept
until 31214 instead of 31202 (60 + 12 in retail). That changed the
order of the sleepy updates from 31202 onward. Then at 31229 the turret
idle-scan draws of 12917 and 3627 swapped places in the random stream,
and the CRC diverged at 31238 (object 15411's transform).
`AIAttackMoveToState::onExit` has the same unconditional
`setState(AI_IDLE)` (`:3589-3593`), so the exception is gone for
attack-move as well. That includes the jet that runs out of
special-reload ammunition, whose early exit draws no attack-end offset;
the swap is right there too. Change: In `crates/logic/src/ai.rs`,
`leave_attack_idle` now always exchanges the sub-machine and main idle
offsets when the main idle was entered. The `sub_drew_before_main`
parameter is gone, along with `follow_attacking`,
`attack_move_attacking` and `early_jet_end`. The doc comment cites the
retail source.

### Note 356

A mood target's firing line is checked with the current weapon.
`PartitionFilterLineOfSight` calls `isAttackViewBlockedByObstacle`,
whose terrain check from the attacker's top to the victim's centre
runs when `attacker->getCurrentWeapon()` is set
(ea-AIPathfind.cpp:9384). The port tested the PRIMARY slot, so a unit
armed only in SECONDARY (locked current by `LockWeaponCreate`, e.g.
the Infantry general's Tiger Shark) skipped it. In x1-twilight-ffa8
the Tiger Shark 1140 took Humvee 812 below a ridge at 4918 where
retail logged `getNextMoodTarget() - 1140 is attacking 629`, and
fired at 4925. x1 4926 -> none; w1 6687 -> 12993; w2 8923 -> 13947.
Test `mood_secondary_line_of_sight`.

### Note 357

A guard order clears a retaliating machine before refusing a held unit.
`aiDoCommand`'s guard cases (ea-AIUpdate.cpp:2770-2833) call
`state->clear()` when the current state is `AI_GUARD_RETALIATE`, before
`privateGuardPosition` ignores a unit that is not `isMobile`
(:4040-4041). A held unit (BattleBusSlowDeath's second life) is left
with no current state, which `isInIdleState` counts as idle
(ea-StateMachine.h:267), so the next damage nearby recruits it to
retaliate again. The port refused first and kept it in guard. Golden
Replay #1 (Battle Bus 58667, guard order at 137878): computed 137900
-> none; all ten 1.04 replays now match to the end. Tests in
`w58_retaliation`.

### Note 360

An enter whose move fails goes idle even with its goal in the air.
`AIEnterState::update` keeps waiting for a goal above the ground only
when its move succeeded (`code == STATE_SUCCESS`, ea-AIStates.cpp:6354).
A move with no path and none coming fails
(`AIInternalMoveToState::update`, :1787-1803), and the state then fails
to idle. The port waited on any ended move. In w2-homeland-2v2, a
script told tunnel defender 79126 to enter Battle Bus 49246 at 13889,
while it was moving out of the way. The new enter path was taken by
that temporary state. At 13945 another unit's `moveAllies` made it
move out of the way again: `setTemporaryState` exits the old state,
whose `onExit` destroys the path, and the new state fails for want of
one. Retail's enter then failed at 13946, and `AIIdleState::onEnter`
drew its offset; this was confirmed with the idle hook on the rng
build, where 79126 enters idle before the supply truck's
`findPositionAround`. The port kept entering. w2 13947 -> none. Test
`ai_module_commands::an_enter_whose_move_fails_goes_idle_with_its_goal_in_the_air`.

### Note 365

The AI keeps two guard target slots.
`AIUpdateInterface` keeps `m_guardTargetType[2]` with
`m_locationToGuard`, `m_objectToGuard` and `m_areaToGuard`
(AIUpdate.cpp; AIStates.cpp:6789, 6936, 7067). `aiGuard*` writes
the target into slot 1 when it is empty, else into slot 0, and the
guard state reads its target from slot 1. Leaving `AIGuardState`,
`AIGuardRetaliateState` or `AITunnelNetworkGuardState` calls
`clearGuardTargetType`, which shifts slot 0 into slot 1 and empties
slot 0. So a guard order given while a unit already guards (or
after a tunnel guard) can make the new state guard the *previous*
target, or nothing (slot type NONE → position 0,0,0), instead of
the ordered one. The port stored only the current target. It now
keeps the two slots (`GuardTargetType`,
`AiState::{guard_target_types, location_to_guard,
object_to_guard}`), xfers them in the retail AIUpdate order and
registers them in the snapshot extras. Crafted h1 (toxin/scud 3v3)
moved from 8848 to 9694. Test:
`tunnel_guard_attack_range::a_guard_order_to_a_tunnel_guard_guards_nothing`.

### Note 368

A state change inside an update cancels that update's sleep.
`StateMachine::updateStateMachine` (`ea-StateMachine.cpp:446-455`)
compares the current state before and after `update()`. If the
update called `setState`, it ignores whatever the update returned,
sleep included, and treats it as `STATE_CONTINUE`, so the new state
runs on the next frame. The idle states of the guard machines rely
on this. Told of a crate they made (`AIGuard.cpp:730-734`,
`AIGuardRetaliate.cpp:683-686`, `AITNGuard.cpp:700-704`), they do
`setState(..._GET_CRATE)` and then `return
STATE_SLEEP(m_nextEnemyScanTime - now)`. The crate state finds no
crate and goes on to the return. That return's move therefore
starts on the next frame, not one scan period later. The port's
idle stages returned the sleep whenever the chain left them, so the
returning unit stood still for up to `GuardEnemyScanRate` frames.
In crafted h1-toxin-scud-3v3, the Demolition AI's quad cannon 3256
killed something next to its tunnel at 19550. Retail had it walking
at 19552; the port slept until 19565. The port now continues when
the stage changed, in both `guard.rs` and `tunnel_guard.rs` (the
retaliation guard shares `guard.rs`). If the chain ends back in
idle, the sleep stands, to the scan time idle drew on its re-entry.
Regression test:
`tunnel_guard_attack_range::an_idle_guard_sent_back_by_its_crate_does_not_sleep`.

### Note 399

A failed attack-follow path still idles its sub-machine (matches
the original, AIStates.cpp `AIAttackFollowWaypointPathState`).
onEnter clears the attack-follow sub-machine and sets it to AI_IDLE
(one idle sleep draw), then runs the base follow-path onEnter. If
that fails (the last waypoint fails adjustDestination, or the unit
is IMMOBILE) the main machine goes to AI_IDLE. onExit runs first
and sets the sub-machine to AI_IDLE again (a second draw), and then
the main idle draws a third. The port now enters the sub-machine
idle in `ai_attack_follow_waypoint_path` itself, not on the first
follow update. On failure it leaves through `leave_attack_idle`,
which reproduces the second draw and swaps it with the main offset.
The follow update no longer draws on its moved-on branch. Measured
on crafted10 o4-deathvalley-eight-generals-ffa8: rebel 1860's mood
turns its team path into an attack-follow path at 9042, and retail
draws 23, 16 and 43 where the port drew once. o4 went from
diverging at frame 9043 to matching all 74,708 frames. Test:
deploy_attack_follow::a_failed_attack_follow_enters_its_sub_machine_s_idle_on_entry_and_exit.

### Note 409

StateMachine::clear of a wander-in-place, repulsor flight or exact
path runs only onExit.
The port entered AI_IDLE there and drew an idle sleep offset
(`ea-StateMachine.cpp:351-370`, `ea-AIStates.cpp:2336-2344, 4334-4345,
4738-4741`). A panicking civilian killed on GC_DemolitionGeneral frame
207 drew one. The ChinookFlight branch still enters idle and was not
checked.

### Note 417

An attack's exit clears the AI machine's goal object.
`AIAttackState::onExit` ends with `friend_setGoalObject(NULL)` on the
AI's own machine, whichever machine the attack ran in
(`AIStates.cpp:5738-5767`). A tunnel guard's return stage sets its
tunnel as that goal (`AITNGuard.cpp:593-594`), and `getEnterTarget`
hands the goal to `OpenContain::onCollide`. When an inner attack is
given up or gives way to an aggressor, its exit drops the tunnel: the
guard no longer enters it on touch, and a later temporary move goes to
its own position. The port's `exit_attack` kept the goal. Found twice:
crafted ShockWave a6-dogsofwar-2v2 (first mismatch 11131, now a match;
SW28) and stock p1-fallenempire-hard-ffa4 (a recruited tunnel defender
moved toward its old tunnel at 8925, first mismatch 8927 → 22283; ST11).
Tests: `a_tunnel_guard_inner_attack_giving_way_to_an_aggressor_forgets_the_tunnel`
and `a_tunnel_guards_given_up_attack_forgets_the_tunnel`.

### Note 429

A squad attack's next victim is a living squad member.
`PartitionFilterAcceptOnSquad` also refuses effectively dead objects
(`ea-PartitionManager.cpp:5265-5268`); `choose_victim` skips them
(MD_CHI02 486 -> 2170).

### Note 434

A player's attack move clips its goal into the map.
`AIUpdateInterface::privateAttackMoveToPosition` sets its goal through
`setGoalPositionClipped`, which keeps a player's goal half a partition
cell inside the map. The port set it unclipped, so an attack move
ordered off the map edge adjusted the units' goals from the first
pathfind row (crafted r4-bitterwinter-long-1v1 15151 -> match). Test:
`player_move_clip::a_player_attack_move_is_clipped_inside_the_map`.

### Note 438

An exact waypoint path's own move goal stays zero.
`AIFollowWaypointPathExactState::onEnter` gives the waypoint to the
machine's goal (`getMachine()->setGoalPosition`) but never to its own
`AIInternalMoveToState::m_goalPosition`, which keeps the constructor's
zero (`AIStateMachine.h:253`, `AIStates.cpp:4287-4330`). Every repath
of the state requests that zero (`AIStates.cpp:1607`). A script that
deletes a follower takes its path away (`GameLogic::destroyObject`
destroys the path), and its update still runs that frame: retail asks
for a path to (0, 0, 0), which fails `validMovementPosition` or the
quick check and ends in `findClosestPath` (hooked: 4835 and 3372
cells for MD_CHI05's deleted CINE_Invaders01 members 340 and 334 at
1234), so the pathfinder queue stops after three requests. The port
seeded the state with the waypoint. MD_CHI05 and MD_CHI05_Intro 1235
-> 3000, MD_USA01 and MD_USA01_CINE 398 -> 3000. Test:
`an_exact_path_follower_repaths_to_its_states_zero_goal` (object.rs).

### Note 449

A computer player's sleeping unit ignores a hunt, attack-area or attack-team order.
`AIUpdateInterface::aiDoCommand` (AIUpdate.cpp:2626) first asks
`isAllowedToRespondToAiCommands` (AIUpdate.cpp:2596): the dead
refuse, and so does a unit whose mood matrix has MM_Controller_AI
and MM_Mood_Sleep unless the command is
AICMD_MOVE_TO_POSITION_EVEN_IF_SLEEPING. `aiHunt`, `aiAttackArea`
and `aiAttackTeam` go through it, and the port's refused only the
dead. ShockWave Training01's TEAM_HUNT at 894 on a sleeping patrol
never starts in retail (a hook on `privateHunt`, 0x5acf10, logs no
call); the port entered AIHuntState and drew its scan time. The
overriding modules' work before their own gate stays first (assault
transport reset, `JetAIUpdate::getProducerLocation`, Chinook
`setAirfieldForHealing(INVALID_ID)`, the dozer's
ACTIVELY_CONSTRUCTING bit). Training01 first mismatch 894 -> match.
Test:
`command_button_hunt::a_sleeping_computer_unit_ignores_a_hunt`.

### Note 454

A sleeping computer unit ignores a guard or position attack.
`aiGuard` and `aiAttackPosition` go through `aiDoCommand`, whose
`isAllowedToRespondToAiCommands` (`ea-AIUpdate.cpp:2626-2629`)
refuses the dead, a unit not accepting commands, a player-forbidden
unit and a computer player's units in the sleep mood. The port's
`ai_guard` and `ai_attack_position` refused only the dead; they now
use the hunt's gate (note 449), after the overrides' early work. No
mission or replay was seen to diverge on this; it completes the
hunt behind note 449. The other `ai_*` entry points either gate
already (wander, waypoint paths, move, face, dock, combat drop,
guard object/retaliate, evacuate) or were not audited (attack
object, enter/exit, follow path, idle, get healed/repaired, hack,
rappel, tunnel guard, resume construction). Test:
`command_button_hunt::a_sleeping_computer_unit_ignores_a_guard_and_a_position_attack`.

### Note 459

A sleeping computer unit ignores more AI commands.
Every aiXxx command passes aiDoCommand's
isAllowedToRespondToAiCommands (ea-AIUpdate.cpp:2596-2629). Attack
object (plain, shot-limited and forced, checked before the jet's
intercept), aiExit/aiExitFrom, aiRappelInto and
aiGuardTunnelNetwork refused only the dead and now use the full
gate. Enter, follow path (and waypoint forms), idle, get healed,
get repaired, hack and resume construction already had it. Not
ported: the module-specific pre-gate work of the jet, Chinook and
dozer aiDoCommand overrides (jet getProducerLocation, the Chinook
airfield reset, dozer ACTIVELY_CONSTRUCTING) for the newly gated
orders, which `refuses_command` does for hunt, guard and position
attack. This completes the audit left open in note 454.

### Note 515

A unit going busy forgets its state machine's goal (AIStateMachine::clear).
Patch: forkSW48.patch (f945b445).

- `AIUpdateInterface::privateBusy` calls `getStateMachine()->clear()` before
  `setState(AI_BUSY)`. `StateMachine::internalClear` sets `m_goalObjectID` to
  INVALID_ID and zeroes `m_goalPosition`, and `AIStateMachine::clear` drops the goal
  path. The port's `ai_busy` kept all three.
- `SpecialAbilityUpdate::startUnpacking`/`startPacking` call `aiBusy`, so a Saboteur
  that approached a flying Comanche and began unpacking still had it as goal. When a
  construction then moved it aside (a temporary `AI_MOVE_TO`), `AIMoveToState::onEnter`
  preferred the stale goal object and the port searched a 7-cell path to the helicopter
  instead of the construction's spot (retail allocated about 100 more cells).
- Same as retail now; no departure. ShockWave sw23craft g5: first divergence 18121
  (pathfinder cumulative cells) -> match to its end (21993 frames).
- Test: `unpacking_forgets_the_machines_goal` (w86_busy_wakes_ai.rs).
