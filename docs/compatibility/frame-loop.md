# The frame loop

The order of one `GameLogic::update` and the subsystems it drives (sleepy
updates, partition, collisions, pathfinder cells, moves, bones). Later,
narrower findings are in the topic files.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

## Findings on the frame loop

`GameLogic::update` runs, in order: the script engine, the terrain
logic, the CRC on its interval, statistics, the recorder, the command
list, the sleepy update modules, the AI, the build assistant, the
partition manager, the destroy list, the weapon and locomotor stores,
the victory conditions, each disabled object's `checkDisabledStatus`,
and then the next frame. A new game starts inside the first call, on
frame 0, so that frame runs the rest of it; the community tree has the
same order.

`ScriptEngine::update` decrements countdown timers before evaluating
scripts, then runs each side's top-level scripts and active
non-subroutine groups in file order, with each group's scripts in file
order (`reference/ea-ScriptEngine.cpp:5569-5595`, `:7677-7688`). On the
stock skirmish maps this puts `USA Attack Waves1` before `USA Generic
Attack1`: a wave execute script sets `_LAUNCH_ATTACK1` and starts its
one-frame `_TIMER_AWFLAG_TURNOFF` timer, `Reset Attack Flag1` requires
both the set flag and the expired timer
(`reference/ea-ScriptEngine.cpp:6718-6733`), and the generic group
observes the flag later in the same update. The opt-in
`crates/logic/tests/ai_skirmish/skirmish_attack_wave_launch.rs` runs Winding River
and the stock `Data\Scripts\SkirmishScripts.scb` for 60,000 frames and
asserts wave 4, a `_LAUNCH_ATTACK1` frame with a `USA Attack Enemy Base`
sequence queued, and an AI team in an attack state; a run reports the
first launch at frame 5457, the wave-4 launch at frame 30612 and the
first AI attack state at frame 30618. These are deterministic headless
port observations, not a retail trace.

1. The sleepy update loop (`crates/logic/src/frame.rs`) is ported:
   while the soonest module in the heap is due (its frame not after
   now), it updates unless its object is disabled in a way the module
   does not process (`getDisabledTypesToProcess`: none by default; held
   for the AI modules, countermeasures, auto heal, stealth and stealth
   detection; underpowered for base regeneration; every type for
   physics (and railroads), slow deaths, `OCLUpdate`, poison, propaganda
   towers and the firing tracker, defection, subdual, status damage and
   temporary weapon bonus helpers; subdued, underpowered, EMP and hacked
   for the particle cannon and the spectre gunship's two modules; and a
   production update's own `DisabledTypesToProcess`), in which case it
   waits a frame. Its new frame is now plus the sleep (at least one
   frame), with the module's own phase, and the heap rebalances from
   the top. Registration wakes every module that set no frame on frame 1,
   so frame 0 updates nothing.
2. Module updates ported so far: `TechBuildingBehavior` (the captured
   model condition is a drawable state; it pulses its FX, a client
   effect, while a playable side controls it, and otherwise sleeps
   forever) and `GenerateMinefieldBehavior` (an upgradable field, once
   generated, watches every frame for the object's
   `Upgrade_ChinaEMPMines`, whose lookup makes its name key; replacing
   the mines is an error), and the base `AIUpdateInterface` of an idle
   unit (`crates/logic/src/ai.rs`; the derived AI modules are still
   errors). Its state machine sleeps until `m_sleepTill`; awake, the idle
   state runs. Its first update, for a unit moving on the ground and not
   at the origin, claims the goal cells around the unit
   (`updateGoal`: `getRadiusAndCenter` from the bounding circle, up to
   two cells around, on a cell's middle for an odd count across and its
   corner otherwise, each claimed cell taking a cell info) and, unless
   the locomotor is ultra-accurate, moves the unit onto the goal on
   frames 0 and 1 (the goal's corner is at 0.05 of a cell, a double
   constant rounded to single precision), claiming again from there; an
   object that sticks to the slope stays on the ground, and moving more
   than a hundredth dirties its partition cells. Then a unit that can be
   repulsed looks for a repulsor within its vision range when
   `EnableRepulsors` is on (the partition's closest object query, item
   7; finding one, which moves the unit away, is an error); the crate check never finds one, as the
   original clears the crate's ID before looking it up; and unless
   asleep (a computer player's unit with attitude `AI_SLEEP`, never a
   mob member) or disabled by hacking, EMP, paralysis, being unmanned or
   subdued, the mood target is looked for: none for the dead, a unit
   using an ability or one not acquiring enemies while idle (no team
   has a common target as a game starts), none before the next mood
   check, and at it the search, with its random offset for the next (see below).
   The state sleeps `IDLE_COUNTDOWN_DELAY` (60 frames) plus its random
   offset, or until the next mood check if sooner, keeping the offset.
   Then each turret (main, then alternate) unless the unit is dead or
   disabled as above: one asleep until a later frame waits; a disabled
      turret sleeps forever; otherwise (or recentering) its state machine,
   unless asleep, updates the state, and on its success or failure
   enters the next in the same frame, a sleeping result sleeping the
   machine and the turret, any other running it next frame. Idle, it
   looks for the mood target as the unit does and sleeps until the
   sooner of the next mood check and the idle scan; at the scan it
   fails to the scan state, which draws a float angle between the scan
   angles and a coin flip for its side (with no scan angles it is done
   at once); scanning, and recentering, the turret turns at half its
   rate (snapping within a turn) toward the angle from its natural one,
   and the natural pitch if it pitches, not while under construction,
   until exactly there; it holds for its recenter time, looking for the
   mood target, recenters, and enters idle again, resetting the AI's
   mood check and drawing its next scan. A turret that turns makes its
   object's container redeploy its occupants; its
   rotating condition and sounds are the client's. The
   locomotor (an immobile object sleeps forever) is chosen again for the
   cell under the unit, keeping the current one when none fits, and a
   newly chosen one loses its precise height, no-slowdown and
   ultra-accurate flags; it sets physics' extra friction (plus 0.5 if
   ultra-accurate), airborne friction and sticking to the ground, then
   holds the position: legs, climbers, wheels, motorcycles and treads
   need no further calls; every other appearance needs calling every
   frame, a motive one outside thrust, hover and wings having its
   velocity scrubbed, thrust moving toward the held point at its least
   speed, hover braking a motive object moving across the ground, and
   wings circling a motive object above the terrain.
   A surface-relative or absolute height behavior then lifts the unit
   toward its preferred height (over the water or ground, or over 0;
   the held height if precise), damped: the lift (`calcLiftToUseAtPt`,
   the damaged lift from the movement penalty damage state, capped by
   the locomotor's) brakes with gravity going up and the net lift going
   down, keeps to the vertical speed limit, or aims to arrive in a
   frame, clamped to the gross lift (or, ultra-accurate, between its
   negative and three times it); a nonzero lift times the mass is a
   motive force, taken as an acceleration over the mass, waking physics
   and leaving the object motive for 10 frames. The AI updates before
   physics, so physics takes it the same frame. A sea-level behavior
   places the unit at the water's height where the point is underwater,
   else at its layer's clipped height (the ground off a wall or bridge of
   its layer), unless it is held. Fixed surface-relative and fixed
   absolute behaviors place it at the preferred height over the water or
   ground, or at the preferred height. A relative-to-ground-and-buildings
   behavior places it at the preferred height over the ground plus the
   tallest `STRUCTURE` within one unit, measured from bounding spheres in
   the 2D. A highest-layer behavior lifts it over its highest layer at the
   position when on the ground (its own layer otherwise), as the
   surface-relative one does. The sea-level, fixed and highest-layer
   behaviors need calling every frame (the no-motive-force one does not),
   as does any behavior outside the named ones, which only needs calling;
   the sea-level and fixed ones place the position directly, never with a
   motive force. The
   unit is an airborne target above its locomotor's targeting height.
   The module sleeps the least of its parts: forever once the locomotor
   needs nothing. `PhysicsBehavior` updates an object at rest or falling:
   gravity, friction, integrating velocity (a
   magnitude below 0.001 is zero) and position, then the ground: below
   it, the object is put on it and its fall speed taken back, never
   upward. A jet on a carrier's deck (with its deck height status)
   stands on the deck: its ground is the producer's landing deck height
   offset higher (`getCarrierDeckHeight`, from its first parking place
   behavior), and taxiing there it has friction as on the ground. The
   locomotor takes the same offset off its height above the surface.
   Landing from the air, an object tilted to the terrain's slope when it
   was placed or turned (physics moves its already aligned transform and
   writes it back with its tilt kept, never aligning it again under the
   new position), stun relief and a bounce's stunned destruction, and a
   weapon shock wave's tapered force, random spin and stun are ported.
   The spin moves each rate by its shock maximum times a whole -1, 0 or
   1 drawn from `GameLogicRandomValue(-1.0f, 1.0f)`, whose float
   arguments truncate to that integer entry. It sleeps forever with no velocity,
   motive force, rotation or overlap on the ground. The transform is
   set again from the rotation (its angle the double precision `atan2`
   of the matrix, rounded to single), and moving or turning more than a
   hundredth dirties the partition cells (a container with occupants is
   an error). `GarrisonContain` and `HealContain` update every frame;
   their `OpenContain` part counts down its door (when it runs out the
   drawable's `DOOR_1_OPENING` becomes `DOOR_1_CLOSING`), has no one
   waiting to enter or exit, and a model condition change redeploys only occupants
   (the station points they would take come from the art's bones). A
   garrison with `HealObjects` heals each rider by
   `maxHealth / TimeForFullHeal` a frame from no source, or by its maximum
   once `frame - containedByFrame >= TimeForFullHeal`; a `MobileGarrison`
   whose object is mobile (`!IMMOBILE` and not disabled) moves each rider
   to its position. The
   supply docks (`SupplyWarehouseDockUpdate` and
   `SupplyCenterDockUpdate`) update every frame, letting in the first
   docker to reach an approach position unless crippled; docking is
   ported, and a flyer without an entry bone recenters on the dock for
   its move in. Docking enters through the base
   `AIUpdateInterface::privateDock` for every mobile unit, jets included:
   `JetAIUpdate::aiDoCommand` has no dock case, so a parked jet may take
   off first and then docks through `AI_DOCK`. `AIDockState::onEnter`
   ignores the dock as an obstacle, and the approach clears that once it
   reserves a place. A supply truck's or worker's player dock is remembered
   even when the object is immobile or disabled, because their
   `privateDock` sets it after the base class returns. A
   `RailedTransportDockUpdate` updates as a no-op every frame: nothing
   docks at it yet. A `RepairDockUpdate` is a dock that units reach
   through `aiGetRepaired` (note 167). A Chinook's repair airfield instead
   uses `aiGetRepaired` and a parking place (below). `AICMD_DOCK` has no
   command dispatch in the port yet. Only a really damaged `SupplyWarehouseCripplingBehavior`
   cripples its
   warehouse's dock; the flag clears when the body leaves
   `BODY_REALLYDAMAGED`. `AutoDepositUpdate` updates every
   frame: from its deposit frame (made at construction from
   `DepositTiming`) it sets the next and, the first time, allows the
   capture bonus; a complete object of a player other than the neutral
   one then deposits its amount plus the boost, and the score keeper
   counts the amount alone. The boost's upgrade is a function `static`
   in the original: the first pair ever reached is looked up once, and
   every pair of every module then compares that upgrade, giving its own
   boost (the port keeps it for the object list, the original for the
   process). The deposit sound, the academy's income record (user
   interface advice) and the floating text are not modelled.
   `BaseRegenerateUpdate` waits out construction and sleeps forever once
   sold or at full health; a damaged structure heals three frames' share
   of `GameData`'s regeneration percent of its maximum health every three
   frames. A hit that lowers its health while
   `BaseRegenHealthPercentPerSecond` is positive wakes it after
   `BaseRegenDelay`; a `DAMAGE_HEALING` damage callback sleeps it forever
   (the body's healing path normally calls `onHealing`, so only a module's
   own defensive case reaches `onDamage` with that type).
   `SupplyWarehouseCripplingBehavior` sleeps `SelfHealSupression` after a
   hit that lowers health, then heals `SelfHealAmount` every
   `SelfHealDelay`, and sleeps forever once health reaches the maximum.
   `PropagandaTowerBehavior` waits out construction, sleeps
   forever sold (removing its influence) or effectively dead, and
   removes its influence while disabled other than held or riding in
   something that rides in something. Once its delay has passed since
   its last scan (from frame 0, so not as a game starts), a tower that
   rides in nothing, or rides on an Overlord, scans its allies in range
   (alive, on or off the map as it is, not structures, itself only if it
   affects itself), and those it no longer finds lose their enthusiastic
   and subliminal bonuses. Every frame each object it found that counts
   for the score is made enthusiastic (subliminal too with the tower's
   player's upgrade) if it has a damage weapon, and healed its share of
   the heal percent from the tower as its sole benefactor for the scan
   delay. Its pulse effects are the client's; its influence ends on
   death, capture or deletion. The
   weapon status helper sets the drawable's firing conditions every
   frame (client state); reading a weapon's clip for the drawable also
   refreshes its status, left for the weapons' port. `OCLUpdate`
   updates every frame: a disabled object puts its next creation back a
   frame (the community's fix for a subdued building under construction
   is not retail compatible and not followed); a faction triggered one
   waits while no playable side controls it and starts its timer again
   on capture or when the controlling player's color changes. Built,
   when the creation frame comes, the first time only starts the timer
   (a logic random delay between its least and most); later the timer
   starts again and the list runs (an error). `ProductionUpdate` changes
   its doors and construction complete state only as it produces;
   nothing queues production yet, so it does nothing, every frame.
   `TransportAIUpdate` is the AI update (it adds only passengers'
   orders). `DozerAIUpdate` runs the AI update (its sleep ignored), then
   for a living dozer with no task sets the mine clearing weapon set flag
   and runs its primary machine's idle state:
   it is listed as an idle worker (setting the flag again; the list is
   the user interface's), and idle longer than its `BoredTime` it starts
   a repair of a damaged structure it can repair, or attacks a mine with a
   single shot. With the AI
   busy, it is taken off the idle list and its idle time starts again.
   A repair goes to the same dock points as a build and heals
   `maxHealth * repairHealthPercentPerSecond / 30` each frame through the
   target's sole healing benefactor, finishing at full health or when the
   healing is refused. Setting the
   flag picks a new weapon set; the weapons are not modelled. Every
   frame. `WorkerAIUpdate` is the same without setting the flag first:
   its worker machine stays acting as a dozer (not docking; forced to
   supply, it would act as a supply truck, which is an error), with the
   same build and repair tasks at the worker's rate, and a worker given a
   dozing order forgets its preferred supply dock. A move or path command to a worker clears its
   `ACTIVELY_CONSTRUCTING` condition; one not from a player leaves its
   task, while a player's cancels the build or repair task it is running
   before the base command and then resets its primary machine (a worker
   stops by moving to its own position; a dozer idles). Repair and
   resume-construction commands take their own arms. A mine-clearing
   worker carrying boxes drops them after a path command; its position
   moves, idle and attack commands still do not drop them. `SupplyTruckAIUpdate`
   runs its supply truck machine, then the AI update, every frame (nothing
   forces it busy). Its commands
   are the base AI's. `ChinookAIUpdate` follows a pending command, lands for
   objects waiting to enter or exit its container or takes off when none do,
   runs its flight state, and, when registered with a repair airfield, lands
   there and heals until full health before taking off again; it then is the
   supply truck update. Every tenth frame it gives its current victim to
   each rider whose AI has none, when the container lets passengers fire. Its
   rotor wash is the client's (drawn only near the ground). `StealthUpdate`
   sleeps forever while disabled and otherwise runs every frame: with
   its own rules (with `UseRiderStealth`, `calcStealthOwner` makes the
   first rider in the container's `getContainedItemsList` the owner: a
   transport's or garrison's own list, an activated overlord's redirected
   rider's contain (or its own list when that rider has none), a tunnel's
   or cave's shared tracker, or another open container's objects in
   containment order (`contained_by_frame`, then object index); its stealth
   level, delay and `CAN_STEALTH` status decide;
   a rider without stealth, whose delay the original leaves unset, takes
   the object's own delay here), no victim to be revealed
   near and no granted frames, an object allowed to stealth does so
   once its allowed frame comes, and one not allowed waits its delay
   from now and unstealths. It is not allowed while firing if it may
   not stealth attacking, while using an ability if it may not then,
   without `CAN_STEALTH`, its required status or with a forbidden one,
   recently damaged by non-healing damage a frame old or newer (the
   `0xffff_ffff` sentinel excepted), inside
   a container that is not a garrison, moving faster than its
   threshold (the physics' cached speed), or unstealthed by a script;
   a black market rule, when its check is due (from frame 1, then
   every `BlackMarketCheckDelay` plus a logic random 0 to 10 frames),
   needs a living, finished, unsold black market of the controlling
   player, and between checks does not apply, as in the original.
   A spawner whose slaves are the weapons stealths only if each living
   slave in turn has a stealth module that allows it (the first that
   does not ends the check); otherwise every slave with stealth is
   marked detected by `markAsDetected` for its stealth owner's delay
   (with `UseRiderStealth`, its first rider's, or the object's own delay
   and reveal order when that rider has no `StealthUpdate`), its disguise
   coming off permanently, and one that orders idle
   enemies to attack it wakes each AI of an enemy player within that
   object's vision range (every AI is idle yet, so each checks its mood
   now, randomly offset). The riders-attacking rule applies only to a
   container that lets passengers fire and walks that same rider list, so a
   rider with `OBJECT_STATUS_IS_ATTACKING` keeps the container visible. A
   bike's `RiderChangeContain` forwards a grant to
   its first rider's `StealthUpdate` after applying it to the bike.
   Detection, unless marked so, has expired, clearing
   `DETECTED`. The drawable's opacity, pulse and look,
   and the sounds, are the client's. `AutoFindHealingUpdate`, every
   frame, does nothing for a human player's unit; otherwise it scans on
   its first update and then after each `ScanRate` of frames: with an
   AI, a body at most `NeverHeal` of its maximum health (an inactive
   body has none) and the AI idle, it looks for the closest heal pad in
   its `ScanRange` and enters one it can get healed at (a jet, or a
   moving AI module the enter path does not cover, is an error). `BoneFXUpdate`, every frame, starts
   on its first update the timers of its pristine slots that name a
   bone, drawing the FX list's then the OCL's delay in each slot from
   the logic random stream (a uniform draw even when the bounds are
   equal). Only damage changes its body state, and a health set from
   the map does not tell the damage modules, as in the original. A due
   FX list is the client's, and its timer restarts unless it plays
   once; a due OCL at a bone (the model's position) is an error. The
   particle systems' timers draw from the client stream and are not
   kept. `AssaultTransportAIUpdate`, dead, sleeps forever; otherwise its
   passengers become members, up to ten, from any container's list (a
   transport's own, a garrison's, an activated overlord's redirected
   contain, a tunnel's or cave's shared tracker, or an open container's
   entry order), allowed to chase, wounded ones to be healed, and later
   occupants are new members from its first update on; a frame-0
   registration clamps the transport and its AI to frame 1, and the AI's
   initial-phase update runs before the contain's normal-phase update, so
   the initial payload is made afterwards and joins as a new member on the
   next frame, while a transport registered after frame 0 wakes its
   contain first and its initial payload joins as an ordinary member
   (`reference/ea-UpdateModule.h:85-93,190-211`,
   `reference/ea-GameLogic.cpp:2785-2793,3896-3927`,
   `reference/ea-TransportContain.cpp:140-145,478-483`); attacking with
   only new members, or none, idles it and its contained riders from the
   AI and returns before the base update. A deploying shot
   (`beginAssault`) names the designated target: while it lives, healthy
   contained members that are not new get `aiExit`, wounded outside ones
   `aiEnter` unless already entering, and idle outside ones not already
   after it `aiAttackObject` from the AI. Without one, an attack move
   reissues itself unless the transport is in `AI_ATTACK_MOVE_TO`, and an
   attack-object order calls its outside members back; then it is the AI
   update, every frame. A command from outside the AI resets the state
   (members, target and orders), recording an attack move's goal or an
   attack-object order, and an idle order first calls the members back.
   Dead, it hands the members its attack-object order (target alive) or
   attack move from the player and stops them chasing.
   `CountermeasuresBehavior` keeps its loaded volleys (their number
   times their size) and wakes next frame; dead or without its upgrade
   it sleeps forever, and otherwise, with no flares out, shot to react
   to or volley due, waits every frame (reloading an empty one, whose
   reload frame the constructor never sets, is an error).
   `AutoHealBehavior`, stopped, without its upgrade or dead, sleeps
   forever; healing the whole player it looks for the controlling
   player's living, hurt objects of its kinds (but itself if it skips
   itself) and sleeps its delay; with no radius, at full health it
   sleeps forever; with a radius it looks for such allies within it
   across the ground, sleeping its delay, or forever after a single
   burst; either way only objects on the map exactly when it is. Healing
   is not ported, so any object to heal is an error.
   `HordeUpdate` (whose constructor's wake is its first random draw up
   to the update rate) counts its horde every update for infantry, and
   otherwise once the update rate has passed since it last did, waking
   every frame (for the terrain decal, which is the client's) and
   infantry sleeping the update rate. The partition finds the other
   units within `Radius` between bounding spheres in 3D that have a
   horde module (`getHUI`, the first), the exact template if it must
   match, all its `KindOf`, are allies if it must have them, and are on
   the map exactly when it is (the `PartitionFilterHordeMember` of
   retail, which does not skip dead units). With at least `Count` - 1
   the unit is a true horde member; otherwise it is in the horde only
   with a true member (by its first module) within the rub-off radius,
   center to center across the ground. A unit with an AI then evaluates
   its morale (`evaluateMoraleBonus`, without `ALLOW_DEMORALIZE`): the
   horde weapon bonus while any horde module has it in a horde, and
   nationalism, with fanaticism, while its controlling player has
   `Upgrade_Nationalism` (and `Upgrade_Fanaticism`), unless a horde
   module it is in disallows nationalism. The upgrades are looked up
   once, as the original's function statics are. A changed bonus restarts
   a reloading or between-shots weapon's delay through the weapon-set
   rescan.
   `TransportContain` (and `OverlordContain`, whose payload is already
   made) makes its initial payload on its first update
   (`createPayload`): the template, that many times, on the controlling
   player's default team, each taken in as an overlord's is (above) if
   it fits. With `HealthRegen%PerSec` it heals each rider in
   `getContainedItemsList` below its maximum by
   `maxHealth * healthRegen / 100 * SECONDS_PER_LOGICFRAME_REAL` a frame
   with the container as source, skipping full-health riders; an
   activated overlord's list is its first rider's contain when that has
   one, else its own. Then it forgets who entered and, when the
   drawable's condition (as the logic keeps it) differs from the last
   check, redeploys its riders; no door closes and no one waits to enter
   or exit. Every frame. `RiderChangeContain` (a combat bike)
   would kill a bike being scuttled once its time passes, which only a
   rider leaving starts, then updates as a transport. Its
   initial riders get on whatever its slots (`isValidContainerFor`
   ignores its capacity), if they are like one of its rider entries
   (`isEquivalentTo`: the same template, reskinned from one another or
   the same one, or a build variation); before the transport's
   `onContaining`, the entry gives the bike its weapon set flag, status
   and locomotor set (the current locomotor chosen where it stands) and
   the rider's veterancy level, the rider's experience then 0. The
   entry's model condition must be its weapon set's (as stock ones are);
   its command set is the control bar's. A rider getting on after the
   payload is made replaces the one there: with `m_containing` set, the
   bike's `aiEvacuateInstantly(TRUE, CMD_FROM_AI)` (skipped when the bike
   may not respond to commands or is subdued) marks stealth-garrison
   riders detected and orders every rider out at once, without
   scuttling; the new rider, listed but not yet contained, stays. A
   stealthed bike is marked detected, and the rider's veterancy level
   passes to the bike, the rider's (when trainable) going to 0. `InternetHackContain`
   updates as a transport, and its riders leave through its door and are
   removed with it through the transport's paths. A rider entering is set
   hacking through `AIUpdateInterface::privateHackInternet` and
   `HackInternetAIUpdate::hackInternet` with `CMD_FROM_AI`
   (`reference/ea-InternetHackContain.cpp:85-91`,
   `reference/ea-AIUpdate.cpp:4144-4166`); an initial payload's riders
   follow the same path.
   `HelixContain` first moves the portable structure it carries to its
   position and orientation, then updates as a transport; it redeploys
   its riders, first in first, 8 above its position.
   `AnimationSteeringUpdate`, once its transition
   frame has come, follows physics' turning: going straight, a turn
   sets `CENTER_TO_RIGHT` (negative) or `CENTER_TO_LEFT` (positive)
   for `MinTransitionTime`; a turn that stops or reverses swaps it for
   `RIGHT_TO_CENTER` or `LEFT_TO_CENTER` for as long; back at center
   with no turn, both clear, ready to turn again at once. The
   conditions are kept with the drawable's (an object without physics
   does nothing). Every frame. `BattlePlanUpdate`'s `onObjectCreated`
   marks its settings invalid without a special power template;
   otherwise it sets the veteran weapon set flag, and with an AI (the
   primary weapon locked until empty, as the unmodelled weapons would
   be) turns off the current weapon's turret, the first turret whose
   slots include that weapon (the primary weapon at creation). Its
   update, with valid settings and ready, idle with no plan picked
   (only the special power's command picks one), waits; unpacking
   follows the plan's unpack animation, then activates it (enabling and
   waking a Bombardment turret); a different desired plan packs with
   that plan's animation and then goes idle for `TransitionIdleTime`.
   Every frame. `DeployStyleAIUpdate`, idle, has no
   path, attack or guard to deploy or pack for, so it stays ready to
   move; then the AI update, every frame. `HackInternetAIUpdate` runs
   every frame and never sleeps: an idle hacker with a pending command
   reconstitutes and dispatches it, then the base AI updates. Its
   `UNPACKING`, `HACK_INTERNET` and `PACKING` states port the original:
   the unpack and pack times varied by
   `GameLogicRandomValueReal(1 - f, 1 + f)` and truncated, the pack
   variation drawn even when a contained hacker's pack time is zero, the
   fast cash delay inside a container, the `DISABLED_HACKED` freeze before
   the timer decrements, and the veterancy cash table whose zero entries
   fall through to a one-dollar default
   (`reference/ea-HackInternetAIUpdate.cpp:73-81,106-126,129-154,158-196,242-250,285-338,374-420,450-605`).
   A command that arrives while hacking or packing replaces the pending
   one; while hacking it also clears the machine, records the AI command
   source and starts the pack, and the pending command replays through
   the AI once the pack is done. `isIdle` is false while a command waits.
   Commands with no `AiCommand` variant (rappel, combat-drop, get-healed or
   get-repaired, evacuate, docking) are not intercepted while hacking or
   packing; none is reachable from a stock hacker's command set. The cash
   audio, animation duration, floating text and control-bar restriction,
   and save/load, are not modelled. `DeliverPayloadAIUpdate`,
   with no delivery started, has no delivery state machine but keeps its
   dive state, pre-dive as constructed, with its target and dive-start
   distance both 0 until a delivery sets them: within the start distance
   it enters the dive on that update, setting the locomotor's
   precise-height flag, and ends it on a later update within the 3D end
   distance, clearing it; outside the start distance it stays pre-dive;
   then the AI update, every frame. `deliverPayload` resets the state to
   post-dive when `DiveStartDistance` is not positive, otherwise to
   pre-dive. `SpawnBehavior`, every
   frame: its first update sets each slave's replacement time (with an
   initial burst, whether it was produced, which a map object was not,
   as the original pushes that rather than the birth frame it
   computes; otherwise the slave's index), then every half second,
   unless it is off, under construction, sold or neutral (a one-shot
   spawner being reconstructed turns off), it makes each slave whose
   time has passed, dropping its time if it was made. A slave is made
   only through the first exit among the behaviors: a supply center's
   (`SupplyCenterProductionExitUpdate`, its one door always free), or a
   spawn-point exit (`SpawnPointProductionExitUpdate`) with a point
   free, or a queue exit (`QueueProductionExitUpdate`) while it bursts
   or once its delay is over, a default exit
   (`DefaultProductionExitUpdate`), a flight deck's (`FlightDeckBehavior`)
   or a parking place's (`ParkingPlaceBehavior`), whose
   `reserveDoorForExit` holds the first empty, unreserved space's door,
   answers `DOOR_NONE_NEEDED` without reserving anything for a
   `PRODUCED_AT_HELIPAD` slave, and answers `DOOR_NONE_AVAILABLE` when
   no space is free, refusing the spawn; with none, through the object's
   first contain (`Object::getObjectExitInterface`): its door is free for a
   spawner, and a fresh spawn is not actually contained, so retail's guarded
   `removeFromContain` runs no rider-exit side effects. A spawner with
   neither an update exit nor a contain makes nothing that update, as the
   original debug-asserts and returns `FALSE`, keeping its replacement
   time. A spawner with no `SpawnTemplateName`, or one naming no template,
   is invalid data, where the original dereferences the empty list and
   `ThingFactory::newObject` throws on the null template. A tunnel's or
   cave's exit, a garrison's centre scatter, or a spawner's open-contain
   exit's `ExitStart`/`ExitEnd` path (the numbered `ExitStart01`/`ExitEnd01`
   onward when the art has several, cycled from one) twice (ignoring the
   container and collisions for a second) puts the slave out; a spawner's
   contain door with nonzero
   `DoorOpenTime` is an explicit error because the unported module state has
   nowhere to keep the close countdown. A slave with a `ProneUpdate` goes
   prone when its slaver takes damage: `SpawnBehavior::onDamage` walks the
   living spawn ids, takes each slave's first `SlavedUpdate`, and its
   `onSlaverDamage` runs `aiGoProne` through the AI command gate (dead and
   sleeping units ignored) before the slave's first `ProneUpdate`
   (`reference/ea-SpawnBehavior.cpp:800-821`,
   `reference/ea-SlavedUpdate.cpp:105-111`,
   `reference/ea-AIUpdate.cpp:2596-2602,3944-3951`). The original's
   `reclaimOrphanSpawn` never
   searches: `prevName` starts empty and is assigned only after a search,
   so every non-empty template name differs from it and a spawner with
   `CanReclaimOrphans` still makes a new object. The
   exit finds its points once, the art's `<SpawnPointBone>01` onward
   (at most ten) through the object's transform, and frees those whose
   occupier is gone. The next template in the list is made on the
   spawner's team, its producer the spawner. Out of a parking place, the
   space reserved for the door takes the slave; it stands on the hangar's
   internal bone, or on `HeliPark01` for a `PRODUCED_AT_HELIPAD` unit (the
   airfield's transform without the bone), joins the pathfinder's map and
   follows the exit production path to its parking space (a helipad unit
   moves there). The spawn template answers the helipad question where
   retail passes a null unit type that a parking place dereferences.
   For an AI player
   (`AIPlayer::onUnitProduced`), no work order names the spawner, so none
   is found and the team delay restarts; a dozer keeps the retail build's
   uninitialized `supplyTruck` as true when no order is found, so it
   neither restarts its building timers nor takes a queued bridge repair
   (to be measured against retail). The score is not kept. Its first
   slaved update is enslaved:
   `SlavedUpdate` takes the slaver, a guard point offset by its guard
   range in a logic random whole number of radians 0 to 6, and makes it
   unselectable; a stealthed slaver then grants the slave's own
   `StealthUpdate` stealth (active, with no granted frames; a slave
   without one takes nothing). `MobMemberSlavedUpdate` takes the slaver.
   Leaving by budding (a mob's), while the initial burst lasts a spawner a structure produced
   leaves through that structure's exit (a parking place's included; a
   map object has no producer, and a structure without an exit buds),
   and the spawner's own reserved parking space stays held; otherwise the
   slave buds from
   the other slave
   closest to the spawner (their centers across the ground, closer than
   999,999.9), or none: only the queue exit does anything, putting it
   at the host's position, orientation and layer, or at its own
   position and orientation, its AI moving to where it stands
   (`aiMoveToPosition`), and starting its exit delay, one fewer left to
   burst. Through a door, a slave out of a spawn-point exit takes the first free point, on the ground
   there, facing the bone's way on the spawner's layer (a bridge is an
   error), joins the pathfinder's map and is held. Out of a supply
   center it stands at the create point through the spawner's transform
   (`Transform_Vector`), on the ground, facing the spawner's way, and
   joins the pathfinder's map; its AI follows the exit production path
   to the natural rally point through the transform
   (`aiFollowExitProductionPath`, ignoring the spawner; no rally point
   is set as a game starts), and a supply truck, Chinook or worker is
   forced to want supplies (`setForceWantingState`). Out of a tunnel
   (`OpenContain::exitObjectViaDoor`), `TunnelContain::removeFromContain`
   tells both of the removal although the tunnel system never held it:
   `onRemoving` registers it with the partition if it is not (being
   held, which it is not, would be let go), puts it at the tunnel's
   position and sets its safe occlusion frame, and `onRemovedFrom`
   clears its masked and unselectable status (so the slave is
   selectable again) and its container and redoes its looks; a player
   without a tunnel system, on which the original would crash, is an
   error. The door then opens for the door open time (by default a
   frame), the drawable going from `DOOR_1_CLOSING` to
   `DOOR_1_OPENING`; with exit paths (by default one; several are an
   explicit stop) the slave goes to the art's `ExitStart` bone
   through the tunnel's transform (`getSingleLogicalBonePosition`, the
   tunnel's position without the bone), facing the tunnel's way on its
   layer, and joins the pathfinder's map. Its AI then ignores no
   obstacle, ignores collisions for a second, and follows the path
   (`aiFollowPath`, ignoring the tunnel) to the art's `ExitEnd` twice
   over, moved to the nearest place it can stand
   (`adjustToPossibleDestination`; no rally point is set as a game
   starts), claiming its end; a vehicle tunnel whose AI is idle, which
   would leave the pathfinder's map, is an error. Without exit paths it
   only joins the map; a queue exit's door is an error. A mob first
   takes its slaves' aggregate states (`computeAggregateStates`): of
   the slaves still there, it counts the self-tasking mob members;
   whichever of a slave and the spawner has the lower veterancy level
   (the spawner's as the update starts) takes the other's; its health
   becomes the slaves' share of what as many as it spawns would have at
   their average maximum health (`setInitialHealth`'s whole percent),
   none without slaves (as on its first update, before it makes them;
   a stock mob's immortal body keeps a hit point), and it is masked. The
   selection the mob shares and its health box offset are the
   client's. `QueueProductionExitUpdate`, every frame: free to exit,
   its delay is over; otherwise it counts down. `FlightDeckBehavior`,
   an aircraft carrier's AI (the base AI update never runs), every
   frame: once built and not sold, its spaces are made, by row then
   runway, at each runway's space bones with their angles, and in each
   a jet of its payload template (if found) joins the controlling
   player's default team, produced by the carrier, with the deck height
   status, placed and turned to its space (`buildInfo`). A runway whose
   `Spaces` list is shorter than `NumSpacesPerRunway` still gets a space
   (and a payload jet when its template exists) for every row: the original
   steps its bone iterator `row` times whatever the list holds, so a missing
   row reads past it, and the failed bone lookup leaves the carrier's own
   position and transform, which the port uses. A jet may reserve
   a space before the deck's first update: `reserveSpace` builds this info
   on demand (`buildInfo` before `purgeDead`), so the spaces, runways and
   payload jets exist for the taxi and landing paths. Its dead jets
   leave their spaces (`purgeDead`). Each cleanup period, a space whose
   jet can give it up (gone or airborne, or busy and not taxiing to
   parking, with no pending entry, no takeoff reservation and a deck not
   designated idle) takes the first idle or reloading jet behind it on
   its runway, swaps their space IDs, marks the promoted jet
   `REASSIGN_PARKING` and moves it along the exit path to the front prep,
   one promotion per runway per pass and deferring the next cleanup by
   `HumanFollowPeriod`; a jet that cannot give its space up blocks the
   row. A carrier
   with an empty space and a production queue queues a replacement; with
   no jets it may not attack. No order has designated
   a launch, so no ramp is raised; the catapult's steam is a particle
   effect. The runways, their takeoff and landing reservations and the
   healing of docked jets are kept; no launch order is. `RailroadBehavior`
   (`RailroadGuideAIUpdate.cpp`), every frame, replaces its
   `PhysicsBehavior` part's update (a railroad is not the object's
   physics, which only a module named `PhysicsBehavior` is). A
   locomotive first, once, loads its track: from the waypoint nearest it
   (the first of equals, within 99,999.9), each waypoint's first link
   in turn, measured as it goes, to a waypoint without links or back to
   the anchor (a looping track; a cycle away from it, on which the
   original never stops, is an error), names ending in `Tunnel`,
   `Station`, `Disembark` and `PingPong` marking the points. With a
   track it makes its carriages: if its first `CarriageTemplateName`
   exists, the first is the closest unhitched allied railroad within
   twice its major radius of its back (`FROM_CENTER_2D` from that
   point), which hitches the next the same way, or else that template
   made on its team, which makes the next template's, each produced by
   the locomotive. A locomotive accelerates (0.02 times its direction,
   then times `Acceleration`, within `SpeedMax`) or brakes for a
   station (stopping, a wall on the pathfinder, waiting and leaving
   are errors). A car unpulled for more than 2 frames leads; the lead
   coasts by `Friction` unless the locomotive, advances, wrapping a
   looping track, finds its hitch and is pulled to it, then pulls its
   trailer, each car taking its puller's speed two major radii behind:
   `FindPosByPathDistance` clamps a line's distance (waiting in the
   wings before it; at or past its end it sets the end-of-line flag and
   stops at the last point before the end, since the track's last point
   sits at its length and the original reads one point past the list) and
   takes the point that far along the segment the distance falls strictly
   within (else the last point strictly before it, or the origin), and
   crossing onto a new segment's
   station, disembark or ping-pong point (that last turning it back)
   makes the locomotive brake; the car turns about its back toward the
   puller's hitch (`In_Place_Pre_Rotate_Z` of the relative angle,
   between translations to the track, before its transform), takes the
   ground's height out of a tunnel (a car that sticks to the terrain is
   aligned on it like any other) and keeps its partition cells up.
   With no trailer it is the caboose (destroying one at the end of its
   line is an error). Its drawable is `OVER_WATER` more than 3 below
   the ground. Its `onCollide` replaces physics' too: in the wings
   (every car at the first partition update) or past the end of its
   line it minds nothing. Against another train's end (`isRailroad`: on
   its track, leading or the caboose) a locomotive or lead car would
   kill (an error) and other cars let it be; a faction or rebuild-hole
   structure or a demo trap would be killed (an error); other
   structures, objects without physics and its own riders are let be
   (boarding at a station is an error). Anything else but infantry is
   shoved out by a quarter of the overlap of their major radii plus 1,
   along the line between their positions; a carriage, or a locomotive
   waiting or coasting below `RunningGarrisonSpeedMax`, then lets it be.
   A running locomotive instead hits with the shove already applied: over
   `KillSpeedMin` it kills, lifts and flings the victim with pitch and
   roll, and below it deals `CRUSH` damage of speed times 10; the heft,
   velocity, allow-fall/bounce/airborne-friction flags and yaw follow
   only after the velocity is added. The whistle and impacts are sounds. `SlavedUpdate`, every frame, acts every seventh
   while not repairing: an enslaved slave with a current locomotor
   whose master is gone, dead or `DISABLED_UNMANNED` stops its slaved
   effects (forgetting the master and guard point and becoming
   selectable and unheld), is disabled as unmanned and idles. A cell that
   leaves the current locomotor unknown waits, as a null `getCurLocomotor`
   does. A master
   no longer allied defects it to the master's team when
   `Object::defect` allows (its contained, under-construction, sold and
   same-default-team guards still apply). It follows the master's layer
   when the module asks and clears the master's `DRONE_SPOTTING` bonus,
   then, when it has a repair rate and the master a body, repairs a
   master at or below `RepairWhenBelowHealth%`; with a nonzero
   `AttackRange` it attacks the master's current victim (moving to it or
   `AttackRange` short of it); with a nonzero `ScoutRange` it scouts the
   master's path destination when that is more than half `GuardMaxRange`
   from the master (moving to it or `ScoutRange` short); and otherwise
   it repairs a master below full health, or, with a nonzero
   `GuardMaxRange`, guards a pinned point at the master's position plus
   the guard offset when idle and farther than `CLOSE_ENOUGH` from it or
   more than twice `GuardMaxRange` from the master. Attack and scout
   positions wander by `AttackWanderRange` and `ScoutWanderRange`, and
   an attack within `DistToTargetToGrantRangeBonus` grants the master
   `DRONE_SPOTTING`. Repairing heals `RepairRatePerSecond / 30` a frame
   while within 12 of the master with the repair flag set (from welding
   until the repair ends), moving to a new
   `RepairRange` spot after a weld when that range is nonzero; farther
   away it moves to the master plus a random
   `RepairMinAltitude`..`RepairMaxAltitude`. The arm runs `UNPACKING`,
   `READY`, `EXTENDING`, `WELDING` and `RETRACTING` with their random
   waits; ending a repair sets the `PACKING` model condition without a
   packing state. The pinned point keeps the master's z, only the
   stored guard offset's z is the ground height, and guard wandering
   (when `GuardWanderRange` is nonzero) uses `GuardMaxRange` for its
   distance. The repair arm's sparks, particles and sounds and its
   facing, and the `onObjectCreated` initial `PACKING` condition, are
   not ported. `EnemyNearUpdate`, every frame, counts down its
   scan delay and at 0 looks for the closest enemy it can see within
   its vision range (`AI::findClosestEnemy`), its result setting the
   drawable's condition. That search is the port's `findClosestEnemy`:
   the partition's closest living enemy within the range (bounding
   spheres across the ground) on the map exactly when the unit is and
   not `UNATTACKABLE`; it keeps a non-structure, and otherwise an enemy
   structure — a computer player takes any, anyone else only an
   `FS_BASE_DEFENSE` or a container whose `Object::isAbleToAttack` is
   true — reading a garrison's apparent controller as its original team
   while all riders are `STEALTH_GARRISON` units, the first is
   undetected, and its current controller is not allied with the
   observer's player; and it rejects a stealthed, undetected
   non-`DISGUISER`, a `DISGUISER` unless its look is the observer's
   enemy (`Player::getRelationship`, including scripted player-to-team
   overrides; no stealth module or an unset disguise is not rejected),
   and a garrison when all its riders are `STEALTH_GARRISON` units, the
   first is undetected, and the observer's team treats its apparent
   controller as an enemy (a non-garrison container's apparent
   controller is NULL, so it cannot hide this way; retail's read past
   an empty list is taken as no rider). `EnemyNearUpdate` asks for
   line of sight and `CheckpointUpdate` does not, but the
   `CAN_SEE` line-of-sight filter is not ported. `Object::isAbleToAttack`
   also disables a `PORTABLE_STRUCTURE` or `SPAWNS_ARE_THE_WEAPONS`
   `INFANTRY` when its first slaved update (`SlavedUpdate` or
   `MobMemberSlavedUpdate`) names a live slaver whose `DISABLED_SUBDUED`
   bit is set; an invalid or missing slaver falls through. A contained
   rider's detection change recalculates its container when it is
   garrisonable: the garrison remembers its team the first time, joins the
   first rider's controlling player's default team while anyone is inside,
   and returns to the remembered team when the last rider leaves. The
   hide-garrisoned-state flag, model condition and UI colour are not
   modelled; the apparent controller is read live from the riders' stealth
   state. `BridgeBehavior` waits every frame while living; a dead
   bridge's `onDie` sets its death frame and moves or kills the units on
   its deck, and its timed effects launch after the delay. `StealthDetectorUpdate`: dead or sold it sleeps
   forever, being built it waits a frame, and contained where it may
   not detect it sleeps its rate; otherwise it looks within its
   detection range (its vision range without one), center to center
   across the ground, for stealthed objects or garrisons holding
   stealthy units, enemy or neutral, of its extra kinds and on the map
   exactly when it is; marking one
   detected is not ported, so finding a living one is an error. Its
   pings and particle effects are the client's; it sleeps its rate.
   `SpectreGunshipDeploymentUpdate`, sold, being
   built or dead, sleeps forever, and otherwise does nothing in its own
   update every frame; its power's intent walk (below) makes and starts
   the gunship. `FireWeaponWhenDamagedBehavior`, without its
   upgrade, sleeps forever; otherwise the continuous weapon for the
   body's damage state (an inactive body is pristine) would fire when
   ready, an error, and it runs every frame. `FloatUpdate`, enabled, snaps
   the object to the water height at its point every frame, whatever
   `isUnderwater` answers; with no water handle the original leaves the
   height unset and the port deterministically uses zero
   (`reference/ea-FloatUpdate.cpp:98-115`,
   `reference/ea-TerrainLogic.cpp:2143-2183`). Its bobbing is the
   drawable's. `RadarUpdate`, every frame: an extension (begun by
   a radar upgrade) completes once its done frame has passed; its
   conditions are the drawable's. `DynamicShroudClearingRangeUpdate`,
   every frame: from its object's native range as it is made, a count
   down of the shrink delay plus time steps it through growing (from
   nothing, the native range over the grow time), holding, shrinking to
   its final vision over the shrink time, and done (or done once its
   failsafe frame passes); every change interval (the grow interval
   while growing), starting on its first update, the range is set on the
   object, which relooks and remaps its value and threat unless it is at
   the origin; after the final setting it sleeps while still updating.
   Its grid decals are the client's. `AssistedTargetingUpdate` looks up
   its laser templates and sleeps forever. `ParkingPlaceBehavior`
   wakes next frame and updates every frame: once built and not sold
   it makes its empty spaces (rows by columns, a door each) and runways
   (one a column, if it has them); their places are the art's bones,
   which the parking, landing and takeoff states read. Its spaces and
   runways are reserved and released by the jet and parking states below,
   and docked jets are healed. `PointDefenseLaserUpdate`, every frame until dead: while its
   scan count runs down it would fire at its tracked target (it tracks
   none, so only its shot timer runs down), then it scans again for the
   closest enemy of its primary, else secondary, target kinds in its
   scan range. The scan's later filters and the firing are not ported:
   an enemy of those kinds whose centre is about in range is an error.
   `CleanupHazardUpdate`'s `onObjectCreated` sets the veteran weapon
   set flag (its weapon template, which the object's weapons would
   hold, is not modelled); its update, every frame with no area to
   clean (only a command gives one), counts its scans down the same
   way, and a hazard whose centre is about in its scan range is an
   error, since its map status filter and the attack are not ported.
   `FireOCLAfterWeaponCooldownUpdate`, every frame: the current weapon
   must exist and belong to the module's slot, and the object's and
   controlling player's completed upgrades must meet the upgrade
   conditions (no activation requirement always passes). A shot whose
   `lastFireFrame` is the frame just gone counts, the first recording
   the firing clock; with no such shot and `now` past the weapon's
   possible next shot frame, enough consecutive shots create the OCL.
   Switching to another slot or losing the current weapon creates it
   when the module's slot still holds a weapon and enough shots were
   counted; failing the upgrade conditions does not. A change of
   validity resets the count. The created objects live for
   `(now - startFrame) / 30 * OCLLifetimePerSecond / 1000 * 30` frames,
   capped by `OCLLifetimeMaxCap`; `OCLLifetimePerSecond` is a plain
   count.
   `DemoTrapUpdate`'s `onObjectCreated` sets the
   veteran weapon set flag, which picks the template's weapon set by
   the sparse match finder's rule (the most of the flags' bits, then the
   fewest others, the first of equals), builds the object's live weapon
   set and resets its current weapon to primary, then locks its default
   mode's slot as current if that set has a weapon there. Its update,
   every frame, reads the current weapon slot of the live set the flags
   now select; a changed set releases its lock and starts at primary
   unless it shares weapon locks across sets, which keeps the lock and
   current weapon. Being built or sold it waits;
   dead, or in its detonation slot, it detonates; in manual mode it
   counts down its scans; in proximity mode it scans every scan rate
   everything within its range across the ground, itself included, but
   the ignored kinds and the dead: a non-enemy ends the scan unless it
   detonates with friends near, and an enemy on the ground detonates it.
   Detonating fires the detonation weapon at the trap itself when it has
   one, kills it, and sets its `detonated` flag. A selected weapon set
   with no weapon in its current slot, which the original dereferences,
   is an error; a template with no weapon set at all keeps slot 0 (a
   non-retail fallback, as stock traps all have a set).
   `TunnelContain`'s `onObjectCreated` adds the
   tunnel to its controlling player's tunnel system, which only players
   made from the map's sides have (not the neutral player or the
   observer); its update, an empty `OpenContain`'s (its door counting
   down), heals no one in the system and has no attacker to remember,
   every frame. `JetAIUpdate`,
   every frame: the first time it keeps its
   producer's location (its own without one) and may fly, choosing
   its normal locomotors for the cell it stands on; idle and allowed to
   fly, it starts the return to base timer of its `ReturnToBaseIdleTime`
   and when it is up returns to land. Its weapons start with
   full clips, so none is out of the ammo it returns to reload. The AI
   update runs last, its sleep ignored; the engines' sound, the minimum
   height drawn and the exhaust and lockon drawables are client effects.
   `HeightDieUpdate` is dispatched through `ModuleState::HeightDie`: after
   `InitialDelay` (started by its first update), outside a container, it
   kills once below the ground (or, when `TargetHeightIncludesStructures` is
   set, the clipped highest layer) plus `TargetHeight`, or below the tallest
   structure within its bounding sphere when that is taller than
   `TargetHeight` and structures count. It honours `OnlyWhenMovingDown`
   against the previous frame and snaps to ground when `SnapToGroundOnDeath`
   or already underground; `DestroyAttachedParticlesAtHeight` is a client
   effect and is not modelled.
   `NeutronMissileUpdate` is dispatched through `ModuleState::NeutronMissile`
   and launched by weapons naming it: the launch offset is resolved at the
   first update with `TURRET_INVALID`, using the launcher's current
   transform, and the rest of the flight follows the retail
   launch/no-turn/turning/special-speed/straight-down and collision
   ordering, including two logic-random jitter draws per special-speed
   frame. Its terrain check measures against the clipped height of the
   missile's own layer; the ground-collision handoff runs only when a
   `PhysicsBehavior` hands collisions to the projectile, as in the
   original's collide dispatch. The flight state is created with the
   module and is an invariant thereafter: a `NeutronMissileUpdate` module
   without it is an internal error, not a missing-state fallback. A
   projectile's `SpecialPowerCompletionDie`
   receives the firing object as its creator; the firing object's own
   completion notification still stops with an explicit unsupported error.
   The delivery decal, launch and ignition FX, exhaust particles and
   drawable hiding are client effects. `EMPUpdate` is dispatched through
   the frame loop, as above.
   `NeutronMissileSlowDeathBehavior` is dispatched through its slow-death
   update arm and its die module. `LeafletDropBehavior`, every frame: its
   first update sets its fired flag (the original also attaches the
   client's particle system when the data names one), then, until its
   `Delay` has passed, it
   sleeps forever without disabling; after that it disables enemy infantry
   and vehicles within `AffectRadius` (`FROM_BOUNDINGSPHERE_3D`) through
   `DISABLED_EMP` until `now + DisabledDuration`, and wakes every frame.
   Its `onDie` runs the same attack unconditionally, without a die-mux,
   damage-type or `m_fxFired` test
   (`reference/ea-EMPUpdate.cpp:418-438,449-477,481-487,491-531`). With
   stock `Delay = 2500` the first update sleeps forever, so the real
   disable comes from `onDie` when `HeightDieUpdate` kills the container;
   the port does not wake it early. A non-positive radius disables nobody,
   matching the community fix for the original's unset iterator
   (`reference/community-EMPUpdate.cpp:506-507`). `TensileFormationUpdate`,
   every frame once enabled: its constructor takes `Enabled`, sets no wake
   frame and walls its footprint at the origin; a disabled member sleeps 30
   frames until its body is damaged, then enables and removes the wall at
   its current position. It links up to four members within 1000 by
   `FROM_BOUNDINGSPHERE_3D` distance in the partition's `ITER_FASTEST`
   order, keeping record lows with a strict comparison so equal distances
   keep the first, and draws one logic-random orientation
   (`reference/ea-TensileFormationUpdate.cpp:122-158,169-214`). Each update
   adds the ground slope to its inertia, applies 0.95 friction, topples the
   nearest shrubbery with the inertia as its speed and no bounce, blends
   toward each link's offset at 0.93/0.07 under the lowest slide elevation,
   and sets `POST_COLLAPSE`/`MOVING`/`FREEFALL`; every 30th life it
   damages each member within 100 and each link, and past life 300 it
   clears those conditions, becomes rubble, marks its footprint as rubble
   and sleeps forever
   (`reference/ea-TensileFormationUpdate.cpp:223-383,392-435`). Stock
   `AvalancheChunk`/`AvalancheLeadChunk` objects are not placed by stock
   maps, so the behaviour is effectively test-only content. The drawable
   gate, crack sound and model conditions are the client's, and links,
   inertia and life are not serialized.
   Any other due
   update is an error naming the module, so
   a frame either matches as far as it goes or stops.
3. `checkDisabledStatus` clears each disabled object's disabledness whose
   frame has come, in object-list order, through `clear_disabled`: special
   powers unpause, a forever disabledness clears from the first rider, a
   weapons spawner's slaves clear, and the no-disabledness edge runs.
   Nothing else a new game disables ends (all until `FOREVER`).
4. The partition manager (`crates/logic/src/partition.rs`) is ported
   as far as its cells: `init` makes cells of `PartitionCellSize` over
   the map's first boundary, counted with the original's ceiling, which
   adds a cell when the map divides evenly (200 units at 40 is 6 cells),
   each caching its ground range. `newObject` registers each object
   after its create modules, allotting it the square of the cells across
   its diagonal (every shape falls through to the box's count, at least
   4) and putting it at the front of the dirty list. An update takes
   each dirty object from the front, fills its cells (half-cell steps
   over a box, a Bresenham circle for spheres and cylinders, the square
   under a small object) and, when the cell holding its position
   changes, runs `onPartitionCellChange`: its last look lingers in the
   undo queue for `UnlookPersistDuration`, then it shrouds for non-allies
   and looks for allies (everyone if `REVEAL_TO_ALL`, and enemies and
   neutrals over `ShroudRevealToAllRange` unless built or hidden),
   unless dead or inside a container that is not a garrison; then its
   build cost and threat are spread over its vision range for its
   player, falling off linearly, each taken back before it is added
   again. An object with no vision range adds its value at a radius of
   one cell but its record is invalid, so it is never taken back, as in
   the original. Objects off the grid start with no cell and never look.
   A new game reveals the whole map to the replay observer before any
   object is made. Possible collisions, each pair once, are found for
   every object that is not immobile. Range searches find objects as the
   `FASTER_GCO` `getClosestObjects` does (ascending cell radius, the
   `m_radiusVec` offsets, each cell's newest object first, one visit per
   object) and return them in `ITER_FASTEST` order, the reverse of that
   discovery, because `SimpleObjectIterator::insert` prepends; the sorted
   modes sort that list with the original's stable merge sort, so equal
   distances keep the reversed order, and the script's nearest-building
   garrison searches sort near to far from the unit's 3D center
   (`ScriptActions.cpp:3418,3552`). The closest-object queries keep their
   separate record-low path. The objects' cached shroudedness
   and the display's shroud are not kept. `PartitionCell::crc` adds each
   cell's 16 shroud levels (current then active, each a `Short`) as one
   64-byte block, then its x and y as separate two-byte transfers;
   `PartitionManager::crc` derives those coordinates from its
   `y * cellCountX + x` array order. Threat, cash, object intersections,
   cached ground heights, the dirty lists and object partition data are
   not serialized. `crates/logic/src/logic_crc.rs` ports
   `GameLogic::getCRC`'s light CRC (`reference/ea-GameLogic.cpp:4054-4121`):
   `MARKER:Objects` and the newest-first object CRCs, the game-logic seed
   CRC as an `UnsignedInt`, `MARKER:ThePartitionManager`,
   `MARKER:ThePlayerList` and `MARKER:TheAI`. The AI part is the pathfinder,
   then one `MARKER:TAiData` link per `TAiData` in the chain (map.ini
   overrides first, then the loaded `AIData.ini` values; 24 fields per
   `reference/ea-AI.cpp:953-981`), then each live `AIGroup`. Markers carry no
   length, and the result is `htonl`. The frame interval, cached values and
   replay comparison are ported through `frame::update_frame` and
   `dispatch::misc` (replay findings 11-12); the save-game path does not
   call this.

   `crates/logic/src/art/object_crc.rs` ports the object part of the light
   logic CRC. `Object::crc` adds the private-status byte (effectively dead,
   undetected defector, captured, off map), the 48-byte transform, the id,
   the low 64 bits of the completed-upgrade mask, the experience and
   four-byte veterancy level, the body health, the weapon-bonus condition,
   a constant 1.0 damage scalar, and each present weapon: the raw
   template-name bytes, slot, ammo in clip, the four firing timers,
   projectile stream, `INVALID_ID` laser, max shot count, current barrel,
   shots for the current barrel, a `u16` scatter count and each index as an
   `Int`, the template-derived pitch-limited byte and the live
   `m_leechWeaponRangeActive` byte.
   Status, name, team, geometry, producer, builder and save-only fields are
   not serialized. `GameLogic::getCRC`'s object prefix adds `MARKER:Objects`
   as raw bytes and then each live object newest first; the light
   `XferCRC`'s ASCII transfer has no length header. The damage scalar
   remains 1.0 because that field is not modelled, and the low-64-bit
   upgrade read is not proven against a retail trace.
5. Collisions (`crates/logic/src/collide.rs`) are processed newest pair
   first. The heights must overlap (a sphere reaching its radius below
   its position, other shapes none), then the original's shape tests
   decide: a sphere against another shape is tested from the sphere,
   by the slice at the other's top or bottom when its center is outside
   it; boxes by whether a corner of one lies inside the other, a circle
   against a box as a square, and two non-spheres closer than their
   smallest radius collide outright. Neither may have `NO_COLLISIONS`;
   each then collides with the other (the second only if neither is
   destroyed, the normal flipped), each collide module in turn while
   the object still collides, and each that is not immobile is dirtied
   for another collision check next update. Ported responses:
   - `PhysicsBehavior` (its constructor's state is ported): none
     between a container and what it holds, two parachuting objects,
     or objects either ignores; none with an object without physics
     unless it is immobile; crushing needs motion, and a moving crusher's
     first overlap gives the crushee a zero-amount `DAMAGE_CRUSH` from the
     crusher. An AI object leaves
     the collision to its AI unless dead or parachuting into something
     immobile, and the AI ignores it unless both objects move on the
     ground (item 6 picks the current locomotor; where the cells are
     unknown, the answer is given only where it cannot depend on the cell:
     no locomotors and all-air sets answer no; an all-non-air set with a
     ground locomotor answers yes unless held or falling (the ground
     fallback always gives it a current locomotor); an all-non-air set
     without one answers no, since a cell it does not match leaves no
     current locomotor; and a set mixing air and non-air locomotor surfaces
     remains an explicit unsupported stop because the pathfinder's cell
     decides).
     Two units at rest half a pathfinding
     cell or more apart ignore each other; nearer, unless the first is
     using an ability, each that is idle looks for the nearest place it
     can stand (`adjustToPossibleDestination`, item 6) and moves there
     (item 7). A unit counts as moving when its locomotor goal type is
     not `NONE`, as `blockedBy` reads it. A moving unit is blocked
     (`blockedBy`) unless near the machine's goal (within a cell, with a
     goal cell), able to crush
     the other, facing the other's way while both are infantry
     (crossing infantry pass), backing up, or off the collision's angle
     (behind it, or beyond 45 degrees, 33.75 against one standing
     still, unless both close in, when path priority decides); two on
     one spot leave it to path priority (dozers, then vehicles over
     infantry, then the one ahead, then the lower ID). A blocked unit
     marks it; unless its fellow moves and waits for a path, it caps its
     speed (`calculateMaxBlockedSpeed`) and counts at least one blocked
     frame. One that needs to turn (`needToRotate`: waiting for its own
     path, or, not wandering, more than six degrees off the point on its
     path it heads for) counts just one; one facing the right way is
     stuck against a fellow at rest, and waits on a moving one it does
     not block. A vehicle telling infantry out of its way, and a
     deadlocked unit without path priority moving out of the other's
     way, are errors. Projectiles handle their own collisions through their
     `ProjectileUpdateInterface`, so the collision force is not applied
     to them. Otherwise the collision applies a force: between the
     geometries' centers (half the height up, but a sphere's), with
     bounding spheres in 3D for an object above the terrain or bounding
     circles in 2D, overlapping objects push each other apart by the
     overlap (at most 5) over the distance (at least 1), recording the
     other as the last collidee; against something immobile the object
     instead bounces as off the ground, by its speed (at least a 150th),
     mass and the clamped structure stiffness, and stops (a parachute
     jammed out of it, and falling onto a structure or as a vehicle,
     are errors). The force is an acceleration over the mass, waking
     physics.
   - Containers (`OpenContain`, and the garrisons, transports and others
     derived from it) take in only an AI object trying to enter, which
     none is as a game starts; a parachute minds only the ground.
   - `SquishCollide`: a crusher with physics that does not take the
     object as an ally squishes it only when touching its center and
     moving toward it, dealing `HUGE_DAMAGE_AMOUNT` `DAMAGE_CRUSH` and
     giving an undetected defector away. An object whose AI targets the
     crusher is spared while it has a `HijackerUpdate`, or while its
     first `SpecialAbilityUpdate` resolving to
     `SPECIAL_TANKHUNTER_TNT_ATTACK` is active.
   - `ToppleUpdate`: a crusher above level 1 topples it
     (`Object::topple`), away from the crusher across the ground at the
     crusher's speed (none without physics). Upright and alive, it wakes
     every frame (killed as it starts when `KillWhenStartToppling`,
     upright and without a fall). The direction is
     normalized (a named object's, which a script may set, is an error);
     the fall's speed and acceleration are the initial percentages of
     the speed. A fence (left or right only) falls the side nearer the
     direction and leaves the pathfinder's map then: a fence's line
     gives its cells up (`removeObstacle`: clear again, zones to fill),
     another object leaves as a unit (a structure's footprint is an
     error). It turns about z, over as many frames as
     `ANGULAR_LIMIT` (a 64th short of a right angle) over twice its speed
     (at least one; with no speed, one), to lie across the direction,
     takes `TOPPLED`, and a tree leaves its stump, neutral, where it
     stood (burned if it was). `ToppleUpdate::update`, falling, turns
     (`In_Place_Pre_Rotate_Z`) for its frames left, then falls about x
     and y by its speed up to the limit; at the limit it bounces back by
     its bounce percentage, or stops if too slow or told not to bounce
     (dying by toppling then is an error); short of it, it speeds up.
     Every frame; upright or down, it sleeps forever. Sway, FX and
     shadows are the client's.
   - `FireWeaponCollide`: it fires only with all its required statuses
     and none of its forbidden ones (`m_everFired` is never set, so
     `FireOnce` never stops it), then fires its `CollideWeapon` at what
     touched it, loaded for the shot. A weapon with `RequestAssistRange`
     asks kindred members of its player to assist before the shot. A
     one-round self-reloading weapon without a shared reload time keeps its
     weapon, barrel rotation and reload delay between collisions, so it fires
     only when ready; a shared reload time still fires on every collision.
     A module without a `CollideWeapon` fires nothing (the original crashes in
     `Weapon::Weapon` while the module is constructed); the weapon cases
     the firing path does not port are errors.
      - The crates: `CrateCollide::isValidToExecute`, then each crate
     module's own checks in module order, a module that rejects the target
     being skipped; the car bomb, hijacked vehicle, veterancy, money,
     salvage, unit, command center, superweapon, supply center, power
     plant, internet center, military factory and supply dropzone sabotage
     crates' checks are applied and their effects ported. Fake-building
     sabotage (a saboteur with an AI acts only on its goal object) deals the
     target its own maximum health in unresistable, detonated damage from the
     saboteur. A car bomb refuses aircraft,
     boats, an existing car bomb and a target
     with no free car-bomb weapon set; a hijack refuses aircraft, boats,
     drones, immune-to-capture objects, already-hijacked vehicles,
     occupied transports and non-enemies. A terrorist's car bomb and a
     hijacker convert the AI's goal object when it has an AI, and any
     valid target when it has none. The car bomb detonates a booby trap
     first (cancelling if either then dies), sets `WEAPONSET_CARBOMB`,
     defects the target to the terrorist's default team with no
     detection time when that player has one (a missing default team uses
     the neutral player's default team, as `Object`'s null creation team
     does), transfers the script name, copies vision and the
     shroud clearing range (relooking when it changes), takes the
     `IS_CARBOMB` status bit and copies veterancy. A hijack changes the
     target to the hijacker's default team when that player has one (a
     missing default team likewise uses the neutral player's default
     team), takes the `HIJACKED` status bit, moves it to its own position
     and idles it when it has an AI, cancels its modelled dozer build and
     repair tasks, transfers the script name and gives both the greater
     veterancy; a target without an AI, which only a building pickup
     admits, still takes the team, status, name and veterancy but no AI
     orders. A target with `EjectPilotDie` carries the hijacker along:
     its `HijackerUpdate` (when it has one) gets the target, rides and
     updates, and the hijacker becomes `NO_COLLISIONS`, `MASKED` and
     `UNSELECTABLE`; the hijacker is idled, gives the vehicle its vision
     and shroud ranges and leaves the partition manager, and is not
     destroyed. `HijackerUpdate` keeps it at the vehicle's position (its
     `KINDOF_AIRCRAFT` or airborne state remembered) and, when the vehicle
     dies or is gone, ejects it: back in the partition, the three statuses
     cleared, idled, and when the target was airborne put in a new
     `ParachuteName` chute (a chute other than a `ParachuteContain` is an
     error). A salvage crate takes the first eligible armor
     upgrade with no chance draw, else a weapon upgrade that passes
     `WeaponChance`, else a level that passes `LevelChance`, else money in
     `MinMoney..MaxMoney` (a 100% chance and a constant money range draw
     no random number). A unit crate makes `UnitCount` `UnitName` objects
     on the picker's player's default team, or on the neutral player's
     default team when it has none, each within 20 of it and at its
     orientation; a missing template leaves the crate. Command-center and
     superweapon sabotage recharge
     every special power of the target (a local power's available frame is
     now plus its reload time; a shared power's player ready frame is reset
     or started now), and supply-center sabotage moves
     `min(StealCashAmount, the target player's money)` to the saboteur's
     player and counts it earned. Power-plant sabotage sets the target
     player's `power_sabotaged_till_frame` to now plus
     `PowerSabotageDuration` and immediately runs the brownout callback,
     taking the radar and putting every `POWERED` object into
     `DISABLED_UNDERPOWERED`; internet-center sabotage sets
     `DISABLED_HACKED` until now plus `SabotageDuration` on the center and
     every direct contained rider, and disables every `SpyVisionUpdate` of
     every internet center the target's player owns before disabling the
     target; the target's own disabled edge then sets that update's
     disable to `UINT_MAX` until the object is re-enabled, and a wake from
     it restarts the self-powered interval
     (`reference/ea-SabotageInternetCenterCrateCollide.cpp:125-190`,
     `reference/ea-SpyVisionUpdate.cpp:84-112,128-134`).
     Military-factory sabotage sets the
     same disabledness on the factory. Supply-dropzone sabotage restarts
     the target's first `OCLUpdate` timer with one logic random delay in
     `MinDelay..=MaxDelay` and moves `min(StealCashAmount, the target
     player's money)` to the saboteur's player and counts it earned. All
     seven require the saboteur's AI goal to be the target when it has an
     AI. Their FX, radar, EVA, audio, floating text and academy records are
     the client's or the score's. An owner without a default team is an
     error.
6. The pathfinder's ground cells (`crates/logic/src/pathfind.rs`):
   `startNewGame` runs `newMap` after the bridge pass, over the cells
   the largest boundary covers (`getMaximumPathfindExtent`, cells of 10
   units). Each cell is a cliff where its top left corner is a cliff
   cell and water where any corner is under water; then every clear cell
   beside a type with the cliff bit (`& CELL_CLIFF`, as the original
   tests it, a bit rubble and impassable share) becomes a cliff, and
   the clear cells around those are pinched. The objects already made
   then mark their footprints, newest first, and each object of the
   second pass marks its own once built (`addObjectToPathfindMap`).
   Mines, projectiles and bridge towers mark nothing (a terrain
   bridge's `GenericBridge`, a small box at its middle, marks like any
   structure where the middle is near the ground); a fence that is
   not a defensive wall marks a line a tenth of a cell wide; otherwise
   only an immobile (or disabled), not small structure at most a cell
   above the ground, or a blast crater, marks cells: a box in half-cell
   steps (counted with the ceiling that adds a step to whole numbers),
   a sphere or cylinder as a circle grown by 0.4 cells. A script that
   spawns a `KINDOF_BLAST_CRATER` first digs the terrain under it
   (`createCraterInTerrain`: a small or non-positive radius does nothing,
   rows run from 0, the displacement truncates, and the ground only
   lowers), then marks its footprint. Neither reaches
   the last row or column of cells. Only a clear or impassable cell
   takes the obstacle, which makes it rubble if the body is rubble.
   Then, within two cells of what it marked, a clear cell with fewer
   than two clear orthogonal neighbors or four in all becomes
   impassable, and a clear cell beside an obstacle (not only
   diagonally) is pinched. An obstacle cell holds one of the pool's
   30,000 cell infos; with none left it is an obstacle without its
   record. The AI's current locomotor is picked when its set is chosen,
   from the cell under the object: at the origin while it is made (and
   for a jet's taxiing set), at its place for a locomotor upgrade on
   being built. It is the first locomotor for the cell's surfaces
   (clear: ground or air; water, rubble and cliff: those or air; the
   rest: air; off the map counts as clear), else the first for the
   ground. On maps with `WaveGuide1`, whose water grid height comes from
   the client's mesh, the cells are unknown, and so are the locomotors
   they pick, as they are before `newMap`, where the original has no
   cells to read. `AIUpdateInterface::isDoingGroundMovement` with an
   unknown current answers false for an empty or all-air set and for an
   all-non-air set without a ground locomotor (a water-only
   `BasicBoatLocomotor` set can be left with `m_curLocomotor == NULL` on a
   cell it does not match, as EA's ground fallback finds nothing); it
   answers true for an all-non-air set with a ground locomotor unless held
   or falling; and it remains an explicit unsupported stop only for a set
   mixing air and non-air locomotors. A water locomotor that the cells did
   pick is ground movement. `Pathfinder::updateAircraftGoal` first removes
   the old goal; with no current locomotor, `isAircraftThatAdjustsDestination`
   is false, so an aircraft claims no goal cells rather than stopping. A
   known hover or wings locomotor claims its goal's cells, and ground units
   keep the ground path. Units' goals (item 2) share the cells' infos with
   obstacles: a cell gives its info back once it holds no obstacle,
   unit or aircraft goal. The cells' zones (`calculateZones`) are found
   as the map is classified, before any footprint: in blocks of ten by
   ten cells, each cell joins its left and upper neighbors of its type
   (a cell's zone kept in 14 bits), the zones are renumbered, each of
   the 16 layers takes one more, each block keeps its own tables of
   zones joined across water (any type with the water bit, so rubble
   too), rubble, cliffs and fences, and the map's tables join zones
   across blocks (hierarchically, for the same type), as terrain (an
   obstacle counting as clear), for crushers (a fence's cell beside a
   clear one), and then over water, rubble or cliffs, which a cell's
   left neighbor skips once it joined as terrain or for crushers, but
   its upper neighbor does not. Each footprint's changed cells lose
   their zones and take one back from a neighbor of their type
   (`updateZonesForModify`), and the zones are due again at frame 2
   (later, within 300 frames), when the pathfinder's update calculates
   them instead of finding paths. A fence's bounds have no high corner
   set; it is taken to lie past the map, the stack's value the
   community's retail-compatible build finds off the destroy list. The
   terrain's bridges each have a layer of their own cells
   (`PathfindLayer`), allocated as the map's are over the bridge's
   bounds in whole cells (the original's margin, `PATHFIND_CELL_SIZE/100`,
   is 0 in integers), a cell more each way, within the map and short of
   its high edge (where `REAL_TO_INT_CEIL` adds one more to a whole
   number). After the ground's cliffs are pinched, each layer cell is
   classified (`classifyLayerMapCell`), first releasing any old cell info
   unconditionally as `PathfindCell::reset` does, unlike `releaseInfo`'s
   guarded release, so reclassification returns it to the pool: clear
   with all four corners on
   the bridge (within its bounds and either triangle of its corners,
   `Point_In_Triangle_2D`); otherwise impassable, or blocking the bridge
   if some corner is on it; a cell a side crosses (`LineInRegion`, each
   side pushed out by 0.51 of a cell, then by twice that) blocks it;
   else a cell an end crosses (pulled in by a cell) is clear, and one an
   entry line crosses (pushed half a cell off the end) is clear and
   connects to the ground cell, which connects back. Where a
   non-impassable layer cell that is not an entry has the bridge's
   plane (`PlaneClass`, normalized with `Inv_Sqrt`) less than 10 above
   the ground at its middle, the ground cell blocks the bridge (unless
   an obstacle). The ground
   cells just off the ends (0.7 of a cell along the bridge) are its
   start and end. Each layer takes the next zone after the ground's
   (unused ones too), which its cells take; the blocks of a used layer's
   start and end cells (by truncating division, so -1 is the first), and
   of every ground cell leading onto a layer, interact with bridges, and
   a clear ground cell leading onto a layer joins its zone
   hierarchically. A footprint's `updateZonesForModify` clears the flag
   of the blocks it touches. A search reaching a cell that leads onto a
   layer (`checkChangeLayers`) opens the cell at its place on the other
   at the same cost, and a hierarchical search through a block that
   interacts with bridges expands the layer through its ends. Landmark
   bridges' and walls' layers are ported, so every stock map's zones are
   known; more zones than the original's 24,000 are still an error. Units' positions share the infos too
   (`updatePos`): whenever an object with an AI moves to a new integer
   position (`REAL_TO_INT`, truncating, of x and y, which
   `setTriggerAreaFlagsForChangeInPosition` keeps for every object but
   projectiles and inert ones, from placement on), a mobile unit moving
   on the ground stands on the cells its goal would claim around the
   cell under it (or the nearest corner), leaving the ones it stood on;
   a unit not moving on the ground leaves them, and so does a rider
   leaving the world. A cell whose goal unit stands on it is fixed
   (`UNIT_PRESENT_FIXED`); a unit cannot stand on a cell another fixed
   there, and a cell keeps its info while anyone stands on it. Before
   the map is ready nothing is marked, though the integer position is
   kept. The trigger areas entered and exited are not kept. A move
   (placement included) sets the `OFF_MAP` status unless the object is
   strictly inside the map's extent (the first boundary); on the stock
   maps 7,510 objects are off the map after frame 1.
   Where a unit may end a move (`checkDestination`): an aircraft that
   adjusts its destination (its current locomotor hovers or has wings,
   even on the ground) minds only other aircraft's goals; other units
   need the cells around the destination's cell on the map, not
   obstacles (but those of the obstacle the unit's AI ignores) or
   impassable, and not an ally's goal, nor the goal of an
   enemy standing on it (the ignored obstacle's goal does not count), unless it could crush the enemy (an unmanned
   or non-crusher cannot; whether a crusher can is an error). The
   nearest such place (`adjustToPossibleDestination`): a destination off
   the map fails; one the unit can claim in its zone stands; otherwise
   the cells around it are tried in a square spiral (one right, one
   down, two left, two up, three right, and so on), until 400 have been
   tried, for a passable cell in the unit's zone (zones for its
   locomotors' surfaces, as a crusher if it is one, and as terrain from
   an obstacle). Each such cell becomes the destination even when the
   unit cannot claim it, and the first it can claim ends the search.
   The search is an error where the zones or cells are unknown. Paths
   are found as moves ask for them (item 7). Not ported: removing
   footprints.
7. Moves (`crates/logic/src/ai/moving/`): `aiMoveToPosition` from
   the AI or a player, through `aiDoCommand` (the dead, a computer
   player's sleeping units, and a player's command to a module whose
   `ForbidPlayerCommands` is set ignore it) and `privateMoveToPosition`
   (an immobile or disabled object stays), clears an idle unit's
   machine (its goal position zeroed), sets the goal through
   `setGoalPositionClipped` (a player's position is kept half a
   partition cell inside the map's extent; an aircraft significantly
   above the terrain keeps at least its current locomotor's preferred
   height from the edge instead), clears its blocked state, keeps the
   command's source and enters `AI_MOVE_TO`; each change of state wakes
   the AI module next frame if it sleeps longer. A dozer's or worker's
   move or path command clears `ACTIVELY_CONSTRUCTING`, and a player's
   also cancels the build or repair task it is running before the base
   command and resets its primary machine to idle (a dozer idles; a
   worker moves to its own position). The forbidden-command gate applies
   to position moves and entering, not yet to the other moving commands.
   Entering
   (`AIMoveToState`, `AIInternalMoveToState::onEnter`): the current
   locomotor restarts its donut timer (an ultra-accurate one keeps the
   destination as given), the AI starts moving, the destination moves
   to the nearest cell the unit can claim and reach
   (`adjustDestination`: the destination's cell, then the square
   spiral of up to 400 cells; not cliffs, nor, for a human player's
   unit, outside the logical extent; reachable through the zones,
   `clientSafeQuickDoesPathExist`, from the unit or else from the
   destination) or, failing that, snaps to the nearest goal
   (`snapClosestGoalPosition`), and is claimed; then the path is
   requested and queued (`queueForPath`, once per object, 511 at
   most), the extra distance is 0 and the speed as fast as possible.
   The logical extent is set (the terrain's first boundary in whole
   cells, less one) only when the pathfinder's update finds paths, so
   before the first, a human player's unit can end a move only in the
   first cell, which the spiral reaches from destinations near the
   corner. The state's update notes the frame while it waits.
   The pathfinder's update serves the queue from its head
   (`processPathfindQueue`) until its searches have given back 5,000
   cells. A unit still waiting computes its path (`doPathfind`,
   `computePath`): the old path goes and, to a destination its surfaces
   can stand on (`validMovementPosition`, truncating), `findPath` checks
   that the zones join the ends, marks the zone blocks a hierarchical
   path crosses passable, then searches the cells. The hierarchical
   search (`internal_findHierarchicalPath`) is an A* over the blocks'
   edges, outward from each edge's middle, stepping only through an
   edge cell that already holds an info, as retail Zero Hour does; it
   reaches the goal's block in the goal's zone, and marks passable the
   blocks of its cells and those within a block's width of its start
   (with no such path, every block is). The cell search
   (`internalFindPath`) needs a goal the unit can claim in its zone (as
   terrain from inside an obstacle) and keeps the original's open list,
   sorted by total cost with a new cell after those costing the same.
   Each cell expanded first opens the cells on Bresenham's line to the
   goal, at half a step each from the one before, while the way is clear
   (no pinch, cliff, unpassable block, ally fixed there or enemy it
   cannot crush); then the eight neighbors, a diagonal only beside an
   open orthogonal one. A step costs 10, or 14 diagonally, plus 4, 8 or
   16 for a turn of 45, 90 or 135 degrees, 24 into a pinch, 98 onto an
   unpinched cliff less than a cell higher or lower, 42 near
   allies moving within ten cells of the start or for allies fixed there
   (which mark the path as blocked by allies), 1,000 for a block not
   marked passable or an obstacle; the remaining cost is ten a cell
   along the longer axis and five along the shorter. A human player's
   unit stays within the logical extent, a dozer may cross its own
   side's structures, and a unit starting where it cannot stand tunnels
   out. The path is built back from the goal (a pinched goal reached
   from an unpinched cell gives way to that cell) through the middle or
   corner of each cell, with the unit's own position first, and is
   optimized: each anchor links to the farthest node it reaches in a
   passable line (`isLinePassable`), onto an unpinched cliff, one
   diagonal step away, or along a straight run of steps on an axis or
   diagonal, the run checks carrying their last differences into those
   after them as the original's do. The ground path's width check
   (`isGroundPathPassable`) looks each cell up on its own layer and lets a
   narrow cell past only when it is a non-ground cell following another
   cell of the same bridge layer; a step from the ground onto a
   deck must be as wide as the path on both, so a group path keeps its
   entry node. The searches take their cells'
   infos from the pool and give back those of the cells on their lists.
   An ultra-accurate locomotor ends the path exactly at the destination;
   the locomotor's goal becomes the path, the unit claims the path's end
   and stops waiting, and its state's update takes the path, keeping the
   goal it is for and giving up its one more repath. With no path found
   and none kept, the unit takes the closest path (`findClosestPath`,
   with no cost factor) and tries again later (`m_retryPath`): from
   where it can stand and move (no enemy it cannot crush fixed around
   it, allies moving counting when it is blocked and stuck), a
   hierarchical search that settles for the block cell nearest the goal
   marks the blocks passable (every block without one, or when the unit
   starts where it cannot move, which tunnels out); the cell search then
   keeps, among the cells it closes that the unit could claim (from a
   stuck start, only those it can stand on), the nearest the goal by
   squared cell distance (plus its cost so far, squared over a hundred,
   times the factor), skips a cell over twice as far as the nearest
   unless a hierarchical path was found, fewer than 2,001 cells were
   opened and the nearest is at least 1,000 squared cells away (ten by
   ten by the cell size, as the original mixes units), and, on
   reaching a goal it cannot claim (unless the goal is the ignored
   obstacle's, airfields' cells taking over the ignored obstacle), goes
   on for a closer cell without opening more. The goal's path, or the
   nearest cell's (whose middle becomes the requested destination), is
   built and optimized as above, around moving units when it is blocked.
   Following it, the
   state measures the distance left (`getLocomotorDistanceToGoal`: on
   the ground, along the path past its closest point, or straight to
   its end when that is longer or the path's distance is under a cell)
   and the locomotor heads for the point `computePointOnPath` gives: the
   closest point on the optimized path, segment by segment, then the
   end of its segment if in a passable line (or the next segment's
   middle, past half way or within a unit of the end, if passable too
   and the end can be optimized past), else half way along what is left
   if far off the path and passable, else farther along the segment the
   closer the unit is to it. The point is cached and comes back up to 20
   times while the unit stays within a tenth on each axis. The speed is
   the desired one within the locomotor's top speed for the body's
   damage, a blocked unit slowing to its blocked speed and then by 5% a
   frame (one no longer blocked picking up by 5% a frame, from at least
   a fifth of that speed). The locomotor's move toward the point
   (`locoUpdate_moveTowardsPosition`) stops holding the position, stops
   braking far enough out to stop from top speed, pushes a ground unit
   standing on terrain it cannot cross on its current layer back toward
   valid cells (`fixInvalidPosition`, not a dozer, not one already
   leaving; the unit's movement checks read the object's layer, while a
   garrison exit uses the ground layer and a transport's rider check the
   container's layer), counts
   from the straight distance when that is longer (braking past twice
   the path's), and marks the unit as driven with a null motive force.
   A unit still blocked slows to its speed and only turns toward the
   point; otherwise legs turn toward it (wandering from side to side if
   they wander) at the turn rate, twice as fast ultra-accurate, and
   push along the new facing toward a speed that drops the more they
   turn, none past 45 degrees, down to the least speed within braking
   distance (`calcSlowDownDist`'s 5% fudge), with no more force than
   needed; a unit that was braking slides straight at its forward speed
   (`getForwardSpeed2D`, with its axis-by-axis quirk), at least a third
   of a cell a second, not past the point. Climbers
   (`moveTowardsPositionClimb`) set `CLIMBING` once the goal is more than
   a cell above or below, back toward a drop with the desired angle and
   speed delta inverted, divide the desired speed by
   `4 * max(|ground - z|, 1)` on a slope, clear `CLIMBING` once level,
   and otherwise brake and push as legs do. Treads turn toward the point
   too (the angle they had to turn slowing them likewise, or to 60% of
   their speed within two cells while still turning), brake once closer
   than they would coast to a stop (two thirds of their speed over the
   time braking takes), harder the closer, up to five times, stop
   braking past twice that distance and a cell, and while braking slow
   by their braking past the stopping distance, by half of it past
   three quarters of it, else keep their speed. Then the height behavior
   runs, and the unit is an airborne target above the locomotor's
   targeting height. A behavior that overrides `aiDoCommand` handles its
   own commands before the base: a flight deck records or resets its
   designated order and never moves, so a stock airfield ordered to move
   is a no-op rather than a stop. An AI module whose move has no such
   override and is not one of the ported base modules still stops by name,
   and `locoUpdate_moveTowardsPosition` handles `LOCO_OTHER` and any
   unknown appearance with the upstream default
   (`moveTowardsPositionOther`).
   A move-to, attack-move-to, enter, follow-path or follow-waypoint-path
   on an `OBJECT_STATUS_IMMOBILE` object, and an empty follow path, fail to
   `AI_IDLE`; an enter failure also runs `AIEnterState::onExit`, clearing
   the ignored goal and invalid-position allowance, and a move out of the
   way fails its temporary state, destroying the path and clearing the
   moved-out-of-way flags. The remaining states built on the internal move
   (a jet's landing, a combat drop, docking or evacuation legs, a guard
   return, a wander, and a chase's direct internal entry) still stop by
   name until their callers select the failure state.
   `AI_DEAD`'s exit only clears the drawable's dying condition, so it
   is a no-op. A stuck unit's path is patched (`patchPath`): its old path is
   scanned backwards from the end
   while its cells can be passed, with the two-cell window for transient
   units; an A* search to any old-path cell past the first it cannot pass
   prepends the old tail and optimizes the result. A unit with no old
   path takes `findClosestPath`. A failed patch gives up the old path,
   waits one second (30 frames), snaps the final position (no move state
   stores it yet), clears the locomotor goal and the blocked and stuck
   flags. A move state's own
   repath requests the path and then starts the move, clearing the stale
   blocked flags.
   Following a path (`aiFollowPath` and `aiFollowExitProductionPath`,
   through `aiDoCommand` as above, then `privateFollowPath`): an
   immobile or disabled object stays; an idle unit's machine is cleared
   (with its goal path), its goal set to the path's last point, the path
   kept as its goal path, the command's source kept, and the object to
   ignore as an obstacle taken (`ignoreObstacle`); it enters
   `AI_FOLLOW_PATH` (or `AI_FOLLOW_EXITPRODUCTION_PATH`, which also lets
   it path through units, no longer blocked and stuck, and keeps its
   destination as given). The state (`AIFollowPathState::onEnter`) heads
   for the first point through `AIInternalMoveToState::onEnter`,
   adjusting the destination as the state was made to; then, with a
   next point, the unit is to go past this one by the distance to it
   (four cells more if another follows) and adjusts no more, and at the
   last it adjusts as the path's end may be, a projectile's current
   locomotor becoming precise in height. Its update sets the machine's
   goal to the point and runs the internal move; a move that ends goes
   on to the next point (a failed one retries up to its count),
   skipping points within a cell, and a projectile's locomotor becomes
   precise on the last segment. `AIFollowPathState::onExit` ends the
   move, stops pathing through units and clears precise height. Not
   ported: following by other AI modules (a worker's and a supply
   truck's are). While `computePath` searches, the
   pathfinder ignores the unit's ignored obstacle
   (`setIgnoreObstacleID`): `validMovementPosition` passes its cells,
   and `internalFindPath` compares terrain zones when the goal is on it;
   `checkForMovement` passes cells the obstacle stands on. A unit leaving
   its factory through units takes a quick path
   (`computeQuickPath`: straight from where it stands, at the
   destination's height, to the destination on the ground; an
   aircraft's is an error), and paths through units no more, its goal
   the destination; idle allies standing on the cells along the line
   (`moveAlliesAwayFromDestination`) would move away from it, an error,
   as is a line off the ground layer. Physics' `onCollide` ignores the obstacle either object's AI
   ignores. Before that return, an infantry that ignores a
   `DISABLED_UNMANNED` vehicle takes it over: the disable is cleared,
   the vehicle is marked captured, defects to the infantry's team with
   detection time 0 (its contained, under-construction, sold and
   same-default-team early returns still leave the other effects),
   takes the infantry's script name, and the infantry is destroyed.
   Non-infantry and reciprocal-ignore collisions still return without a
   push. `processCollision` leaves alone a unit ignoring
   collisions for a while (`setIgnoreCollisionTime`) or pathing through
   units. Healing searches and
   `wakeUpAndAttemptToTarget` skip units that are not idle. The moving
   model condition is the drawable's and is not kept.
   Following a waypoint path (`aiFollowWaypointPath`, then
   `privateFollowWaypointPath`, as above) enters
   `AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`: its update sets the
   machine's goal to the waypoint and runs the internal move. On
   entering (`AIFollowWaypointPathState::onEnter` and `computeGoal`),
   the goal is the waypoint on the ground (on a wall, at the wall's
   height and layer), the path extra distance a tenth of a cell and the
   ground lengths of up to five first links ahead
   (`calcExtraPathDistance`), and the destination adjusted (by a unit
   moving on the ground) only at the path's last waypoint (no link that
   does not lead back, `hasNextWaypoint`), a projectile's current
   locomotor becoming precise in height. An offset goal off the map is
   pulled back on; a waypoint itself off it does not adjust and is
   appended to the path, and a last waypoint the unit cannot reach ends
   the state. A move that ends goes on to a random linked waypoint, not
   the one it came by, and the unit idles at the end.
   `AIFollowWaypointPathState::onExit` clears precise height and
   ultra-accuracy. Not ported: other AI modules' following.
   `RailedTransportAIUpdate`, every frame, finds its paths first
   (`loadWaypointData`: in each of 32 slots, the first waypoints named
   its prefix with `Start` and `End` and the slot's two-digit number),
   runs the AI update and makes its current locomotor ultra accurate.
   With no path yet it follows the one whose end is closest to it
   (`pickAndMoveToInitialLocation`, over as many first slots as paths
   were found) and is in transit; within 5 of that end, or idle, it no
   longer is. With no path end found (the original only asserts), it
   follows no waypoint: a mobile object's machine is cleared into idle
   without idling its riders, an immobile or disabled one stays as it
   was, its current path stays invalid and transit ends.
   `RailedTransportAIUpdate::aiDoCommand` ignores a player's
   move, move to an object, attack move, enter, follow path, waypoint path
   and get-healed command before the base AI dispatch, leaving the machine,
   its goal and its last command source unchanged; the two commands it lets
   through, execute-railed-transport and evacuate, are not modelled. AI and
   script commands take the base path. A player's `STOP` still clears its
   machine, and the player attack, guard and dock paths outside `moving` do
   not consult the filter. The dock it opens as it arrives is not kept:
   only docking reads it, and a `RailedTransportDockUpdate` with no one docking or
   unloading does nothing.
   `Pathfinder::crc` adds the extent (low `(0, 0)`, then high x and y),
   `m_isMapReady` and `m_isTunneling` one byte each, a zero obsolete
   `Int`, `m_ignoreObstacleID`, the 512-entry request array, its head
   and tail, the wall count, the 128-iteration wall loop,
   `m_wallHeight` and `m_cumulativeCellsAllocated`. Retail 1.04's wall
   loop adds `m_numWallPieces` 128 times, not the wall array, because
   `&m_wallPieces[MAX_WALL_PIECES]` aliases the adjacent count; the
   community tree preserves this under `RETAIL_COMPATIBLE_CRC`, and the
   port hashes the same bytes, so wall pieces affect the digest only
   through their count. The port keeps retail's 512-slot ring shape:
   `queue_head` is hashed, live requests occupy `queue_head`,
   `queue_head + 1`, ... modulo 512, taken slots are `INVALID_ID`, and the
   tail follows from head and length, so the digest matches after
   dequeues (`reference/ea-AIPathfind.cpp:5664-5685,5928-5942`). The cells,
   zones, layers, logical extent, open and closed lists,
   `m_moveAlliesDepth`, and the Rust-only `unknown`, `infos_in_use` and
   `start_alias` are not serialized. Nothing calls it yet: no frame-level
   CRC dispatcher is ported.
8. The partition's closest object query (`getClosestObjects`, with
   `FASTER_GCO` defined) is ported for distances between bounding
   circles across the ground (`FROM_BOUNDINGSPHERE_2D`) and between
   bounding spheres (`FROM_BOUNDINGSPHERE_3D`, each centered its
   `getZDeltaToCenterPosition` above its position), and with it
   `iterateObjectsInRange` from an object, which takes every object
   within range the filters allow (its callers so far do not depend
   on the iterator's sort). `init` files
   every cell offset across the grid, row by row, under the least
   distance in whole cells between points of the two cells (from their
   corners, in double precision through a single precision square root,
   with the ceiling's quirk). The search goes out ring by ring from the
   object's cell to the range in cells (`worldToCellDist`, again with
   the quirk), each cell's objects front first and each object once: an
   object nearer than the best so far (at first the range, compared
   strictly) that the filters allow becomes the best, and the first one
   found ends the search with its ring. As in the original, an object
   whose circle is within range but whose cells lie beyond the searched
   rings is not found. The repulsor filter allows an object with the
   repulsor status, or a living enemy that is a structure or not inert
   and is able to attack (an error: weapons are not modelled); stealthed
   objects are rejected unless detected or disguised.
9. The art's pristine bones (`crates/logic/src/art.rs`, with the W3D
   reader in `crates/formats/src/w3d.rs`), which logic reads for spawn
   points, exits, fire points and parking places, are ported:
   `validateCachedBones` makes the state's model (the
   asset manager loads `Art\W3D\<name>.w3d` on demand, the first
   prototype of a name winning, and its HLod's hierarchy tree likewise;
   a scaled copy only beyond its 0.01 epsilon, which scales the tree's
   translations) and poses it with `HTreeClass::Base_Update` under a
   root transform scaled by the drawable's scale, or, if the state has
   an animation, with its first one (`Get_HAnim` of `hierarchy.anim`,
   loading `Art\W3D\<anim>.w3d` on demand; a missing one leaves the base
   pose) at its first frame, or its last with
   `PRISTINE_BONE_POS_IN_FINAL_FRAME` (`HTreeClass::Anim_Update`: each
   pivot the animation covers, below its hierarchy's pivot count, then
   translated by its x, y and z channels' values times the copy's scale
   and turned by its quaternion channel's, each the identity outside its
   frames; a whole frame blends nothing). Each pivot's base is
   its translation then its quaternion's rotation, chained on its
   parent with `Matrix3D::Multiply`'s x87 order of operations, which at
   the logic's 24-bit precision is single-precision arithmetic. Each
   public bone name (`GlobalData`'s standard ones, then the state's),
   lowered, is found as a pivot other than the root (the first of the
   name), then `name01` onward until one is missing. Each model draw
   module gives the bones of the state `findBestInfo` picks for the
   drawable's condition (without its ignored conditions, the state with
   the most of its bits, then the fewest others, the first of equals).
   The condition kept is the drawable's `NIGHT` and `SNOW` (the map's
   time of day and weather, when models follow them, then the map
   object's `objectTime` and `objectWeather`, looked up after its
   upgrades), its weapon set's conditions, its body's damage, a
   transport's `LOADED` and an open container's door; an
   object under construction or sold is an error, and the other
   conditions modules set are not kept. A raw animation
   (`HRawAnimClass::Load_W3D`) is registered by its hierarchy's and its
   own names, the first of a name winning, with its hierarchy (loaded
   on demand) for its pivot count; channels for pivots past it are
   dropped, a pre-3.0 one's pivots shift by one, and the last channel
   of a type for a pivot wins. Its chunks are read as `ChunkLoadClass`
   reads them from the file: a sub-chunk is not bounded by its parent,
   so five stock saboteur animations, whose first channel is followed
   by four stray bytes, read a junk header whose size seeks past the
   file's end, and load with the channels before it; a raw animation that
   fails to load is an error. Compressed animations
   (`HCompressedAnimClass`) decode time-coded and adaptive-delta channels
   against their hierarchy's pivot count, dropping channels past it and
   keeping the last of a type; morph animations (`HMorphAnimClass`) load
   their pose animations on demand and sample the two pose frames around
   each whole morph frame, lerping translations and slerping orientations
   through the file's pivot-channel map. `Fast_Slerp` uses the retail
   `WWMath` tables (`Fast_Acos`/`Fast_Sin`, `Float_To_Int_Floor`), whose
   entries come from the platform's double `acos`/`sin`. Short quaternion
   channels read the four values `Get_Vector_As_Quat` reads, with zeros
   past the channel data. All 9,000 stock W3D files
   read (one stock animation's last chunk runs past its end, where the
   asset manager stops), with 4,117 raw and 21 other animations, and
   every HLod's tree is among them. Meshes keep their names
   (`Container.Mesh`, or the mesh's own) and vertices
   (`MeshGeometryClass::read_vertices`); a mesh without its header, or
   whose vertices are short, does not load: all 71,487 stock meshes do,
   with 3,653,899 vertices. Not ported yet: a name found only
   as a sub-object (whose transform
   depends on whether the hierarchy was evaluated before), and the
   name keys each cached bone allocates.
10. `PlayerList::newMap`, which ends `startNewGame` after its partition
    update, and `PlayerList::update`, from `AI::update` after the
    pathfinding queue (`crates/logic/src/ai_player.rs`). A computer player's
    `AIPlayer` starts its team and structure timers at 2 and, for a campaign
    AI, turns off unit building; an `AISkirmishPlayer` also starts the
    front/flank base-defense counters and angles at zero and
    `cur_warehouse_id` at `INVALID_ID`, and dispatches `processBaseBuilding`
    to `ai::skirmish_build::process_skirmish_base_building` after
    `doBaseBuilding`'s can-build-base and timer gates. `new_map_for` sends a
    skirmish player through `build_assistant::adopt_skirmish_build_list`: its
    side's `SkirmishBuildList` is copied with `Location` Z cleared, `Rebuilds`
    as a signed value, the building name, template, initial flag and
    `AutomaticallyBuild` kept, and script, health and priority defaulted; the
    newest live command center controlling the player gives the start,
    leaves the pathfinder and is destroyed; every command-center entry is marked initially built and the
    last one's position is the base position; the start's 3x3 cell of the
    maximum pathfind extent chooses a rotation when `RotateSkirmishBases` is
    set (zero otherwise), 3*PI/4 is added, and each entry's offset from the
    base position is turned with `newX = x*cos - y*sin` and
    `newY = y*cos + x*sin`. The original's second loop looks up the head
    entry's template, so a list whose head is not a command center does not
    move. A missing side list adopts nothing, skips the factory scan and
    base-center measurement, and still builds or adds a rebuild to the
    existing list; a list with no command-center object is installed
    unadjusted and its center is measured. The map's `BuildListInfo` carries
    `automatically_build` and `priority_build` as runtime AI state, defaulting
    to true and false like the constructor; the map chunk has no bits for
    either, so a parsed entry keeps those defaults. Adoption copies the
    side's `AutomaticallyBuild`, the priority helper marks script-requested
    entries, and the rally offset is not carried. The legality queries
    accept a null builder: relationship neutral, no enemy or clear-path
    rejection, while immobile and disabled objects still block;
    `calcClosestConstructionZoneLocation` uses that for its wiggle and
    keeps the original `valid`-starts-false quirk, zeroing an initially
    legal site. `onStructureUndone`'s score-keeper call is not ported. A
    campaign `newMap` puts each factory it finds at the head of the build
    list with no rebuilds (its loop over the entries then starts from the
    list's old head, so these are skipped), takes the base's center and
    radius, gives each entry that is not initially built one more rebuild,
    and builds the initially built ones now: `buildObjectNow`, with
    what would be cleared from the site (`iteratePotentialCollisions`) and a
    neutral or allied unit that would be moved each an error; a structure's
    pathfinder footprint is added, removed (now ported, clearing impassable
    cells within two cells) and added again, while a unit is registered at
    its own position. Then the entry's name, health and unsellable flag are
    set as map properties, the status cleared, the upgrades updated, the
    entry's script run as the made object, and `checkForSupplyCenter` run,
    whose desired gatherers come from `AIData` at
    the global difficulty (normal; choosing another is not ported). Its
    rally point stays: the original's `gotOffset;` never takes effect.
    `update` runs `doBaseBuilding`: the timer falls to ready on frame 1, when
    `processBaseBuilding` walks the list. `findDozer` finds the closest
    idle dozer, skipping one with a build task, and falls back to one with
    a repair task; none means `queueDozer`, whose factory search
    (`findFactory`, `isPossibleToMakeUnit`, `Player::canBuild` with
    prerequisites and `canBuildMoreOfType`) and queueing are ported. A
    dozer places and builds its structure. No work order is kept. The entry's
    script runs as the built object; unit building follows the player's
    switch, off for a campaign AI and on for a skirmish one, and scripts can
    turn it on or off. A skirmish player's `processBaseBuilding` is
    `ai::skirmish_build::process_skirmish_base_building`: it keeps the map
    entries in order. A lost or captured object clears its ID and waits
    `RebuildDelayTimeSeconds * 30`, except that a lost building adopting its
    GLA rebuild hole keeps the hole's ID; an unfinished structure owned by
    the player whose builder is missing, captured or unmanned clears the
    builder, queues a dozer and resumes construction. Selection is
    `ai::dozer::choose_skirmish_build_entry`: the first safe priority entry
    wins regardless of `AutomaticallyBuild` or rebuilds; otherwise an
    automatic entry needs a dozer that can make it and a positive or
    unlimited rebuild count. The first non-cash `FS_POWER` entry is forced
    while the player is under-powered or the entry is automatic, unless it
    is equivalent to the chosen plan or a power plant is already under
    construction. It is remembered before the ordinary rebuild and dozer
    gates, so one with no rebuilds left can still be forced. An automatic
    entry with no dozer queues one while the player is under-powered. One
    building starts per pass; success decrements a positive rebuild count,
    clears ready-to-build and restarts the structure timer from
    `StructureSeconds * 30` with the poor or wealthy rate. `buildSpecificAIBuilding` marks the first matching,
    unbuilt, non-priority entry as a priority build and clears the build
    delay; a campaign AI does nothing. Debug messages and
    `m_frameLastBuildingBuilt` (read only by the unbuilt
    instant-construction branch) are not modelled.

    Skirmish base defenses are ported. `SKIRMISH_BUILD_BASE_DEFENSE_FRONT`
    and `_FLANK` resolve the player side's `BaseDefenseStructure1` from
    `AIData` `SideInfo`; the explicit structure actions use their named
    template. A campaign AI, a missing side or defense template, or an
    unknown template does nothing. A legal site adds one priority build
    entry on the circle of `baseRadius +
    SkirmishBaseDefenseExtraDistance`: fronts start at the first-nearest
    `Center<mpStartIndex+1>` waypoint and alternate the two front angles;
    flanks alternate `Backdoor<n>`/`Flank<n>` and return when the path is
    absent. A missing front path falls back to the enemy
    structure-bounds center (`currentEnemy`, else the first human; none
    gives zero bounds). Entries use the template's bounding-circle radius
    and `PlacementViewAngle`; the angle loop stops once the angle exceeds
    60 degrees, and the counter advances even when the site is blocked.
    The client's bib feedback is not modelled.

    `AI_PLAYER_BUILD_SUPPLY_CENTER` and `AI_PLAYER_BUILD_TYPE_NEAREST_TEAM`
    run `AIPlayer::buildBySupplies` and `buildSpecificBuildingNearestTeam`.
    `buildBySupplies` finds a friendly supply warehouse with enough boxes
    and no supply center near it, applying the 60/40 enemy-distance test
    only for a skirmish computer, and halves the requested cash down to
    100. A non-cash generator replaces the warehouse with the remembered
    `cur_warehouse_id`, offsets from it toward the script current player's
    enemy (its current enemy, else the first human) using the warehouse's
    bounding-circle radius; a cash generator offsets toward the base by
    three pathfind cells. When the initial `NO_OBJECT_OVERLAP` check fails,
    both actions run the square wiggle out to `2 * SUPPLY_CENTER_CLOSE_DIST`
    in two-pathfind-cell steps with `CLEAR_PATH | TERRAIN_RESTRICTIONS |
    NO_OBJECT_OVERLAP` and a null builder, then add a priority entry with one
    rebuild at zero Z. `buildBySupplies` adds its offset position even when
    no wiggle probe is legal; `buildSpecificBuildingNearestTeam` adds only a
    wiggle result, so an initially legal team position adds nothing, and its
    inner loops do not stop on their second probe as `buildBySupplies` does.
    The team position is its first (newest) member. A missing template,
    warehouse or team is a no-op. Client bib removal and debug logging are
    not modelled;
    a non-cash generator with no script current player or enemy keeps the
    centre at the origin instead of dereferencing null.
    Not ported: the partition's other queries, the single player rank
    points at the end of `startNewGame`, and every other part of the frame
    above.

The opt-in `crates/logic/tests/skirmish_headless_gate.rs` gate loads a real
stock skirmish map (default `Tournament Desert`; `IRON_DUNES_MAP`), runs the
skirmish start order with the supplied human and AI factions (default
`FactionAmerica`; `IRON_DUNES_HUMAN_FACTION`, `IRON_DUNES_AI_FACTION` and
`IRON_DUNES_AI_FACTIONS`, a comma list of up to seven factions giving one
mutually hostile computer slot per entry after the human slot), and advances
`IRON_DUNES_FRAMES` frames (default 900) without an unsupported stop. These
are headless port observations, not a retail trace comparison. At 12,000 frames the default America run reports `_LAUNCH_ATTACK1` at 5457, first AI attack at 9165, the human command center destroyed at 9651 and end frame 9650; Golden Oasis at 36,000 frames ends at 8052. The gate asserts no stop, frame
progress, starting buildings and dozer, build-list growth, an
`AISkirmishPlayer` for every occupied computer slot and the per-map civilian
types; from 30,000 frames it also asserts the AI's attack, the human command center's destruction and victory. The full gate refuses a map or slot that places no
starting building. `crates/logic/tests/ai_skirmish/skirmish_gate_maps.rs` runs the
setup-only path for `Tournament Desert`, `Eastern Everglades`, `Mountain Guns`,
`Rocky Rampage` and `Hovercraft`. `reference/` has no `VictoryConditions.cpp`,
so the exact `UPDATE` body is not line-verified.

`Thing::setPosition` and `setOrientation` align an object that sticks to the terrain's slope (`alignOnTerrain`, `makeAlignToNormalMatrix`): the normal is `getHeightMapHeight`'s, smoothed across the cell, or a bridge's plane on a bridge layer under the point, which also raises it a little. `setOrientation` keeps the cached position even where the alignment moved the transform's height. A Chinook's exit path passes through `ChinookAIUpdate::aiDoCommand` to the supply truck's.

Flying units' quick paths are ported with the jogs around tall buildings (`getAircraftPath`), the flight distance and hover movement; a winged aircraft's destination moves off the tall buildings its circling would clip (`circleClipsTallBuilding`), which does not read the ignored building. A Chinook in `MOVE_TO_COMBAT_DROP` or `DO_COMBAT_DROP` tells the path not to path around its goal object (`getBuildingToNotPathAround`), and `segmentIntersectsTallBuilding` skips that building's cells, but the combat-drop command requests its first path before entering `ChinookMoveToBuilding`, so that path still jogs.

Computer players short of a dozer queue one in a factory on their build list (`queueDozer`, `startTraining`, `ProductionUpdate::queueCreateUnit`), paying for it, and the factory counts its frames. A build or dozer-construct button queueing a unit follows the same `queueCreateUnit`: `requestUniqueUnitID` is taken before `queueCreateUnit`'s checks, so a refused press still consumes a production id. The queue, multiple-factory timing and parking gate are ported: a parking place reserves a space for a unit that uses one, a flight deck its one door, and each refuses a queue for such a unit while it has no free space or before its info is built. At the head of the queue, a unit the player is no longer allowed to build (`Player::allowedToBuild`: `can_build_base` for a structure, `can_build_units` for anything else) is cancelled and refunded unless it is a dozer; `cancelUnitCreate` refunds one template's current cost for the whole entry, releases a parking place's reserved space (a flight deck's unreserve is a no-op), removes the entry and lets no later entry advance that frame. That check is not `Player::canBuild`, so buildable overrides and status, prerequisites and limits stay at queue time; upgrade entries hold `PRODUCTIONID_INVALID` and are never matched. The factory exits are ported, including a parking place's: a queued unit reserves a parking space's door (a helipad unit is left `DOOR_NONE_AVAILABLE` at queue time and becomes `DOOR_NONE_NEEDED` at completion), and at completion the unit leaves by its reserved space or, with none free, waits and retries. Door animation waits for the door to be waiting open before the unit appears, while `DOOR_NONE_NEEDED` bypasses it; a jet appears on its hangar's internal bone and follows the exit production path to its parking space, and a helipad unit appears on `HeliPark01` (or the airfield's transform without it) and moves to its parking space. The generic `behavior_exit` query also answers a parking place, so a spawner or another non-production exit reserves and uses its space. A factory's current energy supply scales its build time each frame, as `calcTimeToBuild` does, so a brownout delays completion.

`GameLogic::destroyObject` and `processDestroyList` are ported: a removed object's slot stays behind without an ID or modules, as other objects hold indices. Destroying an object runs its ported `onDelete` work — an AI stops with its path gone, a container destroys its riders, an executed `CostModifierUpgrade` gives its `(EffectKindOf, Percentage)` production-cost change back to its controlling player and clears `executed`, a dozer or worker cancels its queued task, and a jet gives up its airfield's or flight deck's place and any runway it held — while an upgraded `PowerPlantUpgrade`, `PropagandaCenterBehavior`, `PrisonBehavior`, `NeutronMissileUpdate` and `POWTruckAIUpdate` still stop by name; an unupgraded `PowerPlantUpgrade` and `BattlePlanUpdate` have nothing to take back. Money crates pay and vanish, computer players clear their sites of trees and the like, and the original's function `static` in `getUpgradedSupplyBoost` is kept: the first upgrade looked up is used for every later one.

`moveObjectsForConstruction` sends allied and neutral units to a random place around a computer player's site with `aiMoveToPositionEvenIfSleeping`.

Wheeled movement and turning around a locomotor's pivot are ported. Treads read an uninitialized relative angle when the goal is within a tenth of the pivot; no angle is taken there.

The water grid is the client's mesh, which `TerrainLogic` asks for heights. It rests flat at its settings' height; `enableWaterGrid` finds those by the map's name, and a map no group names has no grid. `WaterRenderObjClass::update` is called once per client frame (`reference/ea-W3DTerrainVisual.cpp:355-366`), but its vertex animation runs only when the logic frame has changed (`reference/ea-W3DWater.cpp:1215-1221,1239-1245`), so the port simulates the same vertex heights in the logic once per `update_objects`. `WaveGuideUpdate` is ported: a wave guide disables itself on its first update, then, once a script re-enables it after `WaveDelay`, follows the `WaveGuide1` waypoint path from its first node (refusing a node with more than one link, or a path with no next node), computes up to 64 front points from `YSize`, `LinearWaveSpacing` and `WaveBendMagnitude` (the `Int` y step truncating as the original does), and each frame transforms them to the ground and applies the retail absolute-point dot product to set `WET`, topple and `WATER`/`FLOODED`-damage each object once, replacing a struck `KINDOF_BRIDGE` object with `WaterWaveBridge` and deleting the terrain bridge (`reference/ea-WaveGuideUpdate.cpp:117-143,156-243,248-309,313-347,353-370,550-755,758-869`). It destroys itself within 100 of the path's end. A struck bridge whose map has no `WaterWaveBridge` template stops by name; stock always defines it. Its front points also `addVelocity` to the grid: the logic-side grid keeps each vertex's height, velocity, preferred height and `IN_MOTION` bit, damping velocity by `0.93`, pushing it toward the preferred height by `3*Gravity`, and resting it when both are within one (`reference/ea-W3DWater.cpp:1217-1318,2476-2543`), so `isUnderwater` and `getWaterGridHeight` see the raised mesh water (`reference/ea-TerrainLogic.cpp:2143-2183,2222`). The mesh rendering, spray, shore, hit and bridge particles, looping and splash sounds, the drawable's `FLOODED` condition and shadow change, `m_disableRiver` and the radar refresh are the client's.

Landmark bridges now make their four towers and take a pathfinding layer, wall pieces fill the walls' layer, and objects placed on the map take the layer nearest their height; every stock map's zones are now known. Removing a wall piece clears its cells and drops whoever stood on it with falling damage.

Gates narrow only with a drawable, which the stock ones have; a pilot entering a vehicle is not ported. An empty container's stealth check reads past its list in the original, taken as nothing.

Weapons fired without a target deal their radius damage at once, through the bodies' damage; a module's weapon that names a projectile launches it through the same `fireWeaponTemplate` path, from the module weapon's barrel and keeping that weapon's projectile stream, and a projectile without a `ProjectileUpdateInterface` is put at its destination. A weapon with `RadiusDamageAngle` below PI damages only victims within that angle of its source transform's X axis, the primary victim included; the primary victim still bypasses the affects mask, and a directional weapon with no live source damages no one. The direction vectors are normalized with the retail `WWMath::Inv_Sqrt`, leaving a zero vector zero, and a coincident victim has dot product zero, so only a cone at least a quarter turn wide admits it. The no-radius `WEAPON_KILLS_SELF` early path is unchanged. A weapon with a `ScatterTarget` table fires each shot at a random unused entry scaled by `ScatterTargetScalar`, with the point's z on the ground and no victim object; the entry is consumed by replacing it with the last and popping, and the whole table is rebuilt when the clip reloads or auto-reloads. `load_ammo_now` leaves a full clip's reload delay and pattern alone unless the source shares its reload time.

A computer player's dozer places its structure where the build list says or wiggled out from there, paying for it and flattening the ground; an ordinary structure is then taken by the dozer to the dock and built. A line-build structure (`KINDOF_LINEBUILD`) takes `BuildAssistant::buildObjectNow`'s instant branch instead: one object at the entry's point, the dozer its producer, placed on the ground and on the pathfinder map, its create modules' `onBuildComplete` and partition-cell maintenance run, and the entry's object id and timestamp stored and marked under construction as `buildStructureWithDozer` does. The separate multi-object `buildObjectLineNow` is not used from the AI build path. A build-list entry whose template is a unit takes the same no-constructor instant branch: it is made on the player's default team with no under-construction status, its producer is the constructor when one is given, it is placed on the ground and oriented, its position is registered on the pathfinder map, its create modules' `onBuildComplete` and partition-cell maintenance run, and `buildStructureNow` stores its object ID and timestamp, clears any construction status, updates its upgrades, runs the entry's attached script as that object, and calls `checkForSupplyCenter` (a no-op for a unit). `onUnitCreated`'s score and creation notification, and the created voice, remain unported.

`BuildAssistant`'s sell list is ported on the object list. `sellObject`
ignores non-structures and duplicate IDs, sets construction to 99.9%,
marks `SOLD | UNSELECTABLE`, cancels and refunds production, runs the
contain module's `onSelling` (a garrison empties at once; a tunnel ejects
only when it is the last and then unregisters; other containers order
passengers out), idles the AI, kills the first parking interface's parked
units including a flight deck's grounded jets, and destroys the
structure's mines. After 45 frames construction falls by 100/90 per frame;
at -50 the owner receives `RefundValue` or `calcCostToBuild *
SellPercentage` through the original truncating `REAL_TO_UNSIGNEDINT`
without adding to `money_earned`, production is cancelled again and the
object destroyed. An object destroyed during the sale leaves the list
without a refund. When a capture changes ownership to a skirmish AI player
and the captured object is a faction structure, `Object::onCapture` calls
the same `sellObject`; `KINDOFMASK_FS` has the fourteen faction kinds and
excludes `FS_POWER`, so a pure captured power plant does not sell (one also
carrying another faction kind does), while human captures, skirmish captures
of non-faction or non-structure objects start no sale. `addObjectCaptured`
score accounting is not modelled. `Player::sellEverythingUnderTheSun` walks
the player's team prototypes, instances and members in `iterateObjects`
order, selling every faction structure, command center and `FS_POWER`
structure; the
`PLAYER_SELL_EVERYTHING` script action calls it, and a `SELL` command
button calls the same `sellObject`, so a structure starts selling and a
non-structure is left alone. A host must copy `GlobalData::SellPercentage`
into `ObjectList::sell_percentage`, which defaults to 1.0.

Dozers and workers obey moves from the AI; a move part of the way along a clear line takes a quick path.

An object's death runs its die modules. `DamDie` clears `DISABLED_DEFAULT` on every `KINDOF_WAVEGUIDE` object and leaves its other disabled types, and `TechBuildingBehavior` clears the captured model condition and puts the dead building on the neutral player's default team without a die-mux check. `DestroyDie` was the first ported; objects killed by weapons, by resting on the ground or by losing their mob die now reach the ported die modules. A neutron blast (`NeutronBlastBehavior::onDie`) takes the live objects of its map status within `BlastRadius` (center to center in 2D), except itself, aircraft and airborne targets when `AffectAirborne=No` and allies when `AffectAllies=No`: infantry die; every rider of every container is killed through `killAllContained` (an Overlord only through the contain on its first rider, and none when it is not redirecting; a transport's, heal pad's or `InternetHackContain`'s riders are erased and killed in place, without the exit path's re-registration or positioning, while a garrison's and tunnel's riders take those containers' own removal path and a cave's riders stay, because `CaveContain` keeps them on the cave tracker rather than the base list `killAllContained` walks); and each non-drone vehicle is left `DISABLED_UNMANNED`, idle and on the neutral player's default team, while a `CLIFF_JUMPER` bike is killed whole. `FlightDeckBehavior::onDie` kills each live jet in one of its spaces unless it is above the terrain and not taking off or landing. `HijackerUpdate` and `EMPUpdate` never implemented `DieModuleInterface`, and `NeutronMissileUpdate::onDie` clears only a client decal, so their deaths run their other die modules. After the die modules, the spawner notification and partition maintenance, a member's death runs its team prototype's `teamOnUnitDestroyedScript` as that team, with the prototype's controlling player current (`Team::notifyTeamOfObjectDeath` → `ScriptEngine::runScript`), before the rebuild-hole restart. An empty or `<none>` name, a missing or non-subroutine script, or no loaded script engine is a no-op. A plain `OpenContain` and a `MobNexusContain` run `OpenContain::onDie` when their die mux applies: `DamagePercentToUnits` deals each rider `maxHealth * percent` as unresistable damage with the `BurnedDeathToUnits` death type (a full share also kills a rider it leaves alive), the base `killRidersWhoAreNotFreeToExit` is empty, and `removeAllContained` puts each surviving rider back in the world at the container's position and layer with `Object::onRemovedFrom`; a nexus's `onRemoving` also clears `DISABLED_HELD`, applies its `ExitBone`, orientation and container-velocity options, scatters nearby as configured and lets a rider above the terrain fall. Their contain list, slot accounting and `LOADED` condition are not modelled, so riders are read from `contained_by` in entry-frame order; destroying or deleting such a container with riders still inside when the die mux does not apply stops by name until `contain::remove_from_contain` can remove them.

`BunkerBusterBehavior::onDie` checks its `UpgradeRequired` against the buster's controlling player's completed upgrades and busts the AI's current victim (the original records `m_victimID` in `update`; the port reads the AI's current victim at death): a `GarrisonContain` or `TunnelContain` removes each rider and gives it `OccupantDamageWeaponTemplate`'s damage and death types at 100, or runs `killAllContained` when no occupant weapon is named; a cave's riders stay, because `CaveContain` keeps them on the cave tracker, not the base list those methods walk. `ShockwaveWeaponTemplate` fires at the victim's position, or the buster's with no victim, even when the victim has no bustable contain. `DetonationFX`, `CrashThroughBunkerFX` at its frequency and the seismic simulation are the client's; the update arm keeps the module awake every frame.

`StructureToppleUpdate`'s die side checks its die mux, marks an existing AI dead, draws the topple delay from the logic stream, aims away from the attacker with a random `-PI/8` to `PI/8` spread (or a full random angle with no attacker), applies a scripted named-object topple direction when the engine has one, puts the delay-burst point at 90 percent of the average major and minor radius on the ground and runs the INITIAL phase's OCLs, then enters `WaitingForToppleStart`; the burst point uses the pre-script angle, a second death after the module has started is a no-op, and an OCL count above a nonempty phase's list is rejected as invalid data rather than reproducing the original's endless loop. Its falling update waits for the drawn topple frame, runs the DELAY phase's OCLs on each burst interval (the interval uses `MinToppleBurstDelay` as the deterministic stand-in for the client random stream), then accelerates by `0.02 * sin(angle) * (1 - structural integrity)` while multiplying the integrity by `StructuralDecay` and clamping it at zero. Once `PI/2 - accumulatedAngle` is at most `PI/6` it fires `CrushingWeaponName` without a target at 25-unit spacing across each damage line and runs that line's FINAL phase OCLs, then clamps the accumulated angle to `PI/2`, applies a final crushing pass and the FINAL phase once more, stops the BoneFX timers, stands the rubble upright at its current z rotation and turns it about z to the topple direction, and sleeps forever on that same update. The model conditions, body particle systems, FX lists, particle systems, deselection and client random stream are not modelled. `UpgradeDie` removes its producer's named object upgrade when its die mux applies: it looks up the producer and the `UpgradeToRemove` name, and a missing producer, unknown name or producer without the upgrade is a no-op. Removing the upgrade clears the producer's completed bit and resets each triggered upgrade module's mux without undoing the upgrade's effects.

Point defense lasers fire at their targets with the temporary weapon's range checks, and their lasers' damage lands at once; self-healers wake when hurt; PoisonedBehavior takes its dose again until the poison runs out or healing cures it.

A unit off the map going off it takes a straight path, as it cannot search.

SlowDeathBehavior picks among its applicable deaths by overkill, sinks or flings the object, runs a random one of each phase's OCLs and weapons and destroys it; the level of detail's slow death scale is taken as 1, and the FX lists are the client's. The helicopter's, battle bus's, jet's and neutron missile's variants are ported. `PercentDamageToPassengers` reaches every ported container's list: a transport's, Internet Center's, bike's, helix's or overlord's own (an activated overlord's first rider's list instead when that rider has a contain), a garrison's, a plain `OpenContain`'s or `MobNexusContain`'s `contained_by` riders in entry order, a heal pad's, a parachute's rider, or a tunnel's or cave's shared tracker. The neutron missile's is the base one, then counts from its first update frame: each enabled blast ring topples objects in its outer radius away from the missile and deals its maximum damage inside the inner radius or a linear falloff clamped to its minimum (the original's push force is commented out), and marks objects in the radius burned at its scorch delay; disabled rings are skipped. The ground FX, scorch mark, tree-shadow change and other client effects are omitted.

Mines follow their health with detonations, drain once their creator dies, expire immunities and run their detonation creation lists; missile launchers open and close their doors by their power's timer, waiting `DoorWaitOpenTime` after a matching power before closing over `DoorCloseTime` or half the time to the next ready frame, whichever is sooner; FireWeaponWhenDeadBehavior fires its weapon. Units clearing mines do not set them off: they take or refresh immunity and, with a free slot, wake the mine.

FireWeaponWhenDamagedBehavior's reaction and continuous weapons fire by the body's damage state; a hijacker converts the object its AI is entering or attacking, or any valid target when it has no AI.

FlammableUpdate lights, hurts and burns its object, and starts its fire spreading; `FireSpreadUpdate` then creates its embers, picks the closest object by center within `SpreadTryRange` whose first `FlammableUpdate` would ignite, tries to ignite it, and sleeps a random `MinSpreadDelay`-to-`MaxSpreadDelay` (at least one frame). Client embers and persistence are not modelled.

Every behavior module carrying `DamageModuleInterface` walks the body's `onDamage`, `onHealing` and `onBodyDamageStateChange` in module order. The stock callbacks that do nothing are skipped, among them `OpenContain`'s and its subclasses' damage and healing callbacks (and the state callback wherever the subclass does not override it), `GarrisonContain`'s and `OverchargeBehavior`'s damage and healing callbacks, `BoneFXDamage`'s and `TransitionDamageFX`'s damage and healing callbacks, `FlammableUpdate`'s, `SpawnBehavior`'s and `OverchargeBehavior`'s state callback, and `BridgeTowerBehavior`'s state callback. All 26 stock modules registered with `DamageModuleInterface` are classified for `onDamage`, `onHealing` and `onBodyDamageStateChange`: seven have non-empty state callbacks (`BoneFXDamage`, `TransitionDamageFX`, `BridgeBehavior`, `SupplyWarehouseCripplingBehavior`, `GarrisonContain`, `OverlordContain` and `HelixContain`) and four have non-empty healing callbacks (`BridgeBehavior`, `BridgeTowerBehavior`, `MinefieldBehavior` and `PoisonedBehavior`); the rest are empty, and a module outside the stock registry still stops by name. `HelixContain`'s state callback passes any new state short of rubble to the portable structure it carries (`setDamageState`); an empty Helix has nothing to pass on. `TransitionDamageFX`'s OCL slots are aimed at the source of the state-changing `DamageInfo`, as the original does, even when the body's retained last-damage info keeps an earlier source because a later hit came from something other than a vehicle, infantry or faction structure; a source that no longer exists skips the OCL, where the original would dereference it (`reference/ea-TransitionDamageFX.cpp:310-426`). Slow-death rolling considers the five registered slow-death classes, so its `beginSlowDeath` guard is unreachable from stock data (`reference/ea-SlowDeathBehavior.cpp:480-526`).

Physics applies friction, bounces with a bounce force using `getMass()` —
the object's own physics mass plus every contained item with physics,
recursively, for every contain kind — and deals falling damage on a steep
landing; a parachute that lands releases its rider (above), one jammed
against something immobile is moved a tenth of its bounding radius out of
it with its 2D velocity scrubbed, and a vehicle falling onto a structure
fires its crash weapon and is destroyed. `IS_IN_FREEFALL` disables the
object with `DISABLED_FREEFALL` while it is above the ground, and the
update clears it on landing
(`reference/ea-PhysicsUpdate.cpp:1097-1104,1340-1398`).

The spectre gunship's two modules are ported. A command center's `SpectreGunshipDeploymentUpdate` offers the power's intent to its deployment modules in INI order, gated by each module's `RequiredScience` (the Air Force tree lists the level 3, 2 and 1 modules, and the first passing science wins), makes the gunship template at the `CreateLocation` edge pushed out by the gunship orbit radius (retail never parses it, so the port uses zero), sets its producer, preferred-height position and `atan2` orientation, fires the gunship's own copy of the power, and marks both timers triggered; an old gunship is disowned, not destroyed (`reference/ea-SpectreGunshipDeploymentUpdate.cpp:130-142,145-259,267-284`, `reference/ea-SpecialPowerModule.cpp:430-451`). A gunship's `SpectreGunshipUpdate` inserts along the perigee/apogee declination arc at `OrbitInsertionSlope` (clamped 0.5–0.8) and sets the AI's satellite goal every frame; it clamps the overridable destination to `AttackAreaRadius - TargetingReticleRadius`; at `GunshipOrbitRadius` it releases its gattling, chooses the normal locomotor and sets the orbiting status with escape frame `now + OrbitTime`. While orbiting it scans every `HowitzerFiringRate` frames from the override within `TargetingReticleRadius` (and, for a non-human player, from the initial target within `AttackAreaRadius`) for the first live, unfogged, non-stealthed enemy it may attack that is more than three quarters of the orbit radius from the ship, giving the gattling `aiAttackObject` or `aiAttackPosition` with 9999 shots; once the gattling's strafe has counted past `HowitzerFollowLag` it fires the howitzer at the gattling target with two `GameLogicRandomValue(-RandomOffsetForHowitzer, RandomOffsetForHowitzer)` draws in x then y order. The gattling target advances by `StrafingIncrement` every frame it is firing (the aim point stays zero until the first modulo frame, as retail leaves it), and at the escape frame the ship heads `unitDirection3D * 99999` off the map, holds the gattling and cleans up when it leaves the bordered extent (`reference/ea-SpectreGunshipUpdate.cpp:135-156,173-186,189-283,286-318,323-350,360-709,713-733,737-757,766-832`). The decals, sounds, selection, door and afterburner drawables and smoke are the client's. Remaining differences: the strafe particle-system test treats a non-empty name as resolved because the logic crate has no particle-system store; `GunshipOrbitRadius` is retail-uninitialized and taken as zero; a locationless or waypoint use is an explicit stop naming the null `targetPos` the original dereferences; a module with no `SpecialPowerTemplate` (invalid data) returns false; a zero `HowitzerFiringRate` is an explicit stop where the original divides by zero; and neither module has save/CRC/xfer state.

A computer player's alert or aggressive unit (not a mob member) turns a move into an attack move (`AIAttackMoveToState`), whether that move is the current state or the 20-second temporary `AI_MOVE_TO` a busy unit follows: it looks for a mood target every frame, retries a move ending more than eight cells short after three seconds' sleep, and goes idle within eight cells of its path's goal, and after the sleep finds a new path. A temporary move gives way to the attack move with its adjusted goal; the temporary is cleared without ending the attack state's new move, so that move keeps its path, and the attack state updates the next frame while the old temporary's move would have continued (this frame once it has ended). This follows the community tree's `AIStateMachine::clear` rather than retail's retaining and re-issuing the temporary. An attack move the unit ignores (dead, asleep, intercepted or not mobile) leaves the temporary move in place, and a move out of the way is never converted. A jet's attack move is not ported. An assault transport's attack move runs the base `AIAttackMoveToState`, resetting its own state for a command from outside the AI; an attack-object order records its target, and a deploying shot uses the designated-target assault state above.

A slave spawned on a bridge leaves onto the spawner's layer, at that layer's height.

Allies move out of a unit's way (`moveAllies`, `moveAlliesAwayFromDestination`, and a vehicle's or deadlocked unit's collision): `getMoveAwayFromPath` searches for the nearest cell clear of the paths, from the start's quirked indexes for a unit between cells, and the unit follows it in the machine's temporary `AI_MOVE_OUT_OF_THE_WAY` state for at most ten seconds, whose `onExit` also loses a path just found when it replaces a temporary state already there. As in retail, clearing the machine leaves the temporary state alone. An assault transport takes the base move-away path. Not ported: a jet's rules, the other AI modules moving away, and moving away on a bridge's layer.

A computer player's hurt, idle infantry enters the closest heal pad it may (`canGetHealedAt`, `canEnterObject` on a `HealContain`, `AIEnterState`), which the search ignores as an obstacle. A pad that stops taking it sends it idle. Inside, `addToContain` puts it out of the world and `HealContain::update` gives it `maxHealth / framesForFullHeal` each frame; when its stay reaches `framesForFullHeal`, it is set to max health and sent out through `exitObjectViaDoor`, and `getContainCount` counts it. A pad with one exit path is supported; several exit paths are not ported. Defection ejects a pad's riders through `isKickOutOnCapture` (the base `OpenContain` answer), back in the world at the pad's position and layer; a plain `setTeam` capture leaves them inside. Not ported: a mob nexus's or parachute's ejection, and a unit with a crate's collide module.

The pathfinder's searches now cross bridge and wall layers: a search steps between a layer and the ground at the cells that connect them, the hierarchical search links a bridge's two ends and treats a goal on a bridge as reached in the bridge's zone, a path's nodes carry their layers (a step between layers marks the node above the ground, and optimizing keeps to three steps past a change of layer), following a path moves the unit onto the layer it heads for when it touches that bridge, and destinations are adjusted on the layer at the destination. `crates/logic/tests/structures_economy/bridge_layer_entry.rs` covers Winding River's four bridges both ways and from both starts, and releases and restores layer cell infos across destroy and repair.

`Pathfinder::find_broken_bridge_for_repair` resolves both ends' layers and clipped cells, compares their effective zones as terrain and again through the locomotor set, and returns none when they match. It then walks the layers from the ground up; a destroyed layer whose ground-connected entry cells reach both zones returns that bridge's object, or `INVALID_ID` when the layer has no bridge object, as retail returns true with an invalid id. `find_broken_bridge` delegates to it and keeps its object-only result, so a connecting destroyed layer with no bridge object reads as none there. `AISkirmishPlayer::check_bridges` is now called by `SKIRMISH_FOLLOW_APPROACH_PATH` with the team's first member and every waypoint from the chosen waypoint to the end of the terrain waypoint list, matching `Waypoint::getNext` (`reference/ea-ScriptActions.cpp:1728`, `reference/ea-TerrainLogic.h:106`); it walks those indexes, uses the unit's locomotor surfaces for the quick path check, and returns true when a broken bridge joins the points, as retail does, for a skirmish AI player. Before returning, a broken bridge's id goes to `AIPlayer::repairStructure`, whose queue (up to two, ignoring missing, pristine and duplicate ids) `updateBridgeRepair` drains once a second: it drops missing entries, takes the closest dozer or queues one when none is free, records the dozer's origin, retries `aiRepair` until the head is pristine and the dozer has no task, then shifts the queue and, when none is left, sends the dozer home to the base center or its origin. A dozer busy building causes a replacement to be queued, and the reserved repair dozer is excluded from `find_dozer`. `can_repair_object` still refuses `KINDOF_BRIDGE`/`BRIDGE_TOWER` (repair cut 12/12/02), so a stock bridge is queued and retried without a repair task; an invalid bridge id queues nothing and returns true.

Computer players buy the sciences of a skill set from frame 2 on (`doUpgradesAndSkills`): a skirmish player picks one of its side's sets at random, and others take the first. A science wakes the special powers of the player's objects that need it, ready at once (`Player::addScience`, `onSpecialPowerCreation`), and powers sharing a timer use the player's (`getOrStartSpecialPowerReadyFrame`). The module constructor has the new object's controlling player, so a shared power that starts paused calls `pauseCountdown(TRUE)`, whose `getPercentReady`/`isReady` starts the player's ready frame at the construction frame; its paused percent is 1.0 as in the original. A query with no controlling player at hand falls back to the module's own `paused_count`, `available_on_frame` and `paused_on_frame`. The player's science addition is noted for `PLAYER_ACQUIRED_SCIENCE` once scripts run.

A winged unit above the terrain with no goal circles the position it holds (`maintainCurrentPositionWings`), aiming across its circling radius at its least speed; `moveTowardsPositionWings` is `moveTowardsPositionOther`, since `CIRCLE_FOR_LANDING` is off.

Supply trucks and workers forced to want supplies gather and deliver: `SupplyTruckStateMachine` and `WorkerStateMachine`, the players' `ResourceGatheringManager` lists (filled by `SupplyWarehouseCreate` and `SupplyCenterCreate`), `DockUpdate`'s approach queue and bones, the whole `AIDockMachine`, and the warehouse's and center's actions (boxes, the worker shoes boost, money). A unit asking for a path within three frames of its last waits a second (`setQueueForPathTime`), a moving unit finds a new path when blocked or its goal moves (`computePath`), and a stopping unit on legs, wheels or treads has its velocity scrubbed. Not ported: a Chinook's dock, a human player's supply search through the shroud, and a dying or commanded unit leaving its dock.

An assault transport's passengers become its members, from any container's list, allowed to chase (wounded ones to be healed, later ones new); an attack with only new members, or none, idles it and its riders. `LifetimeUpdate` kills its object when its time is up. A stealthy container stays hidden while no rider attacks.

The mood target search (`getNextMoodTarget`) sets the next mood check at the unit's check rate, drawing the random offset on the first check after a reset, takes the mood's range, and looks for the closest enemy with `findClosestEnemy`: nothing if `Object::isAbleToAttack` says no, then the filters for live enemies on the same side of the map's edge and for the buildings a unit does not acquire. An enemy past those needs the attack filters (weapon ranges, line of sight, fog), which `findClosestEnemy` applies. A passive computer unit whose last damage was not healing returns that source directly (none if it is gone), with no range, fog or relationship filter. An acquire mask with `AAS_Idle_Not_While_Attacking` returns nothing while the AI's machine is in an attack state, nested ones included, before the stealth, timer and passive branches.

`findClosestEnemy` now has its filters: weapon range (a human's units), line of sight (`isClearLineOfSightTerrain` and `isViewBlockedByObstacle`, by Bresenham over the height map and the pathfinder's cells; the line runs on the victim's layer, a non-ground attacker sees past its first three cells, and a ground victim borrows the attacker's layer), `getAbleToAttackSpecificObject` with `getAbleToUseWeaponAgainstTarget` (the anti masks, the current weapon's range, the damage estimate through the armor), fog (a human's units), insignificant buildings and stealth. Finding a target no longer stops the map: the AI's idle enters attack and a turret aims. Attacking a `BRIDGE` object itself is still not ported.

`Object::isAbleToAttack` and `WeaponSet::getAbleToUseWeaponAgainstTarget` handle spawners: `canAnySlavesAttack` makes a spawner able to attack when any slave the spawner still lists is itself able to attack, while the weapon query asks each live slave's own `getAbleToUseWeaponAgainstTarget` without an `isAbleToAttack` gate and accepts only `ATTACKRESULT_POSSIBLE` from the first slave that reports possible or possible-after-moving. A stealthed, undetected `DISGUISER` is attackable only when its disguise player's default team is the attacker's enemy; a missing `StealthUpdate`, an undisguised state or an invalid player index leaves it attackable. `estimateWeaponTemplateDamage` values an occupied, garrisonable container at 1.0 for a `SURRENDER` or `AllowAttackGarrisonedBldgs` weapon unless `isImmuneToClearBuildingAttacks` is true (the `GarrisonContain` INI flag, default false; every other contain is immune), and otherwise falls through to the armor estimate. `Weapon::estimateWeaponDamage` rejects a live weapon-set slot whose effective `getStatus` is `OUT_OF_AMMO` when its `AutoReloadsClip` is not `YES`; the status is derived from the slot's pre-attack, reload and clip fields without changing its cached status. Each weapon-set slot is estimated from its own live weapon, so a duplicate template in another slot does not stand in for it. A module weapon with no matching weapon-set slot has no live weapon to check and keeps the template estimate. The mood target search's own building and stealth filters still use the plain controller and `Player::relations`: they do not read a garrison's apparent controller, omit scripted player-to-team overrides, and treat a transport's stealthed riders as hiding it.

A dozer's task machine now builds and repairs. `DozerActionPickActionPosState` to `DozerActionDoActionState` take it to its dock on the site; every frame a build adds percent and health, and finishing it clears its status, remakes its footprint, counts its power, tells the AI (`onStructureProduced`) and runs the create and upgrade modules. A repair heals `maxHealth * repairHealthPercentPerSecond / 30` a frame through the target's sole healing benefactor, finishing at full health or when the heal is refused; a worker uses the same machine at its own rate. The AI player resumes unfinished structures, rebuilds lost ones after their delay, and adopts a lost building's hole by matching the lost spawner ID, scanning newest-first and keeping the last match; a captured building skips hole matching, and no matching hole keeps the rebuild delay. If a finished structure is not a direct build-list match, `onStructureProduced` instead finds the first entry of an equivalent template whose live rebuild hole's reconstructed building ID matches, and replaces that entry's object ID; this fallback does not run the direct match's property, status or upgrade work. A rebuild hole now spawns its worker when its delay runs out: `WorkerObjectName` is resolved once, the worker is made on the hole's team at the hole's position, and the worker either starts a free reconstruction (`DozerAIUpdate::construct`/`WorkerAIUpdate::construct` with `isRebuild`, so it carries `UNDER_CONSTRUCTION | RECONSTRUCTING` and skips `Money::withdraw`) or resumes the existing one (`aiResumeConstruction`). Attackers transfer to the reconstruction before the hole is masked, the reconstruction's producer is the hole, the worker becomes `UNSELECTABLE`, masking only sets `MASKED` and deselects (it does not unregister the partition), and mines' sticky bombs retarget from the hole to the reconstruction. A lost worker waits again and resumes the same reconstruction; a lost reconstruction kills its worker, restarts the wait and builds a new one. Completion transfers the hole's name and destroys the hole and worker. When a `RECONSTRUCTING` building dies, `Object::onDie` now finds its producer hole, calls `startRebuildProcess` again (restarting the wait, clearing any tracked worker and unmasking the hole) and transfers attackers back to the hole; a producer missing from the list does nothing, and a producer without `RebuildHoleBehavior` still receives the attackers. Deleting a hole without a death destroys the worker it tracks when the hole leaves the list at the end of the frame (`RebuildHoleBehavior::~RebuildHoleBehavior`), after which the worker is processed in the same destroy-list pass. `Energy` keeps each player's production and consumption, browning out powered objects and the radar, and its shortage slows production, as in `calcTimeToBuild`. A power-plant sabotage stores its end frame: `hasSufficientPower` is false and the energy supply ratio is zero before that frame, while each adjustment and the expiry in `Player::update` run `onPowerBrownOutChange` before the powered-object pass: a brownout calls `disableRadar` and sufficient power calls `enableRadar`, which only set or clear `radarDisabled`. `PlayerList::update` runs that expiry for every player each frame. `hasRadar` requires `radarCount > 0` and is false under a brownout unless `disableProofRadarCount > 0`; a disable-proof radar is also in the normal count. Radar edge sounds and the client's radar state are not logical.

A jet with a space reserved on its carrier taxis, healing while idle there at the deck's rate (`getProducerLocation`, `setHealee`, the deck's heal frames). A jet whose airfield is gone searches for the closest allied built airfield or flight deck with a space (`findSuitableAirfield`), reserving a space at each candidate it allows as it goes, so one further off may keep a space it never uses; with none it goes back to where it first stood once its idle time is up (`JetOrHeliReturningToDeadAirfieldState`). A fixed-wing jet landing on a flight deck reserves its landing strip and follows the carrier's separate landing bones when `DECK_HEIGHT_OFFSET` is set; taking off it reserves its runway from the front row. A carrier's `transferRunwayReservationToNextInLineForTakeoff` is a no-op.

A mob member catches up with its nexus, on its panic or wander locomotors, or dies after its crisis time, wanders with it, and stops with it (`MobMemberSlavedUpdate::update`). Standing, when the nexus's last command came from the AI, it has spawned members and fewer than its `Squirrelliness` share (clamped to `[0, 1]`) of them self task, a member last ordered by anything but the AI takes its next mood target; one different from its victim starts a 999-shot AI attack and marks it self tasking, and the mark clears only when the member has no victim. The original's remembered master victim (`m_primaryVictim`) is not kept, so the member does not re-attack it when it has none. `AutoHealBehavior` now heals, itself, its player's objects or its allies in range, and `AIFollowPathState` goes on from each point of its path to the next.

A train brakes to a stop at a station, a wall on the pathfinder while it waits, tells every car's riders to leave through their AI (not instantly) down the trailer chain (`disembark`, `CMD_FROM_AI`), and leaves again; it clears its own `disembark` flag only after the whole chain has been ordered, and a riderless train does nothing (`makeAWallOutOfThisTrain`). Every car with a contain asks its riders with an AI to leave, whatever the container kind; a contain whose rider accessor is not written leaves its occupants in place rather than stopping the frame. A winged aircraft's destination moves off the tall buildings its circling would clip (`circleClipsTallBuilding`). These two are checked by running the stock maps; the train's disembark and end of line also have `crates/logic/tests/contain/train_disembark.rs` and `crates/logic/tests/contain/railroad_end_and_disembark.rs`.

A unit idling acts on the mood target it finds: `AIAttackState` keeps `WeaponSet`'s best weapon each frame, and `AttackStateMachine` aims and fires it (`AIAttackAimAtTargetState`, `AIAttackFireWeaponState`, `privateFireWeapon` with the clip's delay and reload, a pre-attack delay). `addTargeter` (a jet's attackers missing after it has attacked) is not kept. The object's `FiringTracker` helper is ported (`crates/logic/src/firing_tracker.rs`; `reference/ea-FiringTracker.cpp:52-348`): `shotFired` counts consecutive shots at one victim, a target switch inside the coast continuing the count; raises `CONTINUOUS_FIRE_MEAN` past `ContinuousFireOne` and `CONTINUOUS_FIRE_FAST` past `ContinuousFireTwo` as exclusive conditions; clears both after `ContinuousFireCoast` plus one final second; marks a `FAERIE_FIRE` victim with `TARGET_FAERIE_FIRE`; and reloads all ammo after `AutoReloadWhenIdle`. It lives on `WeaponSet`, sleeps through `calcTimeToSleep` and wakes its helper module, and a temporary collision weapon set copies it back after the swap. Its save/load transfer is not modelled; retail hashes that module state only in save/load, while the logic CRC hashes the resulting weapon-bonus bits.

A weapon-bonus condition change (`Object::setWeaponBonusCondition`/`clearWeaponBonusCondition`, `reference/ea-Object.cpp:4674-4697`) rescans the weapon set only when the bit actually changed. Each occupied slot's `Weapon::onWeaponBonusChange` (`reference/ea-Weapon.cpp:1959-1998`) recomputes that weapon's own bonus, gives a reloading clip `floor(clipReloadTime / RATE_OF_FIRE)`, gives a between-shots weapon `floor(GameLogicRandomValue(minDelay, maxDelay) / RATE_OF_FIRE)` (no draw when the two are equal), restarts both clocks at the current frame, and with `ShareWeaponReloadTime` copies that slot's frame and `RELOADING_CLIP` status to every slot in slot order, so the last updated slot's frame wins (`reference/ea-WeaponSet.cpp:417-427`). Battle plans, veterancy, horde/nationalism/fanaticism, propaganda enthusiasm/subliminal, garrisoned/Helix riders, drone spotting, temporary weapon bonuses and `WeaponBonusUpgrade` route through this. `WeaponSet::releaseWeaponLock` (`reference/ea-WeaponSet.cpp:1090-1117`) clears a temporary lock only for a temporary release, any lock for a permanent one, and does nothing for `NotLocked`.

A weapon with a positive `ContinueAttackRange` whose shot destroyed or effectively killed its victim, or masked a mine, retargets: `getClosestObject` from the attack state's original victim position, not the current victim's, within that range and `FROM_CENTER_2D`, keeping what `getAbleToAttackSpecificObject(ATTACK_NEW_TARGET, …, getLastCommandSource())` allows, the cleared victim's controlling player and the firing object's off-map status. A hit becomes both machine goals and, on the next `AIAttackState::update`, the AI's current victim, while `m_originalVictimPos` stays put; no hit finishes the shot normally. A turret's fire state has no original-victim position (`TurretAI::getOriginalVictimPos` returns `NULL`), so it never retargets.

A weapon on a turret is the turret's to aim, as `TurretAI`'s aim and fire states: it turns and pitches to its victim, sweeping once it has fired, and fires when lined up and in range. An idle turret's mood target is its own attack of opportunity, which ends after one shot as the original's goal gives way to the AI's current victim. A computer's crusher with a turret chases what it can squish, which is not ported any further than chasing is. An unlinked turret whose current weapon is on it takes the attack machine's goal position through `setTurretTargetPosition`; linked turrets all take it. Its own aim turns, sweeps and pitches with the same arithmetic as at a victim, and its fire state shoots there: linked turrets fire every weapon slot through `Weapon::fireWeapon` without giving an undetected defector away, while an unlinked turret fires only its current weapon through `Object::fireCurrentWeapon`.

A unit out of range goes after its victim, as `AIAttackPursueTargetState` and `AIAttackApproachTargetState`: it pursues with a weapon on a turret a victim moving away, and otherwise takes `Pathfinder::findAttackPath`'s path to a place it can shoot from (a vehicle stopping short of what blocks the last cells). A player's unit stays put for what it picked out itself; a computer's leaves airborne aircraft alone unless it is in `AI_HUNT` (`AI_ATTACK_AREA` and `AI_ATTACK_SQUAD` are not hunts). Attacking a fixed position sets up the attack state's goal position and, for a contact weapon, paths to it (moving to a nearby pathable point within 100 if the point cannot be pathed); a player's point is clipped half a partition cell inside the map (an aircraft significantly above the terrain at least its current locomotor's preferred height), a continue-range weapon first tries a nearby object (below). A projectile's approach sets its current locomotor's precise height on entry and clears it on exit, in both the object and fixed-position forms. A turreted unit's current-weapon turret takes the position as the approach starts, as EA calls `setTurretTargetPosition` there. `find_attack_path_to_position` ports the victimless `Pathfinder::findAttackPath`: the position stands in for the victim in the goal, range and view checks, `getAttackDistance` adds neither bounding radius and the view is always checked. `compute_attack_path` now uses that search for a non-contact weapon with no victim: it range-checks the returned goal with the position form of `isGoalPosWithinAttackRange`, and a goal less than three pathfinding cells from the unit and out of range unstacks through `adjustDestination` and `findClosestPath`, then sets the goal layer, updates the goal and moves blocking allies. An airborne attacker not bound to the ground builds the position form of `Weapon::computeApproachTarget`: the straight two-node path runs nine tenths of the weapon's range from the position toward the attacker, backs off halfway between the ranges plus its bounding circle when inside `getMinimumAttackRange` (only above one pathfind cell), goes the way it is facing rather than turning back aloft, clips to the terrain extent, and unstacks an aircraft's destination through `adjustTargetDestination` against the unadjusted approach point; a straight path already ending within 0.25 of it is kept. Both approach forms use the rationalized minimum range, a quarter of a pathfind cell inside `MinimumAttackRange`, as `isTooClose` does, and `getAbleToAttackSpecificObject`'s player-source rule accepts only an enemy, a non-allied mine or a non-allied script-targetable object. The approach's and `compute_attack_path`'s position view check now ports the victimless `Pathfinder::isAttackViewBlockedByObstacle`: the same `AttackUsesLineOfSight` and `KINDOF_ATTACK_NEEDS_LINE_OF_SIGHT` gates, mobile eye-height terrain line (immobile attackers skip it) and obstacle walk as the victim form, from the unit's position to the machine's goal position, and only while `isDoingGroundMovement`; an in-range position whose view is blocked is not accepted as a firing position and the unit paths toward it rather than stopping the frame. The update dispatch drives the position aim and fire states: a mobile unit already in range that needs no line of sight aims and fires at the position with no victim; an approach success and a shot return to the position aim, and an in-range approach failure is recovered into that aim. In an enclosing garrison the position aim first takes the free fire point nearest the goal position when one is free, checks the weapon's range from there (a point below the minimum range releases the rider the same way) and keeps the rider there only when in range; a non-enclosing garrison and other containers use the weapon's own range. `chase::ai_attack_position` still starts a mobile position attack in the approach. When an approach failure leaves the goal position in range and in view, it enters the position aim and follows the sub-machine's transitions, so an in-range immobile position attack aims and fires instead of ending idle. An out-of-range or view-blocked one still ends idle. A mobile one can reach the aim, and the `FIRE_WEAPON` position button now installs such an attack. A victim lost after its attack path is queued no longer stops the frame: the pathfinder drops the attack path for an ordinary one, and the attack ends idle once the destroyed victim leaves the list. `compute_attack_path` with no victim object checks the view of the position it was asked to attack, as `AIUpdateInterface::computeAttackPath` calls `isAttackViewBlockedByObstacle(source, *source->getPosition(), NULL, *victimPos)` (`reference/community-AIUpdate.cpp:1851-1858`), not the machine's goal position: only the approach state's own check looks at `m_goalPosition` (`reference/community-AIStates.cpp:2751`). `doPathfind` takes the position form when the requested victim has died, and a hunting unit's machine may have a new goal by then (MD_ShellMap, a ranger's path to a combat bike queued at 25428 and run at 25488: the bike was in range and in view, so retail destroyed the path without stamping `m_pathTimestamp`, its move failed and the approach asked for a path at once).

An out-of-range mobile portable structure that can attack does not pursue or stop: `CHASE_TARGET` is a `ContinueState` that waits, returning to `AIM_AT_TARGET` only when the weapon is back in range, and a victim that leaves while `FIRE_WEAPON` is preparing cancels the pre-attack delay without a shot. A Helix's own portable structure is not an enclosing container, so its aim uses the weapon's normal range rather than a container fire point.

A unit whose weapon is not on a turret turns to its victim before firing: in place, as `setLocomotorGoalOrientation`, or heading for it if its locomotor has a least speed, as `setLocomotorGoalPositionExplicit`.

A stealth detector now marks stealthed units in its range, and those in a garrison, as detected for as long as its scan lasts, so they can be targeted again. A weapon with a limited target pitch now tests the victim's whole height against its pitch range, and a path that starts off the map is clipped to its edge.

Weapons now launch dumb projectiles from the bone of the barrel in use, following their Bezier path, with the launcher credited for the damage they deal on detonation. Slow shots deal their damage when they arrive, and scatter and infantry inaccuracy draw their random points. A projectile collision asks its detonation weapon's `shouldProjectileCollideWith`: its intended victim always collides, its launcher and the launcher's container never do, burned targets are skipped by flame and particle-beam weapons, a collision with an `FS_AIRFIELD` is waived when its intended victim holds a space there through a `ParkingPlaceBehavior` or `FlightDeckBehavior` (`hasReservedSpace`: false before the spaces are built and for `INVALID_ID`, and independent of `reservedForExit`), and otherwise the relationship, `STRUCTURE`, `SHRUBBERY`, `PROJECTILE`, wall and missile collide-mask bits decide; a position shot has no intended victim, so the waiver never applies. A projectile answers `projectileGetLauncherID` with the launcher it was fired by, `INVALID_ID` before it has one; the weapon code treats an id no longer in the list as no source, so a lost launcher leaves the damage without a source. A named `ProjectileObject` that the thing factory cannot resolve is treated as no projectile: the original only debug-asserts the lookup, so the shot takes the same immediate damage or laser path as an unset one. A projectile with no detonation weapon (a visible payload fired through the fire-only entry point) stops by name on an object collision; the original dereferences the null weapon template there. A `LeechRangeWeapon` template skips `fireWeaponTemplate`'s maximum-range check, and `privateFireWeapon` records `m_leechWeaponRangeActive` on the firing weapon; `preFireWeapon` records it when a pre-attack delay starts. A newly constructed or copied `Weapon` starts false. The AI attack state honours the flag: `outOfWeaponRangeObject` skips both its blocked-view and range checks while it is set, and `AIAttackState::onExit` clears it on every weapon slot through `Object::clearLeechRangeModeForAllWeapons` (`reference/ea-AIStates.cpp:1140-1150`, `:5714`). Battle-plan weapon bonuses applied to a newly created projectile are still not ported.

Hovering objects now brake to a stop as they hold position, and a crusher moving into an object not its ally kills it.

Missiles now launch, ignite, fly on thrust locomotors to their victims or places and lock on to them, detonating on what they hit, on bridges or when out of fuel. A unit can move to an object, the AI's moves on a busy unit last as a temporary state, dying leaves any state that can be cleared and a destroyed AI stops without exiting its state. Jamming is not ported; countermeasures launch flares and divert missiles, the newest flare first as retail's iterator does, and only a community bugfix would choose the nearest.

Weapons with a projectile stream now make the stream object and keep it told of their projectiles, breaking its line at a change of target; it goes when its owner and projectiles are gone.

Damage modules now hear of a new damage state: bone effects restart their timers for it, transition effects draw what they draw from the logic stream for their places, and an Overlord's rider takes on its state. A `GarrisonContain` that is not `KINDOF_GARRISONABLE_UNTIL_DESTROYED` orders its riders out through their AI without damaging them when really damaged (their later `GarrisonContain::exitObjectViaDoor` removes each rider through the garrison's own path, with no exit bones, door countdown, exit-path cycling or RNG draws on the default `EVAC_BURST_FROM_CENTER` path; an enclosing rider starts at the building's center on the ground). The transition effects' OCLs run as above; those of bridges and warehouses are not ported.

Object creation lists make their objects as retail does (their dispositions, forces, spin, health, veterancy and invulnerability, in the logic stream's order), from instant and slow deaths, weapons, mines, bones, damage transitions and OCL updates; physics now spins objects and rights them after a bounce. A `CreateObject` nugget's `InvulnerableTime` (milliseconds, parsed to frames) gives the made object the private `UNDETECTED_DEFECTOR` status and starts its `ObjectDefectionHelper` timer, without changing its team: its own relationship is neutral and everyone else's is allied until the absolute end frame, or until it fires or is effectively dead. A zero or absent time leaves no status or timer. The stock pilot-ejection lists use 2000 ms, 60 frames. A `PutInContainer` container is made before its payloads; a parachute takes the ones `isValidContainerFor` accepts through its own path, and any other contain module asks the shared `isValidContainerFor`/`addToContain` dispatch, leaving a full or invalid container empty in the world and its payload uncontained. A `SpreadFormation` asks `PartitionManager::findPositionAround` with `FPF_USE_HIGHEST_LAYER` from a drawn `MinDistanceAFormation`–`MinDistanceBFormation` out to `MaxDistanceFormation` and places each made object on the first clear spot it finds; the port keeps the creation point if the search finds no spot, where the original reads an uninitialized result. Payload deliveries and the map-edge creation are ported. A delivery's non-parachute put-in container is filled before the transport takes it, so a transport that would enclose a filled container now takes it, walking the container's list as `addOrRemoveObjFromWorld` does: enclosed riders are already out of the world, while non-enclosed ones leave it too (`reference/ea-OpenContain.cpp:223-281`). An `Attack` nugget with a secondary position temporarily locks the primary object's `WeaponSlot` (`PRIMARY` and one shot unless the block says otherwise) and has its AI attack that position with `NumberOfShots` shots from the AI command source; the stock GLA Scud Storm's list locks `PRIMARY` for nine shots, and its `DeliveryDecal`/`DeliveryDecalRadius` are the client's. With no secondary position or no AI module it does nothing. A continue-range weapon's position attack searches from the point with `IGNORING_STEALTH` set for the closest object `getAbleToAttackSpecificObject(ATTACK_NEW_TARGET, …, cmdSource)` allows on the same map status; a found object becomes an object attack with the order's shot limit, while no object falls through to the position attack with one shot. The stock Scud Storm is `IMMOBILE`; when its position is in range and in view, `ai_attack_position` enters the position aim after the failed approach, so it aims and fires the stock nine-shot clip through the pre-attack and clip-reload delays and releases the temporary lock. Out-of-range or view-blocked immobile positions still end idle; a continue-range position attack with no nearby target runs as the one-shot position attack above. A delivery's delayed start is `setDisabledUntil(DISABLED_DEFAULT, frame + GameLogicRandomValue(0, DelayDeliveryMax))`: the transport's disabled bit counts only while the drawn frame is ahead, and `checkDisabledStatus` clears it at that frame. A transport's `SpecialPowerCompletionDie` is ported: the first formation member records the primary as creator and later members record `INVALID_ID`, so only the first notes the completed power on death. A projectile's source notification is ported too: a firing object's die notes the completed power at once and any projectile die then records `INVALID_ID`, while without a source die the projectile's own die records the firing object as creator. On the ordinary OCL delivery path only the first payload of each payload entry and its put-in container record the primary as die creator, and only for the first formation member; every later payload or container records `INVALID_ID`, so only those first ones note the completed power on death. The no-target power's owner-delivery path gives the owner's and the first payload's and container's die the source as creator. A `CreateObject` nugget's `ContainInsideSourceObject` asks the source's contain dispatch and destroys an object it cannot contain, the source's hidden drawable hiding it being the client's. `DiesOnBadLand` checks the cell of the object's own layer, falling back to the ground where that layer has no cell, so a bridge materialization uses the bridge's cells; its water flooding stays ground-only. The `Floating` disposition finds the made object's `FloatUpdate` and leaves an already-enabled one as it is; enabling a data-disabled one still stops by name because the runtime flag has no module state, and no stock list reaches that case: every stock `Floating` nugget creates `GenericDebris`, which has no `FloatUpdate` (`reference/ea-ObjectCreationList.cpp:1236-1243,1317`).

A `LIKE_EXISTING` structure is placed with its source transform and then, as `doStuffToObj` does, has the terrain under its made footprint flattened, stands at the creation point's ground height, and is added to the pathfinder map after that flattening, before `ON_GROUND_ALIGNED` and `SEND_IT_OUT`. The stock GLA sneak attack tunnel-start list uses this branch.

A human player's truck now shuns what is shrouded, worked out from the cells each object covers. A fogged enemy building stays fogged once the player has seen it (`m_everSeenByPlayer`, forced off when every cell is shrouded or it is off the map), a neutral immobile object in fog stays fogged, an enemy mine in fog is shrouded even once seen, and an `ALWAYS_VISIBLE` object is clear; the path no longer stops with an unsupported error. A `MAP_SWITCH_BORDER` reset keeps each object's seen flags, though the port has no ghost/snapshot state, so retail's restore of a previous status (which marks a never-seen fogged ghost seen) is not reproduced.

A Chinook gathers supplies as a truck does when `ChinookAIUpdate::isAvailableForSupplying` allows it: its container exists, holds nobody, has nobody wanting to enter or leave it (the snapshot kept by its last update), and is not an Overlord- or Helix-style container; its Upgrade_AmericaSupplyLines boost applies. Its landing, evacuation and combat-drop states are described below.

A kill now brings skill points (with ranks, their purchase points and sciences), any bounty and experience as retail reckons them. A `GarrisonHitKillCount` projectile, dumb or missile, that hits an occupied, non-immune `GarrisonContain` kills its eligible riders in contained order, first to last and no more than the count, crediting the launcher for each, then leaves without detonating; an immune one detonates as usual. `DumbProjectileBehavior` and `MissileAIUpdate` share the same clearance helper, so their ordering and arithmetic stay identical; an overlord's redirected container is not handled. Damage of type `KILL_GARRISONED` kills `floor(amount)` living riders of an occupied, garrisonable, non-immune container in contained order, crediting the source, and the building itself takes no health damage (even when empty or immune). The clearance FX and the academy's cleared-building record are not modelled. Damage of type `KILL_PILOT` takes no health. A moving `RiderChangeContain` bike is destroyed with its rider; a stationary one exposes its stealth riders and is evacuated instantly (unless it is subdued), and its rider is then killed, scuttling it. Any other non-drone vehicle becomes `DISABLED_UNMANNED`, idle, on the neutral player's default team, with a trainable one's experience and level cleared and its first `AutoHealBehavior` undone; a carbomb weapon set self-destructs instead. `StatusDamageHelper` and `Object::setStatus`/`clearStatus`'s status-bit side effects (stealth partition maintenance and under-construction mine clearing) are ported: a hit would clear any different status, set its own and wake at `now + REAL_TO_INT_FLOOR(ConvertDurationFromMsecsToFrames(amount))`, with `REAL_TO_INT_CEIL` making an exact 200 ms hit last 7 frames, and only the helper's recorded status is cleared. `ActiveBody::attemptDamage` has no `STATUS` arm yet, so such a hit still stops by name, as do the client's deselection, sounds and academy record.

A move that finds no path now ends as retail's state machines end it. A unit reaching a waypoint goes on to a random next one, then idles at the end of the path; the waypoint noted for the scripts is not kept.

A crushed vehicle's ends now crush as retail's do, to death; CreateObjectDie runs its list and may hand its damage and attackers on; a dying factory refunds its queue; a unit that may not stealth while firing its weapons stays seen.

An object's `CreateCrateDie` leaves the crates it qualifies for near where it died; one with `OwnedByMaker = Yes` joins the dying object's controlling player's default team when it has one, and the killer's computer AI is not told of it because the port keeps no crate ID. A dead `TransportContain` hurts its riders, kills those who could not leave, and lets the rest scatter. Destroying a rider tells its container, and destroying a container destroys its riders.

A weapon with a `RequestAssistRange` asks the shooter's kind nearby for help: `AssistedTargetingUpdate` locks the helper's weapon temporarily and limits its attack to its assisting clip, with its feedback lasers. A temporary weapon lock holds the weapon choice until the clip reloads, and an attack ends once its shot limit is spent.

A train's caboose at the end of a line that does not loop is destroyed.

A bored dozer looks for a damaged structure of its player's within its bored range and starts a repair task, then for a mine to attack with a single shot (`CMD_FROM_DOZER`). The repair heals `maxHealth * repairHealthPercentPerSecond / 30` a frame through the target's sole healing benefactor and stops at full health or when the heal is refused. Retail 1.04's `ActionManager::canRepairObject` rejects `KINDOF_BRIDGE` and `KINDOF_BRIDGE_TOWER` outright (bridge repair was cut on 12/12/02), so a dozer given either is a no-op and `AIPlayer::updateBridgeRepair`'s repair order cannot revive a destroyed bridge, though the queue and retry pass are ported; a player's `AICMD_REPAIR` is not ported.

A factory finishing a unit reserves a door and opens it, makes the unit on its player's default team, and puts it out by a default, queue or supply center exit along the exit production path, with the construction complete condition for its time. A computer player's `onUnitProduced` restarts its base building for a produced dozer with a supply-truck AI that got a non-gatherer order (a GLA Worker, for example), or reserves that dozer for a queued bridge repair when one is waiting; any other dozer keeps the retail build's uninitialized `supplyTruck` as true, so neither happens.

A dying object's `EjectPilotDie` runs its air or ground list. A toppled object or its stump dies with `DEATH_TOPPLED`. A vehicle falling onto something immobile crashes, and whatever falls onto a building is destroyed. A stealthed supply center grants its dockers temporary stealth, and a combat bike forwards that grant to its first rider's stealth.

An airfield now keeps real parking places: its spaces and runways come from the art's bones, jets reserve them, the dead are purged, it heals those parked, and it kills those on the ground as it dies. A jet (`JetAIUpdate`) runs its whole machine: returning for landing, awaiting a runway, landing down the runway, taxiing to its space, turning to it, reloading, and, when told to do anything parked, taking off first with the command kept for after. Helicopters land straight down and take off once healed. Jets out of ammo return to reload, circle a dead airfield taking damage, and attack on their attack locomotors. A flight deck's space reservations, cleanup promotion, reassign-parking taxi path and parking give-up rule (`isAbleToGiveUpParkingSpace`) are ported: a missing or airborne jet gives its space up; an idle jet or one taxiing to parking keeps it; a busy jet whose pending command is to enter, or on a deck designated idle, has that pending command purged and keeps it; one reserved for takeoff on any runway keeps it; any other busy jet gives it up. Its runways also reserve takeoff and landing clearances: takeoff looks only at the front row of spaces, landing at every space, a carrier's transfer is a no-op, and a jet releases its runway when it leaves the takeoff or landing state or is deleted. Its parking place also exposes the production exit's door and position half: `reserveDoorForExit` builds its info, purges the dead, returns `DOOR_NONE_NEEDED` for a `PRODUCED_AT_HELIPAD` unit, and otherwise reserves the first empty, unreserved space and returns its door (or `DOOR_NONE_AVAILABLE`); `unreserveDoorForExit` frees the space with that door. `getExitPosition` and `getNaturalRallyPoint` return the `HeliPark01` bone in the world, or no point when the art lacks it, and ignore the rally offset. The production queue and a spawner's exit use these parking-place accessors: the queue reserves a space's door when a non-helipad unit is queued and again at completion if needed (`DOOR_NONE_NEEDED` for a helipad unit), and releases a held space on cancellation or removal. A jet leaving by its parking place appears on the hangar's internal bone (a helipad unit on `HeliPark01`, or the airfield's transform without it), is added to the pathfinder, and then follows the exit production path to its parking space (a helipad unit moves there). `JetAIUpdate::privateEnter`/`doLandingCommand` is ported: an airborne jet told to enter a live allied airfield reserves a parking place, releases an older one, makes the airfield its producer and enters `RETURNING_FOR_LANDING`; a helipad unit chooses a landing point around the airfield instead. A target with no parking place, such as a heal pad, leaves the jet where it is.

A unit moving to attack (`AIAttackMoveToState`) stops for what its mood finds, in its own attack machine, then finds its path anew and goes on, and one short of its goal sleeps and paths again.

An object whose deletion update's time is up is destroyed, not killed.

A train kills, hurts, lifts and flings what it runs over and kills faction buildings and demo traps in its way. A disarming shot destroys a mine or leaves a regenerating one empty and masked: the weapon set and a behavior module's weapon spend a round without firing, while a temporary weapon only disarms. Any other source's deploying shot fires normally; an assault transport's first calls `beginAssault` with its victim, which becomes the designated target, and then fires normally too. A slave's death queues its replacement, and a spawner's death frees its slaves and kills those that need it. A minefield laid on death is placed. An object closed to the AI's attacks is open to other commands.

An OCLUpdate may create at the map's nearest edge point. A module's weapon emptying its clip reloads, or runs out. A unit may stop following waypoints, entering or docking.

An object creation list's `DeliverPayload` makes its aircraft, with its payload in parachutes or not, on the retail formula: each flies its approach, opens and drops per the delay, makes its allowed new approaches and leaves the map, while a chute falls, opens, flies down to its override or a clear place, lets its rider go on landing, and kills what lands somewhere it cannot stand. A visible payload creates its numbered copies (`VisibleItemsDroppedPerInterval` each interval, up to `VisibleNumBones`) at the numbered drop bone or the owner's position, makes the owner their producer, gives them the controlling player's default team and the owner's orientation, optionally inherits the owner's velocity, and either fires `VisiblePayloadWeaponTemplate` through their projectile interface or takes `ExitPitchRate` and the move order; visible sub-objects and the strafe effect are the client's. A delivery in its dive below 5.0 vertical speed computes the retail strafe point, temporarily locks `StrafingWeaponSlot` and fires it there when that slot is set. A visible dumb projectile keeps the constructor's null detonation weapon, so it does no weapon damage on arrival; its collision with an object stops by name because there is no detonation weapon to ask for a collide mask. A visible neutron missile instead fires in place: `NeutronMissileUpdate::projectileFireAtObjectOrPosition` takes no launcher, so it keeps the constructor's `INVALID_ID` launcher and zero velocity, sets its target to the delivery target and its intermediate point `TargetFromDirectlyAbove` above it, and its first update destroys it for the missing launcher; the weapon template only chooses its exhaust, which is the client's. A payload's or put-in container's special power tracking is ported: only the first payload of each payload entry and its container, in the first formation member, get the primary as creator, and only they note the completed power. A delivered payload's first `SmartBombTargetHomingUpdate` stores the delivery order's move-to position as its target when it is dropped (`SetTargetPosition(*ai->getMoveToPos())`), refusing a zero target as the original does. Its frame update needs no AI: while the bomb is significantly above the terrain it moves its horizontal position a `1 - CourseCorrectionScalar` fraction (scalar clamped to 0..1) of the way to that target, keeping its height. A transport's `SpecialPowerCompletionDie` notes its power on death, from the primary object for the first formation member and from `INVALID_ID` (nothing) for the others. A delivered payload's first `GenerateMinefieldBehavior` takes the delivery order's move-to position as its target (`setMinefieldTarget(ai->getMoveToPos())`), so the stock ClusterMinesBomb lays its mines around the order's destination when it dies; a non-smart-border field now lays its border or footprint as above. A `FireWeapon` delivery fires the transport's current weapon at `target + DropOffset` and destroys the payload without ejecting it. A released rider of a skirmish AI hunts; another player's rider exits through its transport producer's spawn-rally door when it has one, and otherwise goes idle.

An aircraft's `CountermeasuresBehavior` launches its flares on the retail schedule, and a small missile marked to divert (decided on launch, on the module's evasion rate) goes for the newest flare; it reloads by its time, or as a jet taxis to its parking place. A propaganda tower's influence ends as it dies, a dozer or worker cancels its queued tasks as it goes, and a radar upgrade gives its radar back as it is destroyed. A parachute that strikes something immobile is jammed clear of it.

An object aligned on the terrain's slope gives its stored transform to whatever asks. A heal pad's death applies its die mux and its `DamagePercentageToUnits`/`IsBurnedDeathToUnits` share to its riders, then puts each one back in the world at the pad instead of destroying it with the building. Capturing a heal pad with `setTeam` leaves its riders inside; defecting it ejects them through `OpenContain`'s default `isKickOutOnCapture`, at the pad's position and layer, while a tunnel or cave keeps its riders.

The script engine's core runs when a game asks for it: each side's scripts and groups in order, their counters, timers, flags, enabling and calling, and the client's actions as nothing. Most conditions and actions are not ported, so the stock maps do not yet run with it.

`Player::update`'s team generic-script pass runs from `ai_team::do_team_building`, so only computer players run it for now; human and neutral teams' hooks wait for the frame/player owner, and the pass runs at the end of team building before `do_upgrades_and_skills`, not after the whole AI update as retail. For each of the player's prototypes in list order, each instance newest first, and hook slots 0 to 15, it resolves all 16 hook names together on the prototype's first attempt and keeps them, so an empty or missing name permanently disables that slot for every instance and later script-list changes have no effect. It evaluates each hook's OR-of-ANDs conditions with the team and its controlling player latched (empty AND terms skipped, an empty script false), runs the actions with the same latch, and retires a one-shot slot on success; a successful repeating hook runs again each frame. No loaded script engine makes the pass a no-op. The attempt flags (by team) and resolved hooks (by prototype) are per-`ObjectList` game state; a host reusing one list across `new_game` must clear them (current callers make a fresh list). The original's missing-script debug crash is not reproduced.

`NAMED_HAS_FREE_CONTAINER_SLOTS` reads the named unit's contain with the original's `UnsignedInt` comparison of `getContainCount()` against `getContainMax()`; an activated `OverlordContain` forwards both accessors to the contain on its first rider. A missing unit, a unit without a contain, and a container kind whose accessors are not yet written (MobNexus among them) answer false rather than stopping.

Scripts ask about named objects, teams, players, polygon trigger areas and sightings. Objects now note the areas they enter and leave; a built object's script runs.

Scripts move objects between teams (`Object::setTeam` with `onCapture`), which pays a supply center's capture bonus once and carries power, radars and cost changes to the new player; a captured transport orders its riders out through their AI (or ejects them at once when sniped), a captured tunnel moves between tracker registrations, and an Overlord takes its first rider along. An overcharge module is still always in the inactive state its constructor leaves (nothing turns it on yet): `OverchargeBehavior`'s active drain is dispatched but unreachable, and its `onCapture` returns before moving any power bonus. `SpyVisionUpdate` is ported: a `SpyVisionSpecialPower` with no target activates it for `BaseDuration` plus `BonusDurationPerCaptured` per contained unit, capped at `MaxDuration` only while the source has a container; its marks are the targets' own `vision_spied_by`/`vision_spied_mask` state, so a moving target carries the reveal; capture clears the old owner's marks and applies the new owner's over the same timer (`reference/ea-SpyVisionUpdate.cpp:66-124`, `reference/ea-SpyVisionSpecialPower.cpp:99-130`, `reference/ea-Object.cpp:4968-4990,5246-5274`). A `NeedsUpgrade` module activates for `SelfPoweredDuration`, and deletion, capture, a disabled edge and frame dispatch are wired (`reference/ea-SpyVisionUpdate.cpp:128-134,213-230`). Scripts also make sciences unavailable, change a command set's buttons for the AI's checks, pause and move special power timers, set attitudes and repulsors, stop and disband teams, and send units along waypoint paths (a team's formation is not ported). A unit or team told to move towards the nearest object type (`UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE`, `TEAM_MOVE_TOWARDS_NEAREST_OBJECT_TYPE`) goes to the closest object of the named template or `ObjectTypes` list inside the named polygon trigger and on the same map status, with the normal locomotor set; a team measures from its first member's position and orders every member that has an AI.

`TEAM_INCREASE_PRIORITY` and `TEAM_DECREASE_PRIORITY` add the team
template's `productionPrioritySuccessIncrease` to or subtract its
`productionPriorityFailureDecrease` from `productionPriority`; a missing
team is a no-op and the original's debug text is the client's.
`TEAM_CAPTURE_NEAREST_UNOWNED_FACTION_UNIT` searches from the team group's
`getCenter` for the closest object within `REALLY_FAR` that is
`DISABLED_UNMANNED`, on the map, and an enemy or neutral to the team's
controlling player (an ally is accepted only when that player controls
it), then orders every group member with an AI to enter it with
`CMD_FROM_SCRIPT`; a missing team or no such object is a no-op.

`TEAM_KILL` (and `PLAYER_KILL` before its teams die) empties each team member's occupied container first (`Team::evacuateTeam`): every live, non-destroyed member with riders is collected, then each container empties through its own removal path without exposing stealth riders. `TEAM_DELETE`/`TEAM_DELETE_LIVING` empty the player's default team through the same live, non-destroyed filter; unlike `Team::deleteTeam`, a destroyed container keeps its riders. `TEAM_DELETE` destroys an effectively dead container's riders with it, while `TEAM_DELETE_LIVING` skips such a member and leaves them attached. The script action `PLAYER_KILL` still uses its older local path: it does not withdraw the player's money and it revives a computer player's dead flag after killing its teams; `Player::kill_player` is used by the frame's victory pass only.

`Player::hasAnyBuildings`, `hasAnyBuildings(kindOf)`, `hasAnyUnits`, `hasAnyObjects` and `hasAnyBuildFacility` walk the player's team prototypes in list order, each prototype's instances newest first, then each team's members newest first. The building, unit and object queries skip effectively dead and destroyed members; the `kindOf` form ORs in `KIND_OF_STRUCTURE` and requires every bit. Units exclude `STRUCTURE`, `PROJECTILE` and `MINE`; objects exclude `PROJECTILE`, `INERT` and `MINE`, so an inert object is not an object but still counts as a unit. The build-facility query does not skip dead or destroyed members and covers command centers and templates named by `Object` prerequisites. `PlayerList::victory_conditions` defaults to 0, with `VICTORY_NOBUILDINGS` (1) and `VICTORY_NOUNITS` (2); `start_campaign_game` and `start_challenge_game` set `VICTORY_NOBUILDINGS`, while a skirmish caller still sets its own. `Player::kill_player` empties each of the player's teams' containers, marks the player dead, kills each surviving team member (a tech building joins the neutral player's default team when it has one; an effectively dead beacon is still processed when its template matches), and zeroes the player's money; the local-player/client branches and single-player computer-stays-alive exception are not modelled. The frame's victory pass, after the delayed damage, first returns unless `victory_is_tracked` (2c), then runs when `VICTORY_NOUNITS`, `VICTORY_NOBUILDINGS` or both are set. In player index order it considers each player that is not player 0, an observer, already dead, template-less or the civilian faction; each such player not already defeated by this pass is defeated once when its condition holds, and defeat calls `Player::kill_player`. With both conditions a player is defeated when `has_any_objects` is false, with `VICTORY_NOUNITS` alone when `has_any_units` is false, and with `VICTORY_NOBUILDINGS` alone when it has no living, undestroyed member with both `STRUCTURE` and `MP_COUNT_FOR_VICTORY`. Before eliminations, while `single_alliance_remaining` is false, it scans those eligible players not defeated by the current condition; when fewer than two survive or all surviving ones are allied with the first through both players' default-team relationships (`areAllies`), it sets `single_alliance_remaining` and `end_frame` to the current frame and does not rescan. `PlayerList::init` resets the alliance, end-frame and defeated state, and `Player::initFromDict` clears both player and team relationship overrides. The recorder's replay slot data, cached player pointer list and its per-slot defeated flags (the port keeps a per-player-index guard), the client messages and sounds, and the later `hasAchievedVictory`/`hasBeenDefeated` queries remain unported.

`NAMED_EXIT_ALL`, `TEAM_EXIT_ALL`, `TEAM_EXIT_ALL_BUILDINGS`, `NAMED_EXIT_BUILDING`, `PLAYER_EXIT_ALL_BUILDINGS` and `EXIT_SPECIFIC_BUILDING` order exits through the AI instead of emptying containers at once. `NAMED_EXIT_ALL` selects the normal locomotor set and evacuates the named transport's riders. A team evacuation sends ground units' riders out now, and an airborne aircraft to the highest layer's landing point to empty on arrival (`TEAM_EXIT_ALL`'s Chinook move-and-evacuate now runs in its own states, deferring an order given during a flight or combat drop). The building actions put each named or team member with an AI into its `AIExitState` from whatever contains it; `EXIT_SPECIFIC_BUILDING` accepts only a structure and, without an AI, empties its contain at once through that contain's own removal path, tunnels and heal pads included. `PLAYER_EXIT_ALL_BUILDINGS` follows `Player::ungarrisonAllUnits` and visits only `KINDOF_STRUCTURE` members, so transports stay loaded. Every order keeps `CMD_FROM_SCRIPT`. Issuing the order itself no longer stops the map; a rider leaving a garrison now leaves through `GarrisonContain::exitObjectViaDoor`. A rider leaving a combat-dropping Chinook is allowed out when it `CAN_RAPPEL`; other airborne Chinook riders wait, and a delivery craft that is not yet free returns to idle, as `getAiFreeToExit` does (`reference/ea-AIStates.cpp:6449-6488`, `reference/ea-ChinookAIUpdate.cpp:1046-1053`).

`EXIT_SPECIFIC_BUILDING`'s AI path names the structure as each rider's exit goal, even when a shared tunnel system holds riders that entered by another tunnel. `UNIT_DESTROY_ALL_CONTAINED` kills every rider `iterateContained` reaches in a nonempty named container, following an activated Overlord's redirection and a tunnel's or cave's shared list, and leaves the container in place. `NAMED_ATTACK_TEAM` has the named unit leave its group (the port keeps none), choose the normal locomotor set and hunt the named team with `NO_MAX_SHOTS_LIMIT` under `CMD_FROM_SCRIPT`; a missing unit or team, or a unit with no AI, does nothing.

Attack priority sets are made and applied by scripts and teach a unit's mood search to weigh its targets. With no camera, video or audio yet, `CAMERA_MOVEMENT_FINISHED`, `HAS_FINISHED_VIDEO`, `HAS_FINISHED_SPEECH` and `HAS_FINISHED_AUDIO` answer true at once, where retail waits for the camera, the video or the sound's length, so those scripts run early: a known difference until the client exists. `HAS_FINISHED_VIDEO` is deliberately true headless, as logic never plays the video; retail instead consults `ScriptEngine::isVideoComplete`'s completed-video list. `MISSION_ATTEMPTS` answers false, as Zero Hour's `evaluateMissionAttempts` is a hardcoded false stub, and the retired `DEFUNCT_PLAYER_SELECTED_GENERAL` conditions answer false as their retail switch does. A special power that triggers is noted as such, which the triggered-special-power conditions consume.

Sequential scripts run a team's or an object's script an action at a time, waiting while it is busy, for a frame count, until no member is contained, or, for `SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL`/`_PARTIAL`, until the named team's command button is ready for every eligible member or at least one. These two waits use the same member eligibility and `CommandButton::isReady` rules as the `SKIRMISH_COMMAND_BUTTON_READY_*` conditions (the action's player parameter is ignored), are re-tested every frame while the instruction stays current, and never reach `executeActions`. A team's group holds members as `AIGroup::add` does.

Scripts can hold a team's sequential timer for a frame count (`TEAM_SPIN_FOR_FRAMECOUNT`, the first sequential script of that team), set the scripted unstealthed status on every team member (`TEAM_SET_STEALTH_ENABLED`, with a false parameter setting `OBJECT_STATUS_SCRIPT_UNSTEALTHED` and true clearing it), and raise or lower a team prototype's production priority by its success increase or failure decrease (`TEAM_INCREASE_PRIORITY`, `TEAM_DECREASE_PRIORITY`); the priority change is prototype-wide and so reaches every instance. `PLAYER_ADD_SKILLPOINTS` runs `Player::addSkillPoints`, applying the player's skill-point modifier with `ceil`, the rank-level point cap and any rank-ups. `RESUME_SUPPLY_TRUCKING` visits every human player's non-structure team members and, for each idle AI with a supply-truck interface, sets its force-wanting state, as `Player::setUnitsShouldIdleOrResume(false)` does for the action's empty player name. `TEAM_COLLECT_NEARBY_FOR_TEAM` and `PLAYER_CREATE_TEAM_FROM_CAPTURED_UNITS` are release no-ops: the original bodies are a `DEBUG_CRASH` and empty respectively, and their lookups are skipped. A missing named team or player makes these actions do nothing.

A script's group move sends each member to its own offset from the destination, the nearest first (`adjustDestination` with the group's destination, with `tightenPath` and `checkPathCost`). A large or spread out group marches in columns along a shared ground path instead.

`SKIRMISH_FOLLOW_APPROACH_PATH` and `SKIRMISH_MOVE_TO_APPROACH_PATH` resolve the named team, average every member's position for its center, and find the waypoint on the path named `waypointPathLabel + (enemyPlayer.mp_start_index + 1)` by `getClosestWaypointOnPath`; a missing or empty team, a missing enemy, or no such waypoint is a no-op. Following orders each member that has an AI along it with `CMD_FROM_SCRIPT`, as individuals or as a team per the flag; moving orders the team group to the waypoint's own location (`groupMoveToPosition`). Following first runs `AISkirmishPlayer::check_bridges`, when the script's `<This Player>` resolves, with the team's first member and every terrain waypoint from the chosen one to the end; moving does not check bridges.

`NAMED_FIRE_SPECIAL_POWER_AT_NAMED`, `TEAM_GUARD_SUPPLY_CENTER` and `NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH` now dispatch through the real script engine. `TEAM_GUARD_SUPPLY_CENTER` resets the supply-source attack scan, prefers the source the player was attacked at, otherwise finds the AI's supply center for the requested value, offsets the guard point 0.8 of the warehouse geometry radius away from the enemy structure center, and orders the team to guard it. `NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH` only uses buttons carrying `CAN_USE_WAYPOINTS`; a button without it does nothing, as retail's DEBUG_CRASH does. `NAMED_FIRE_SPECIAL_POWER_AT_NAMED` requires the named caster, target and power template before firing at the target. `WATER_CHANGE_HEIGHT` sets a named water area's polygon height (truncated to whole units, as the trigger's integer points hold it) or the grid's transform, reclassifies the pathfinder map in place (`forceMapRecalculation` is `classifyMap`, keeping obstacles) and, when the water rises, deals 999999.9 `WATER` damage to every object the new height leaves underwater in the table's bounding circle. `WATER_CHANGE_HEIGHT_OVER_TIME` queues up to 64 changing tables, one entry per table, starting from `getWaterHeight` (0.0 for the grid handle, as retail's crash path answers); `TerrainLogic::update` steps them after the script engine and before the object updates, damages only on frames divisible by 30 and always on the final step, which forces the pathfinder update. `LOCALDEFEAT` records the defeat result without the end-game timer, so the game keeps running. `PLAYER_REPAIR_NAMED_STRUCTURE` queues the structure on the player's AI repair list. `CAMERA_MOTION_BLUR_END_FOLLOW` is a view-only no-op, but `CAMERA_MOD_FREEZE_TIME` still stops by name with the missing camera-path timing: it latches the view's camera freeze, and `GameLogic::update` skips the rest of the logic frame only while that view is frozen and its camera movement is unfinished (`reference/ea-ScriptActions.cpp:6530-6532`, `reference/ea-GameLogic.cpp:3627-3636`). `TEAM_WAIT_FOR_NOT_CONTAINED_ALL` and `_PARTIAL` join the sequential-only waits; reaching `executeAction` is a release no-op, as the original only debug-crashes there (`reference/ea-ScriptActions.cpp:7358-7366`, `reference/ea-ScriptEngine.cpp:7988-7995`). `NAMED_SET_EVAC_LEFT_OR_RIGHT` stores the value in a garrison's `m_evacDisposition` (other contains ignore it). `GarrisonContain::exitObjectViaDoor` then sends a rider to the left (1) or right (2): it draws a door point in the building's local frame (x in ±major/4, y in minor/2 to 2·minor on that side) and a walk-to point (x in ±major, y ten half-widths out), in that order from the logic stream, transforms both by the building's matrix, and follows the adjusted path; any other value bursts from the center as before.

`ScriptActions::executeAction` dispatches the remaining stock skirmish actions. `SKIRMISH_BUILD_BUILDING` uses the current player and parameter 0. `AI_PLAYER_BUILD_SUPPLY_CENTER` resolves parameter 0, then passes building parameter 1 and cash parameter 2 to `buildBySupplies`. `AI_PLAYER_BUILD_TYPE_NEAREST_TEAM` resolves player 0 and team 2 before placing building 1. `SKIRMISH_BUILD_BASE_DEFENSE_FRONT`/`_FLANK` use the current player and the action type's flank flag; `SKIRMISH_BUILD_STRUCTURE_FRONT`/`_FLANK` use the current player, building parameter 0 and the action type's flank flag. `SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST` resolves player 0 and power 1; `PLAYER_SELL_EVERYTHING` resolves player 0. Missing names and short parameter lists are no-ops. `SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL`/`_PARTIAL` are sequential-script waits; reaching `executeAction` is a release no-op, as the original only debug-crashes there. `PLAYER_DISABLE_FACTORIES` remains unported.

`SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST` resolves its enemy through `ScriptEngine::getSkirmishEnemyPlayer`: the script current player's current enemy, with a skirmish AI first running `AISkirmishPlayer::getAiEnemy` (reacquiring every 5 seconds), a campaign AI or player without AI having none, and otherwise the first human; without a script engine the action player stands in for the current one. It walks the named action player's team prototypes, instances and members in retail order and, for each team, fires the first ready module of the named power through `doSpecialPowerAtLocation`. The target comes from `AIPlayer::computeSuperweaponTarget`/`getPlayerSuperweaponValue`: the 10x10 coarse grid over the enemy structure bounds (or map extent), the 1..4 direction draw, the 11x11 fine grid preserving the original `(x-5)` for both coordinates, the 40-unit minimum value radius, sneak-attack negative defenses and units, command-center/superweapon scaling, and `cash > -1` success. Skirmish cluster mines use `AISkirmishPlayer::computeSuperweaponTarget`'s 0..2 Center/Flank/Backdoor draw and start-index-suffixed waypoint, then the base-edge point toward the waypoint (or enemy structure center) with terrain Z. Sneak attack then calls `calcClosestConstructionZoneLocation` with the module's reference template when it has one. A missing player, enemy, power or ready module is a no-op; unported location-effect subclasses stop by name. The original's uninitialized best-position state is deterministically zeroed here.

Hunting (`TEAM_HUNT`, `NAMED_HUNT`, `PLAYER_HUNT`) and attacking an area
(`TEAM_ATTACK_AREA`, `NAMED_ATTACK_AREA`) are `AIHuntState` and
`AIAttackAreaState`: each second the closest attackable enemy anywhere (in the
trigger area) becomes the goal of a nested attack machine, teams with
`teamAttackCommonTarget` share a target, and the state ends when nothing is
left, except for a player told to hunt. The easy difficulty's exception to
common targets cannot arise while the game's difficulty is not ported.

Units enter transports, garrisons and hackers' centers (`NAMED_ENTER_NAMED`,
`TEAM_ENTER_NAMED`, `*_GARRISON_SPECIFIC_BUILDING`,
`*_GARRISON_NEAREST_BUILDING`) through `ActionManager::canEnterObject`,
`AIEnterState` and `OpenContain::onCollide`. Before the capacity check, a
collision puts out every rider whose controlling player differs from the
entering object's: a `STEALTH_GARRISON` rider is marked detected first, a
rider with an AI enters `AIExitState`, and one without an AI is removed at
once; same-player riders and the entering object itself stay. The rule
reads the collided module's own list — a transport's or overlord's contained
list, a garrison's, or a heal pad's riders in entry order; tunnel and cave
riders stay on the shared tracker and are not seen. A heal pad's rider
leaves by the base `exitObjectViaDoor`. A contained stealth rider whose AI
exit waits reaches `StealthUpdate`'s
`recalcApparentControllingPlayer`, which applies the garrison team
recalculation above without stopping the map. Inside a `GarrisonContain` a unit is
held at the center with its garrisoned weapon bonus, and the building joins the
rider's player until the last rider leaves. A garrison that dies follows
`OpenContain::onDie`: its `DamagePercentToUnits` share is dealt to each rider,
`killRidersWhoAreNotFreeToExit` is the base's empty one, and
`GarrisonContain::removeAllContained` then empties it without exposing stealth
riders (its rally-point validation is not modelled). Entering an Overlord that
redirects to its rider still stops the map by name.

`TEAM_GARRISON_NEAREST_BUILDING` follows
`ScriptActions::doTeamGarrisonNearestBuilding`: a `MONEY_HACKER` leader
searches the nearest `FS_INTERNET_CENTER`, while any other leader keeps
`canPlayerGarrison`, which accepts only a structure with a
`GarrisonContain`. For each building the action reads `getContainMax`
and `getContainCount`, orders eligible `INFANTRY` members with an AI and
without `NO_GARRISON` through `aiEnter` with `CMD_FROM_SCRIPT`, and
fills each building's open slots in turn until no eligible member is
left. An `InternetHackContain` is a
`TransportContain`, so its slot capacity is its max; a contain kind
whose max is not ported is skipped rather than stopping the script
engine.

Scripted units wander along a path or panic along it (`TEAM_WANDER`,
`TEAM_PANIC`), mill around where they stand (`TEAM_WANDER_IN_PLACE`), and follow
a path's points without a search and through other units, off the map if it
goes there (`*_FOLLOW_WAYPOINTS_EXACT`). A team following a path as a team
(`TEAM_FOLLOW_WAYPOINTS` with its flag) keeps each member's offset from its
center at the slowest member's speed, and the first to arrive moves the whole
team to the next waypoint; a skirmish AI's team may arrive early by
`SkirmishGroupFudgeDistance` for each member. A repulsor met while wandering
stops the map by name, as `AI_MOVE_AWAY_FROM_REPULSORS` is not ported.

`CREATE_REINFORCEMENT_TEAM` makes a team in rows at its origin waypoint. On foot
it is active at once and moves as a group. With a transport, the members board,
another transport being made at the destination when one is full, each in a
parachute if the transport delivers from the air, or in another container named
by the transport's `DeliverPayload` `PutInContainer`. A container is made and
checked with `isValidContainerFor`; a full or invalid one is left empty in the
world and the member boards the transport itself. Otherwise the port boards
the empty container into the transport, puts it back at its made position to
fill it there through the shared contain dispatch, then moves it to the
transport. Enclosing removal now walks the container's list and takes the
riders it does not enclose out of the world with it, so a container the
constructor already filled (an overlord payload) boards the transport first;
the transport's `onContaining` still runs before the container's, but the
final containment and the rider's deployment position are the original's.
An airborne delivery goes by
`deliverPayloadViaModuleData`; a ground transport moves in `AI_MOVE_AND_EVACUATE`,
lets its riders out through its door and exit paths on arrival, activates the
team, and with `teamTransportsExit` returns in `AI_MOVE_AND_DELETE` to vanish. A
non-Chinook transport's `AIMoveAndEvacuateState` and `AIMoveAndDeleteState`
lock its machine: a base order is ignored, though a move-to still clears its
blocked flags, the command source is kept where the original sets it, and a
follow path still records its goal path because `setGoalPath` does not check
the lock; a Chinook's own evacuation and head-off legs stay unlocked. Paths that clear
the machine outside the base dispatch (an AI player's idle, joining a team
and the attack entry points) still do not check the lock. A team that
starts full with transports of its own loads into them through the partition
solver.

A computer player allowed to build units now builds teams (`AIPlayer`'s
`selectTeamToBuild`, `selectTeamToReinforce`, `queueUnits`, `checkQueuedTeams`
and `checkReadyTeams`, and `BUILD_TEAM` and `RECRUIT_TEAM`): it picks at random
among the highest priority teams whose production condition holds, recruits what
it can from teams below it, queues the rest at factories, and activates the team
when it is built and idle, or disbands it when time runs out. Supply trucks are
queued for its supply centers and sent to them; a center with enough gatherers
is recounted through `queueSupplyTruck`'s full-center branch: a rebuild hole is
skipped, a non-owned `SUPPLY_SOURCE` within `SUPPLY_CENTER_CLOSE_DIST` (20
pathfind cells of 10 units) plus the center's bounding circle is used when it
has no warehouse module or a `SupplyWarehouseDockUpdate` holding
`boxes * baseValuePerSupplyBox > 0` and whose owner is not an enemy, then the
harvesters whose preferred dock is the center are counted, the idle ones sent
back with `CMD_FROM_PLAYER`, and the count stored. `queueSupplyTruck` walks
templates in `ThingFactory::firstTemplate` order, newest-loaded first
(`ThingFactory::addTemplate` links each new template at the head; the port's
definition-order vector is walked from the back), and queues the first
`HARVESTER` for which `findFactory` finds a finished, unsold factory whose
command set builds it. A reinforcement joins its
team by `AIUpdateInterface::joinTeam`: after choosing the normal locomotor set
it clears its machine and takes the first other team member with an AI that is
not held; an idle one sends it to that member's position, while a busy one
copies the member's goal object (taking that object's position too) or, when it
has none, its goal position, keeps `CMD_FROM_AI`, and enters the machine's
default `AI_IDLE` state (the current state read after the clear is invalid).

Factories research upgrades (`ProductionUpdate::queueUpgrade` with its refusals,
the upgrade's price and time, refunds on cancelling) for script command buttons on
a named unit or a team and for `AI_PLAYER_BUILD_UPGRADE`; `PLAYER_BUILT_UPGRADE`
and its named form hear of them. `STOP`, `SWITCH_WEAPON` (the permanent weapon
lock), firing at an object and the hijack, carbomb and sabotage buttons work.
A `FIRE_WEAPON` button with `NEED_TARGET_POS` on a unit with an AI takes a
temporary lock on the button's weapon slot and attacks the position with the
button's `MaxShotsToFire`; at a position, a unit without an AI, or a
button without `NEED_TARGET_POS`, does nothing. With an object target and
`ATTACK_OBJECTS_POSITION`, a script- or AI-sourced button takes the same
temporary lock but orders `aiAttackPosition` at the target object's position
with the button's `MaxShotsToFire`, keeping no victim; without the option it
orders `aiAttackObject`. An object that fails the button's enemy, neutral or
ally relationship check is ignored before the lock or either order. A `SELL`
button starts `BuildAssistant::sellObject` (a non-structure is left alone).
On a unit with
an AI, a `FIRE_WEAPON` button with no object or position requirement takes a
temporary lock on the button's weapon slot and attacks the object's own
position (the community 09/08/2025 null-pointer fix), while a `FIRE_WEAPON`
button that requires a target and has none does nothing; without an AI the
no-target button does nothing. On a unit with an AI, a hack button first passes
`isAllowedToRespondToAiCommands` (dead, sleeping and
`ForbidPlayerCommands` units ignore it); a unit with a
`HackInternetAIUpdate` clears its machine, records the source and enters
`UNPACKING` through `AIUpdateInterface::privateHackInternet`
(`reference/ea-AIUpdate.cpp:4144-4166`), while one without the module
clears the machine, keeps the command source and wakes without entering
`AI_IDLE` or drawing its random sleep offset, as `privateHackInternet`
does around its failed module lookup (`reference/ea-AIUpdate.cpp:2626-2629`).
Without an AI the button falls through and does nothing, and the
at-position and at-object forms remain no-ops. `InternetHackContain` gives
its riders the automatic `aiHackInternet` order
(`reference/ea-InternetHackContain.cpp:85-91`). A special power
button runs its power's module (a non-script one only after
`SpecialPowerStore::canUseSpecialPower`), and an effect that is not ported
stops by name. A combat drop at an object works; a missing `RopeName`
template no longer stops it, the rope drawable being the client's, and with
no ropes or no art the drop ends at once; one at a position or with no
target is ignored. Unit-build and
dozer-construct buttons on a factory queue the unit through `ProductionUpdate`,
taking its production id before the queue's checks, and a computer player binds
a work order to the factory only when the queue accepts it.

`DOZER_CONSTRUCT` at a position runs `BuildAssistant::buildObjectNow` with
the source object as constructor. A dozer constructing anything but a
`KINDOF_LINEBUILD` stops and takes its construct task, paying for and
starting the structure under construction; every other constructor
instantiates the button's thing at once on the controlling player's
default team with the source as producer. The instant branch leaves a
structure's `UNDER_CONSTRUCTION` status set, as retail does: only the
dozer finishing it or a matching AI build-list entry clears it, and the
cost is not withdrawn. A null `Object=` does nothing; a source whose
command set does not offer an equivalent buildable thing is refused.

`TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE` takes the team's button
source object as `AIGroup::getSpecialPowerSourceObject`/`getCommandButtonSourceObject`
does (with no such member it does nothing) and searches from the group's
`getCenter` (the AI members' centroid, or every non-held member's centroid when
none has an AI) for the closest object of
the named template within `REALLY_FAR` that is on the source's map status and
is an enemy or neutral to the team's player (or a team that player owns, but
not another player's ally); a name that is not a template is looked up as an
`ObjectTypes` list instead, taking the nearest object of each type in list
order and keeping the strictly closer one. A template with no match returns
before issuing the button; a missing list, or no match in it, still issues the
button with a null target, so `STOP` idles each member and the other
object-target buttons do nothing. `PartitionFilterValidCommandButtonTarget` is
not reproduced because it needs the unported
`ActionManager::canDoSpecialPowerAtObject`; a special-power button can pick a
target it would reject, and a special power with a null target is not run.

Scripts set units guarding where they stand, a position, an object or a trigger area
(`AIGuardState` and its machine). A guard returns, waits, attacks what comes within
its inner range, chases within its outer range until `GuardChaseUnitsDuration` runs
out and answers whatever hits it, only noticing a hit when it wakes from its scan
sleep as the game does. An area's radius keeps the original's error of taking half
the sum of its low and high `y` as its half height, and an area guard's attack is
measured from the origin in its inner state, as in the original. Picking up a crate
is not reached, since nothing tells a unit of one. A template with
`EnterGuard` searches for the closest object `canEnterObject` accepts
without a capacity check and, when it also has `HijackGuard`, for the
closest live enemy vehicle that is neither aircraft nor drone and that
`canHijackVehicle` (its `ConvertToHijackedVehicleCrateCollide`) accepts;
otherwise only a neutral enterable object qualifies. The guard's
`canEnterObject` now applies the aircraft/airfield case: an aircraft with
`DECK_HEIGHT_OFFSET` is refused when its z is at or below its carrier's deck
height, and any aircraft is refused when it is not above its own layer;
otherwise an `FS_AIRFIELD` must belong to the same
controlling player and already hold its id or be able to reserve a space for
its template through a `ParkingPlaceBehavior` or `FlightDeckBehavior`; a
helipad unit needs that reservation rather than merely an empty space, and
an airfield whose parking info is not built has none. The `moving` enter
check now uses the same aircraft/airfield gate, so a guarded aircraft can
move to a selected airfield. Its inner state runs
an `AIEnterState` for that nemesis, checking capacity, until it enters or
fails, or an enemy takes the goal and the guard attacks it; leaving
clears the ignored obstacle, the move and the goal, and drops the team
target.

Retaliation is ported through `ActiveBody::attemptDamage`'s tail and
`AIGuardRetaliate` (`reference/ea-ActiveBody.cpp:688-791`,
`reference/checkouts/.../GameLogic/AI/AIGuardRetaliate.cpp:118-797`): after a damage attempt that is
not healing and is not refused as indestructible, effectively dead or
unsubduable subdual, an object whose controlling player is human and has
`m_logicalRetaliationModeEnabled` on (1097) checks the damager through
`shouldRetaliateAgainstAggressor`: not airborne, an enemy, within
`MaxRetaliateDistance` between bounding circles, and the hit object not a
drone. It then offers `aiGuardRetaliate` at its own position with
`NO_MAX_SHOTS_LIMIT` to every object of that player or its allies within
`RetaliationFriendsRadius` plus the victim's bounding circle, in
`ITER_FASTEST` order, that is mobile, not a drone, has an idle AI, is not
stealth-undetected and is not using an ability, and that can attack the
damager. The retaliate machine starts at
`AI_GUARD_RETALIATE_ATTACK_AGGRESSOR`, notices new aggressors only from
Return and Idle, exits when Idle fails, uses 1.5× the standard guard range
inside and 0.67× (vision + standard) outside, gives up when its own attack
leaves the standard guard range, draws
`GameLogicRandomValue(0, GuardEnemyReturnScanRate)` on Return entry and
`GameLogicRandomValue(0, GuardEnemyScanRate)` on Idle entry. The
crate-pickup simplification and the disguise path of
`PartitionFilterRejectBuildings` remain as for the plain guard.

A team attacks another team member by member (`AIAttackSquadState`), at the normal
difficulty's choice of the closest, a computer player's asleep or passive units
excepted. Buttons on a team at a named unit or a waypoint and `TEAM_PARTIAL_USE_COMMANDBUTTON`
for upgrades work. For a no-target special power, `TEAM_PARTIAL_USE_COMMANDBUTTON`
applies `CommandButton::isValidToUseOn`: the object must have the power's module
and the power must be one of the six kinds `ActionManager::canDoSpecialPower`
accepts without a target (Remote Charges, CIA Intelligence, Communications
Download, Detonate Dirty Nuke, Change Battle Plans and Launch Baikonur Rocket);
readiness and required science are not part of that test. A scripted use then
forces the power, while a non-script use still passes
`SpecialPowerStore::canUseSpecialPower`'s module and science checks.
`PLAYER_ACQUIRED_SCIENCE` hears of sciences added once scripts run, not of those a
player starts with, whose order against the script engine's start is unverified.
`SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE` keeps its first answer. The three
multiplayer victory conditions still answer false: the port does not yet
expose `VictoryConditions`' tracked victory and defeat state to scripts.

`PLAYER_HAS_SCIENCEPURCHASEPOINTS` answers true when the named player exists and
their current science purchase points are at least the integer parameter.
`PLAYER_CAN_PURCHASE_SCIENCE` resolves the science by name and follows
`Player::isCapableOfPurchasingScience`: it must exist, not already be owned,
disabled or hidden, have all its prerequisites, and cost a nonzero number of
points the player has; a missing player or science answers false.
`SKIRMISH_NAMED_AREA_EXIST` uses the same qualified trigger-area lookup as the
other area conditions and ignores its player parameter.
`SKIRMISH_COMMAND_BUTTON_READY_ALL` and `_PARTIAL` resolve the named team and
command button, answering false if either is missing, then walk the team's
members: a special-power button skips a member without that power type, a button
with neither a special power nor an upgrade skips every member, and each
remaining member is ready when the module for the button's exact power template
has `getPercentReady() == 1.0` (a power paused at exactly 1.0 is not
ready, and a shared timer asks the controlling player's ready frame) or when
its upgrade would apply but is not already owned. The power's required science is not
consulted, matching `CommandButton::isReady`; an empty eligible set is true for
ALL and false for PARTIAL. These conditions do not cache their answers.

`SKIRMISH_SUPPLIES_VALUE_WITHIN_DISTANCE` scans `FROM_CENTER_2D` around the qualified trigger's center out to `trigger.radius() + the distance parameter`, for on-map `STRUCTURE`s controlled by the player or neutral to it. The greatest `Player::getSupplyBoxValue() * SupplyWarehouseDockUpdate::getBoxesStored()`, unsigned before it becomes `Real`, must be strictly above the value parameter. `SKIRMISH_PLAYER_HAS_COMPARISON_CAPTURED_UNITS` counts the player's objects whose private `CAPTURED` status is set and applies the parameter's comparison. Both evaluate afresh each frame; a missing player or trigger answers false.

A computer's alert unit on a waypoint path turns to attacking along it
(`AIAttackFollowWaypointPathState`). The old state's update goes on after that in the
original; here only its move's update runs, not the rest, which works on the state
just left and whose result is ignored.

A team's units are shared among its transports (`PartitionSolver`, which only ever
solves the fast way), walking in for `TEAM_LOAD_TRANSPORTS` and put straight in for a
reinforcement team that starts full. The original's `std::sort` keeps equal sizes in
order up to 16 items; this sort always does, so a larger team with equal sizes could
differ. An Overlord that redirects to its rider still stops by name here.

`SUPPLY_SOURCE_SAFE` looks for the warehouse a computer would use
(`findSupplyCenter`) and for enemies near it. Only a skirmish computer's
`getAiEnemy` acquires an enemy; the base `AIPlayer::getAiEnemy` is null, so a
campaign computer's `findSupplyCenter` applies no 60/40 enemy-distance test.
A skirmish computer acquires its
enemy through `AISkirmishPlayer::acquireEnemy`/`getAiEnemy`: it keeps a current
enemy that still has any units and any build facility, and otherwise takes the
closest enemy player by its structure bounds' centre, skipping one with no
objects, replacing its distance with half of `HUGE_DIST` squared when it has no
units or no build facility, adding 500×500 for every skirmish AI already
targeting it (the acquiring player's own current enemy counts) and subtracting
25×25 (clamped at zero) for every skirmish AI other than the candidate whose
current enemy we are, and rechecking every 5 seconds (150 frames).
`findSupplyCenter` then rejects a warehouse when
`distToUsSqr * 0.4 > distToEnemyCenterSqr * 0.6f`. A skirmish query through an
immutable context still stops by name because acquiring the enemy needs
mutation. `BRIDGE_BROKEN` and `BRIDGE_REPAIRED` answer from `BridgeBehavior`'s
damage-state change (below).

`SUPPLY_SOURCE_ATTACKED` asks `Player::isSupplySourceAttacked`: a missing
player or a player without an AI answers false. Frame 0 only schedules the
first scan at frame 10. Before the next scan, or when the player's last attack
frame is more than ten frames old, it answers false without moving the check.
Otherwise it records the first `CASH_GENERATOR`, `DOZER` or `HARVESTER` on the
player's teams whose active body's last damage is newer than ten frames, and
answers true. `m_lastDamageCleared` is not consulted; retail checks
`m_noEffect`, and an active body only records damage that took effect. The
pinned `SCAN_RATE` is frames despite the source comment calling it seconds.

`PLAYER_HAS_POWER` and `PLAYER_HAS_NO_POWER` use `Energy::hasSufficientPower`,
so an active power sabotage makes a player unpowered.
`PLAYER_POWER_COMPARE_PERCENT` uses `getEnergySupplyRatio`, which is zero while
sabotaged. `PLAYER_EXCESS_POWER_COMPARE_VALUE` uses `getProduction() -
getConsumption()`: sabotage zeroes production but not consumption, so the
excess can be negative.

A unit that can be repulsed runs from what it sees (`AIMoveAwayFromRepulsorsState`,
`findSafePath`), then wanders in place until the next threat. A waypoint on a wall gives
a goal on the wall. The repulsor flight has a test; the wall goal does not, and
`waypoint_goal_layer` now follows the original's `m_goalLayer` for a follow path's goal,
where the port had taken the destination's layer.

`TEAM_HUNT_WITH_COMMAND_BUTTON` sets `CommandButtonHuntUpdate`: a weapon button hunts
with its weapon locked until someone other than the AI gives an order. A special power
with a `SpecialAbilityUpdate` scans every `ScanRate` while idle and its ability
inactive, and otherwise waits `ScanRate`; a hijack, carbomb or sabotage button
scans for the nearest object its predicate accepts (`CONVERT_TO_CARBOMB` allows
neutrals). Both apply the partition's
alive, same-map and undetected-stealth filters, then the button's relationship
(neutrals only for carbomb; a capture power skips the caster's and allied buildings
instead), order the victim through `doCommandButtonAtObject` from the AI, and sleep
rather than stop when nothing is found. A special power with no ability update (an
`OCLSpecialPower`, for one) sleeps forever, as `findSpecialAbilityUpdate` returning
null does. The special-power scan uses the attack-priority ordering and the
capture/Black-Lotus exceptions but still omits
`ActionManager::canDoSpecialPowerAtObject`'s readiness, shroud and per-power target
checks. A container's hidden riders hide it only through
`GarrisonContain::getApparentControllingPlayer`; an overlord, transport, cave or
parachute full of undetected stealth riders stays visible.

A player's tunnels share a `TunnelTracker`: units enter and leave any of them, heal
inside, and die in the cave-in when the last one goes. A tunnel remembers an enemy that
hits it as the nemesis, which nothing yet asks about. Capturing a tunnel follows
`TunnelContain::onCapture`: it leaves the old owner's tracker (`onTunnelDestroyed`),
caving in that system's riders if it was the last tunnel, otherwise retargeting those
who entered by it to the first one left, then registers with the new owner's tracker
(`onTunnelCreated`) even when it was the old owner's last. Selling a tunnel follows
`TunnelContain::onSelling`: only the last tunnel ejects its riders before
unregistering, so selling the last two at once cannot cave them in; any other
unregisters and leaves its riders in the shared tracker. A stealth check on an
enemy tunnel's occupants does not yet see those inside.

Caves of one index share a tracker the same way (`CaveContain`, `CaveSystem`). The
first one in takes all of them for its player and they go back when the last one
leaves. `SET_CAVE_INDEX` moves an empty cave to another set. A cave defects with
`Object::defect`: the object refuses while contained, under construction or
sold, or when the new team is its own; otherwise it cancels and refunds all
production, sets the private `UNDETECTED_DEFECTOR` status for the requested
time, changes team, idles its AI, ejects `isKickOutOnCapture` riders (caves and
tunnels keep theirs), defects its parked units and moves the mines it owns.
`Object::getRelationship` makes an undetected defector neutral to itself and an
ally to everyone else; the object's `ObjectDefectionHelper` clears the status at
its absolute end frame.

A group on the ground moves in columns: `friend_computeGroundPath`, `Pathfinder::findGroundPath` (a search for a path six cells wide, narrower only at a cost) and `Path::optimizeGroundPath`, then `friend_moveInfantryToPos` and `friend_moveVehicleToPos`, with their column evening, their priorities on foot and their places at the goal. The original leaves the cost of a step onto the goal cell unset, which takes the cost last worked out; the port keeps that. Formations, which belong to a human player's orders, are still not ported.

Units enter a Helix (`HelixContain`, on `TransportContain`): riders are held
and take the garrisoned bonus, and lose both on leaving; when it dies they
come out, and capturing it leaves them inside. A portable structure is valid
while the Helix carries none; it becomes the Helix's designated portable
structure, is not added to the contained list or counted by
`getContainCount`, is marked contained by the Helix (unselectable, not
masked), takes the held flag, the garrisoned bonus and its transport slots
less one, and on every update follows the Helix's position and orientation.
A second portable structure falls back to the transport's list. On death the
carried structure is killed before the transport's death handling, and its
removal clears the designation. A Helix's own portable structure may fire
although it is not infantry, while nested containment still denies it. An
initial Helix payload is made from its `PayloadTemplateName`s at its first
update (no stock Helix names one), and `onBodyDamageStateChange` passes a
state short of rubble to the carried structure.

A deploy-style unit (`DeployStyleAIUpdate`) moves as any other while it stays ready to move. Deploying for an attack, an attack-follow, a position attack or a guard, with its busy state and turrets, is ported.

A Chinook lands for those wanting to enter or leave (`ChinookTakeoffOrLandingState`, `adjustToLandingDestination`), takes off when none do unless a repair airfield is healing it, and keeps an order given on the ground or in between for after (`ChinookAIUpdate::aiDoCommand`). A reinforcement evacuation runs in its own states (`MOVE_TO_AND_EVAC`, `LAND_AND_EVAC`, `EVAC_AND_TAKEOFF`, and with `TransportsExit` `TAKEOFF_AND_EXIT` then `HEAD_OFF_MAP`), emptying its container with `removeAllContained(FALSE)` and activating its team, and returning to the position recorded when the order began before leaving the map; unlike the other transports' locked `AIMoveAndEvacuate`/`AIMoveAndDelete` states, its legs are ordinary states that a command ends. An evacuation order given while it is already taking off, landing or combat dropping is kept pending in the machine's `goal_path` (its goal object and position stay with the live drop or run) and is re-run through `ChinookAIUpdate::aiDoCommand` when the flight reaches `AI_IDLE`. An order given during an evacuation landing therefore waits through `EVAC_AND_TAKEOFF`/`EVAC_AND_EXIT` and the take-off that follows; after `TAKEOFF_AND_EXIT` it is dropped as the Chinook enters `HEAD_OFF_MAP`. A script face order on a flying Chinook clears its evacuation or head-off-map leg first and then faces; the other paths that clear the machine without `ChinookAIUpdate::aiDoCommand` (`aiBusy`, docking, joining a team) still stop by name. A Chinook given a repair order through `aiGetRepaired` runs `ActionManager::canGetRepairedAt`, records the airfield for healing, and flies to a clear position around it to land (`MOVE_TO_AND_LAND`). Its parking place lists it as a healee while it is landed and heals it; at full health, with no pending command, it de-registers and takes off. An ordinary Chinook command resets the registration first, as `ChinookAIUpdate::aiDoCommand` does; a script face order does too, before it takes or replaces the command. A dead, missing or non-airfield depot clears the registration while a landing move already begun still finishes. An evacuation or head-off order replaces a pending repair, and its state clears a registration and stale landing marker on the next update. A repair order given while landed, taking off, landing or combat dropping waits in the pending command slot and runs when the Chinook is idle; a landed Chinook takes off first. The `AICMD_GET_REPAIRED` command-button/UI dispatch is not yet wired, and client healing effects are not modelled. On every tenth frame a Chinook with a current victim gives it to each rider whose AI has none (`aiAttackObject(victim, 999, CMD_FROM_AI)`), when the container lets passengers fire; a rider already attacking keeps its own victim.

Deleting or killing an Overlord follows `OverlordContain::onDelete` and `onDie`: a rider with no contain goes as a transport's riders do, and one with a contain is handled apart, in the order the original sets. A jet gives up its airfield's or flight deck's place when deleted (`JetAIUpdate::onDelete`).

Sticky bombs are ported as `StickyBombUpdate`: a charge rides on what it was put
on, or stays on the ground by what cannot move, and goes with a dead target.
`NAMED_SET_BOOBYTRAPPED` and `TEAM_SET_BOOBYTRAPPED` put a booby trap at a random
place on a victim's perimeter. It goes off as an enemy enters a transport,
garrison or tunnel, or as its victim dies, hurting those near by the size of what
it was on. Its pings and FX are the client's. A shooter placing one does so
through its special ability; the TNT, timed-charge, booby-trap and
remote-charge powers are ported. Capturing an Overlord takes its
first rider along.

`TEAM_GUARD_IN_TUNNEL_NETWORK` is ported with `AITNGuardMachine`: members go into
the nearest of their player's tunnels and wait, come out by the tunnel nearest what
attacks the network, chase it until the guard's chase time ends, then go back in.
`m_scanForEnemy`, read only in the original's inner state, is uninitialized there
and never set; the port takes it as false, so `TunnelNetworkScan` does not run. A
tunnel taken by an enemy while a unit walks to it ends the walk.

`DeployStyleAIUpdate` is ported in full: it deploys with a victim in range, with a
position attack's goal in range, or while idly guarding, packs to move, reverses
either part way, centers its turrets first when it must, and holds its other
states busy while it does. An attack with an invalid victim id measures the
current weapon's range to the machine's goal position, as
`AIUpdateInterface::getCurrentVictimPos` does; an id whose object has left the
lookup is not a position attack. A `FIRE_WEAPON` position button can now install
such an attack, so a deploy-style unit has a goal position to measure.

`canEnterObject` now asks a unit's crate modules whether they would like to collide
with the goal, by each one's `isValidToExecute`, so hijackers, terrorists, saboteurs,
salvagers and pilots may head for what they could act on. The car bomb,
hijacked-vehicle, veterancy, money, salvage, unit, sabotage command center,
sabotage superweapon, sabotage supply center, sabotage power plant, sabotage
internet center, sabotage military factory and sabotage supply dropzone crates
are ported, and fake-building sabotage deals its target maximum health as
unresistable, detonated damage. A jet destroyed on a flight deck gives up
its space. `NAMED_SET_UNMANNED_STATUS` disables a unit and gives it to the
neutral team. A power plant without its upgrade has nothing to clean up as
it is destroyed.

Pilots are ported as `VeterancyCrateCollide`, with `PilotFindVehicleUpdate`: a computer
player's pilot heads for its nearest healthy vehicle, promotes it on touching it, and
its script name goes with it. Veterancy crates that promote all near follow the same
path. Destroying a battle plan building before it has picked a plan needs nothing.

A garrison that does not enclose its riders is ported: they stay in sight and held at
its `STATION` bones as it updates, and come down to the ground as they leave. A spy
vision building now activates through its special power or `NeedsUpgrade`, and clears
its marks on deletion or applies the new owner's on capture (above).

A bridge's height is the plane through its from-left, from-right and to-left corners
(`getBridgeHeight`); a vertical bridge, whose plane the vertical query line never meets,
leaves the original's intersection fraction uninitialized and remains an explicit stop
rather than an invented height. Stock bridge corners offset each end along the horizontal
left normal, so no stock bridge is vertical
(`reference/ea-TerrainLogic.cpp:941-958`, `reference/ea-W3DBridgeBuffer.cpp:363-397`).

A bridge and its towers share damage and healing by the same fraction of their own health, and
die together. A bridge's damage state change sets off its template's transition effects, in the
logic's random order, and reaches the terrain logic: made rubble, its pathfinding layer is
destroyed and everything standing on it dies of the fall; healed, the layer returns. Its timed
death effects and creation lists run from its death frame. `BRIDGE_BROKEN` and `BRIDGE_REPAIRED`
answer from this. The scaffolding a dozer's repair would raise is not modelled; retail 1.04's
`ActionManager::canRepairObject` rejects bridges and bridge towers, so a dozer never raises it.

A carrier with an empty space queues a replacement jet, which its player pays for at the full
cost when `BuildAssistant::canMakeUnit` allows it. The jet appears at its runway's first creation
point and taxis from the hangar to its space. A flight deck reads its runways' bones and reserves
spaces (building that info on demand for a reservation before its first update), and its parking give-up rule is ported (above). A command from outside the AI records one of idle, attack-move, attack-object or guard-position as the deck's designated command and any other clears it; the deck never runs its base AI, and propagating a changed deck order to its planes at once is not ported. `findSuitableAirfield` now accepts an allied built flight deck, reserving a space at each candidate it allows as it searches, and a helipad craft landing on one uses its `ApproachHeight` and `LandingDeckHeightOffset`. A deck-height jet's taxi state is ported: to parking on a deck it appends its runway's taxi bones then its best parking assignment; leaving parking it appends the runway start unless that is its prep point (a takeoff reservation makes `calcPPInfo` use the prep point); from the hangar it follows its runway's creation points; and a taxi update appends a forward space as it opens. `calcBestParkingAssignment`'s promotion, blocking and space-swap rules are ported. A fixed-wing deck takeoff or landing now reserves its carrier's runway: takeoff only from the front row, landing from any space. Awaiting a runway reserves the space first; a takeoff that cannot get the runway moves forward only when the carrier actually promotes it. The takeoff pause asks for the transfer (a carrier's is a no-op), and takeoff/landing exit and deletion release the runway. A deletion releases it at once rather than at the next dead purge, a land airfield with `LandingDeckHeightOffset` still uses its normal reverse runway path, and a deck-height jet whose producer is a land airfield fails its `FROM_HANGAR` taxi to `AI_IDLE` because `getCreationLocations` is NULL, while `TO_PARKING` stays an explicit stop because EA appends an uninitialised `calcBestParkingAssignment` point (`reference/ea-JetAIUpdate.cpp:543-609`).

`CleanupHazardUpdate` is whole: a unit near a hazard attacks it, and a `CleanupAreaPower` at a
location (`NAMED_FIRE_SPECIAL_POWER_AT_WAYPOINT`) walks it there to clean the area, busy while it
waits, and gives up for anyone else's order. `AI_BUSY` is now a state. An `OCLSpecialPower` works at a location and at an object: it takes the first `UpgradeOCL`
whose science the controlling player has, otherwise `OCL`; a disabled object returns before
anything; a paused power skips intent, trigger and recharge but still creates its list; the target
moves to the first clear ring position only when `OCLAdjustPositionToPassable` asks; and the list
is created at the module's `CreateLocation` (nearest source or target edge, farthest extent corner
plus 300 Z, the target, 300 above the target, or the target for `USE_OWNER_OBJECT`, which still
creates a delivery's transport). A triggered power whose template has both `ViewObjectRange` and
`ViewObjectDuration` nonzero makes `SpecialPowerViewObject` at the trigger location, on the
controlling player's default team, with the power's range as its shroud clearing range and a
`DeletionUpdate` lifetime of the parsed duration (at least one frame); an empty global name or a
missing template makes nothing, and an `OCLSpecialPower` with no target creates its list and any
view object at the source position. That form's delivery reuses the owner as its transport: it
makes the payloads and put-in containers, lets the owner's `DeliverPayloadAIUpdate` drop them, and
gives the owner's and the first payload's and container's `SpecialPowerCompletionDie` the source
as creator; a list mixing that delivery with another nugget still stops by name. Loading the game data
publishes the parsed global name through `set_special_power_view_object_name`, so a replay or
scenario makes the view object (note 216). A trigger with no location at all that would make one still stops by name. Object-target
buttons reach this, as does a script's fire-at-waypoint; a player's or AI's location button also
reaches it after `SpecialPowerStore::canUseSpecialPower`. A `CashHackSpecialPower` at an object
first runs the base `SpecialPowerModule` action (a paused power skips intent, trigger and
recharge), then steals `min(selected amount, the target's controlling player's money)` from that
player into the source's and adds it to the source player's money earned; the selected amount is
the first `UpgradeMoneyAmount` whose science the source player has, otherwise `MoneyAmount`. A
disabled power does nothing, a forced use without a target never steals, and the location form
does nothing; the client's floating text and money sounds are not ported.
A `DefectorSpecialPower` at an object likewise first runs the base `SpecialPowerModule` action,
then defects the target to the source player's default team for the power template's
`DetectionTime` (300 frames by default); a paused power still defects, as the original continues
after the base call, but its intent, trigger and recharge are skipped. A contained,
under-construction or sold target refuses to defect, as does one already on that default team.
The location form does nothing; its laser and sounds are the client's and are not ported.
`doSpecialPowerAtLocation`, its at-object form and its locationless form
dispatch `ParticleUplinkCannonUpdate` through its charge and firing
lifecycle. `ReadyDelayTime`, `RaiseAntennaTime` and `BeginChargeTime` drive
`CHARGING`, `PREPARING`, `ALMOST_READY` and `READY_TO_FIRE`; script-fired
location and object commands start the automatic S-curve, and the waypoint
form follows the `GameLogicRandomValue(0, linkCount-1)` link. Re-targeting a
firing cannon sets the manual destination, with double-click fast driving
from the original click frames. The beam is born after `BeamTravelTime`,
widens over `WidthGrowTime`, decays after `TotalFiringTime`, and packs up;
scorch marks and damage pulses use the original interpolation,
`DamagePerSecond`, `TotalDamagePulses`, `DamageRadiusScalar`, reveal range
and remnant objects. Underpowered, EMP, subdued or hacked cannons end
firing early, and a sold cannon returns to idle. Because the beam is a
client drawable, the logic records whether `ParticleBeamLaserName` names a
resolvable template: without one the original enters `LASERSTATUS_BORN`,
never transitions or damages, and stays packed after firing, which is
reproduced. Client effects (drawables, particles, sounds, bones, scorch
visuals, FX lists and shroud status) are not ported. Only the particle
cannon's waypoint form is ported; other modules' waypoint forms stop by
name. Its module-level waypoint entry, the manual
`set_overridable_destination` helper and `retarget_manual_destination` (which
finds the uplink module whose `SpecialPowerTemplate` names the power and,
unless the object is disabled, calls the setter with the current click frame)
have no production caller yet, and the command-button and script waypoint
routes are not wired. Any other unported location module still stops by name.

A unit told to do a special ability at an object now does what
`SpecialAbilityUpdate` asks: it walks into range and sight, unpacks, prepares,
triggers, packs and finishes, and gives up when told anything else. A bomb
truck's disguise, Black Lotus's `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` capture
and `SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK` vehicle disable, the hacker's
`SPECIAL_HACKER_DISABLE_BUILDING`, and the infantry's
`SPECIAL_INFANTRY_CAPTURE_BUILDING` capture are ported.
Disguise, over its transition, takes on the look of its target, or whatever its
target is disguised as, and being detected takes the look off for good, as does
coming within its reveal distance of what it attacks. Black Lotus's capture
starts preparation, clears `UNPACKING` and sets `FIRING_A`; the infantry capture
instead clears `UNPACKING` and sets `RAISING_FLAG` after a mined target's booby
trap has gone off. Both captures set `USING_ABILITY` and abort on a dead target
or one gone during preparation, an allied target, a hidden target before
preparation completes, or movement during the ability. An infantry capture
restarts the power's recharge on every preparation frame; Black Lotus restarts
it when preparation starts and again at the trigger. At the trigger both
detonate a target's booby trap first, empty a garrisonable building instead of
changing its team, and otherwise defect the target to the controller's default
team with one frame of `UNDETECTED_DEFECTOR`; only Black Lotus restarts the
recharge at that point. Black Lotus's capture still sets `FIRING_A` without
making its stock `SpecialObject`, a pre-existing difference. The defected
building and its parked units carry the
private `UNDETECTED_DEFECTOR` status for one frame: its own relationship is
neutral and everyone else's is allied, and the status clears on the next frame
through the object's `ObjectDefectionHelper` timer (or at once if it fires),
not through the ability.
`SPECIAL_HACKER_DISABLE_BUILDING` and
`SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK` start preparation by making their
`SpecialObject` (the stock `BinaryDataStream`) at the user's position and
orientation, on its team, and clear `UNPACKING` and set `FIRING_A` only when
it was made; an allied target returns before either. Both abort on a dead
target, and the hacker aborts on a same-team target and on an undetected
stealthed target before preparation completes; the vehicle disable aborts on
a hidden target at any time and on a gone or allied target through
`continuePreparation`. At the trigger, after the same ally and existence
checks, `Object::setDisabledUntil(DISABLED_HACKED, frame + EffectDuration)`
sets the target's finite frame; the pause count, the container's
`friend_getRider` and a `SPAWNS_ARE_THE_WEAPONS` spawner's live slaves take
the same frame, and a second trigger replaces the frame rather than stacking
a duration. A zero `EffectDuration` stores the current frame but leaves the
mask bit clear, as the original does. `endPreparation` kills the data stream.
The particle systems are the client's; a structure whose footprint area is
below 300 toggles the particle flag, and the footprint offset still comes
from the logic random stream. `checkDisabledStatus` clears a finite hack's
`DISABLED_HACKED` frame when it comes. Every `SpecialPowerType` the
original's `SpecialAbilityUpdate` switches name is ported, including the
charge powers; only an enum value those switches never name still stops by
name. The booby trap, timed-charge and remote-charge abilities also abort
during preparation when their target is stealthed and undetected, the timed
and remote forms once they have nothing left to unpack. `SpecialAbilityUpdate`'s
owner-death cleanup is ported: the destructor form of `onExit(TRUE)` runs on the
effectively-dead update and from the destroy pass, removing special objects that
are non-persistent or whose `SpecialObjectsPersistWhenOwnerDies` is false, so
Colonel Burton's remote C4 disappears with him while timed C4, TNT and booby
traps remain; tracked ids are validated on every update, including an inactive
`AlwaysValidateSpecialObjects` ability
(`reference/ea-SpecialAbilityUpdate.cpp:100-105,206-220,603-624`).
`UniqueSpecialObjectTargets` and the sibling remote/timed cross-charge
restriction remain unenforced until `ActionManager::canDoSpecialPowerAtObject`
is ported, so a unit can stack charges on one target up to
`MaxSpecialObjects`.
The client's laser, capture flashing, EVA and audio
are not ported. A ported ability turns to face its target first when its data
asks, by the AI's facing state. A finishing ability flees as its
`FleeRangeAfterCompletion` says, or goes idle. `SPECIAL_HELIX_NAPALM_BOMB` is ported: its trigger makes its `SpecialObject` at the ability owner's position and orientation, on its team, and `endPreparation` leaves it in the world; with `MaxSpecialObjects = 1` and `SpecialObjectsPersistent = Yes`, later triggers make no second bomb. `SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES` is ported: `startPreparation` makes its `SpecialObject` when the target exists; `continuePreparation` aborts if the target is gone or allied; `update` aborts on a `KINDOF_STRUCTURE` target or an undetected stealthed target before the trigger, regardless of preparation; the trigger, when the secondary slot holds a weapon, locks `SECONDARY` temporarily and calls `aiAttackObject` with `NO_MAX_SHOTS_LIMIT`; and `endPreparation` removes the laser and then applies the original's cleanup lock on `PRIMARY`, when the primary slot holds a weapon. `initLaser` and the laser drawables are the client's. A persistent ability repeats its trigger after `PersistentPrepTime`; when `PersistenceRequiresRecharge` is set, its preparation countdown freezes until the power is ready and strictly past its ready frame, then restarts its recharge after each trigger. With `PreparationTime = 0`, it repeats only when `PersistenceRequiresRecharge` is set; otherwise the first trigger ends it, as the original's skip-preparation branch does. A location order for a plain `SpecialAbility` now runs the base action, so the stock Helix's player button reaches the ability; `OCLSpecialPower` location orders are unaffected. The stock `StartsPaused` relies on an `UnpauseSpecialPowerUpgrade`, which is ported: granting its upgrade unpauses every special-power module of the named template in module order, and only the last unpause shifts each module's ready frame by the frames it spent paused. An unknown or omitted `SpecialPowerTemplate` matches nothing; the community tree's `StartsReady` extension is not in retail 1.04 and is not ported.

A Chinook told to combat drop into a building flies over it, high enough
above its roof, and hovers there held while each rope (a pair of `RopeStart`
and `RopeEnd` bones on its model) lowers, in turn, the next rider that can
rappel. The aircraft path ignores the target building while the machine is
in `ChinookMoveToBuilding` or `ChinookCombatDrop` (`getBuildingToNotPathAround`),
and `segmentIntersectsTallBuilding` skips its cells; the command's first
path is still requested before `ChinookMoveToBuilding` is assigned, so that
path jogs around it. `circleClipsTallBuilding` takes the ignored id but
does not read it. A rappeller slides down at its rope's pace onto the roof,
the ground or a healthy bridge deck; a bridge whose damage state is rubble
is skipped when resolving the rope's and the rappeller's layer, so the drop
falls to the ground or the next healthy bridge below. On a roof it kills up
to two enemies inside, dying if it kills two, and goes in. If the building
will not take it, it is set down on the ground beside the building and, when
a place is found, follows the nearest clear path from there. A player's drop
into a building is gated by
`ActionManager::canEnterObject(..., COMBATDROP_INTO)` and is silently ignored
when that gate fails: the target must not be the Chinook itself, the source
must not be under construction, the target must be alive and not under
construction or being sold, neither the source nor the target may be ignored in
the GUI, the source must not be a mob nexus and the target must not be subdued,
and the source must not be a structure or immobile; then a target the source
would like to collide with is accepted, and otherwise the target needs a
contain module (a heal pad refuses a source at full health) and must not be a
faction structure. A target fogged or worse for a human player is refused too.
As in the original, the container's own acceptance and capacity are not
checked. AI and script drops skip this player-only gate. A player's drop into
an `FS_AIRFIELD` uses the same aircraft/airfield entry case as an ordinary
enter: a `DECK_HEIGHT_OFFSET` Chinook at or below its carrier's deck, or one
not above its terrain, is refused; the airfield must belong to the same
controlling player and already reserve the Chinook's id or be able to reserve
an available space for it through a `ParkingPlaceBehavior` or
`FlightDeckBehavior` (a helipad unit needs the reservation, and unbuilt
parking info has no available space). A drop by any other unit without Chinook state runs
`AIUpdateInterface::privateCombatDrop`'s default: it calls its own container's
removal (`removeAllContained(FALSE)`) through the transport, garrison,
redirected Overlord, tunnel, cave or heal path, empties it, and leaves its AI
state alone; the default does not inspect the target. Dead objects, a
computer player's sleeping units and a player's command to a module that
forbids player commands are ignored before dispatch, and
`RailedTransportAIUpdate` ignores a player's combat drop. The shared removal
skips an object marked destroyed even if it is not yet effectively dead, as
the team evacuation does. Units can now turn to face
an object or a place.

A passenger allowed to fire from a transport, overlord or other container now
aims and shoots from inside it: only an enclosing garrison has fire points,
used for both an object victim and a fixed position (the free point nearest
the target, released again if the weapon cannot reach it from there), so
elsewhere a contact weapon is never in range from inside. Every kind of container now answers whether its passengers
may fire, by `OpenContain`'s flag unless it has its own rule (a garrison
says true unless it is `DISABLED_SUBDUED`); the
`PassengersFireUpgrade` that sets the flag is not ported. A Helix's own
portable structure may fire although it is not infantry, while nested
containment still denies it. The designated portable structure is also the
Helix's `friend_getRider`, so a Helix's disabledness reaches it.

A script can have a player buy a science, as the player could: with the
points, the rank and the prerequisites it needs.

A garrisoned rider now fires from the building's `FIREPOINT` bones (those of
its current damage): for an object victim it takes the free point nearest the
victim as it aims, keeps it only while in range and attacking, and moves to a
nearer one as one frees up; for a fixed position the enter aim takes the free
point nearest the goal when one is free and keeps it only when the weapon
reaches that position from there. It leaves its point when it leaves the building. A rider its
container encloses launches its projectiles from where it stands. Redeploying
riders as the building's model changes and the gun barrels shown at the points
(client side) are not ported.

Scripts can turn a named unit or a team to face a named unit or a waypoint.
A jet first finds its producer location, so one placed by a script with no
reserved parking space may fly, and stores the order in
`m_mostRecentCommand` through `JetAIUpdate::aiDoCommand`: taking off or
landing keeps it as the pending command, and a parked jet that may not fly
keeps it and starts its take-off first
(`reference/ea-JetAIUpdate.cpp:2402-2486`). Taxiing is not a gate; the
original tests only `TAKEOFF_IN_PROGRESS` and `LANDING_IN_PROGRESS`
(`reference/ea-JetAIUpdate.cpp:2415-2420`). A Chinook first forgets its
airfield for healing, then takes the order when flying, replacing any
pending command, repair order or landing marker, after clearing an
evacuation or head-off-map leg; taking off, landing or combat dropping
keeps it pending, and on the ground it keeps it and takes off
(`reference/ea-ChinookAIUpdate.cpp:1257-1352`). Each update reconstitutes
the pending order through the derived `aiDoCommand` when the craft is idle
(`reference/ea-JetAIUpdate.cpp:1889-1904`,
`reference/ea-ChinookAIUpdate.cpp:1096-1103`), so a still-grounded craft
pends again before facing. A computer player's sleeping jet or Chinook
ignores the order before its pending command or machine changes, though
the jet has still found its producer location and the Chinook has still
forgotten its airfield. A jet without a current locomotor still faces,
unable to turn in place; a pending face target that has gone faces nothing,
fails `AIFaceState::onEnter` and idles
(`reference/ea-AIStates.cpp:7422-7439`, `reference/ea-StateMachine.cpp:625-660`).
Clipping a player-sourced face position to the map's edge remains unported;
script face positions are unaffected.

A special power button that needs no target forces
`Object::doSpecialPower` when a script pushes it; any other source first
passes `SpecialPowerStore::canUseSpecialPower` (the object has a module for
the power and its controlling player has the power's required science), does
nothing if that fails and otherwise runs the same module action. A plain
`SpecialPower`/`SpecialAbility` module, unless paused or disabled, tells its
ability and, unless the ability starts the attack, triggers the power; its
location, object and waypoint forms all run this base action (the waypoint
form has no location). `CashBountyPower`, `SpyVisionSpecialPower` and
`CleanupAreaPower` inherit the base object and no-target forms;
`SpyVisionSpecialPower`'s no-target form then activates its object's first
`SpyVisionUpdate` for `BaseDuration` plus `BonusDurationPerCaptured` per
contained unit, capped at `MaxDuration` only while the source has a
container (`reference/ea-SpyVisionSpecialPower.cpp:99-130`), while its
object and location forms do not activate it; `CleanupAreaPower` keeps
its location override. `FireWeaponPower` adds `reloadAllAmmo(TRUE)` and an AI
attack with `MaxShotsToFire` at the location or object, object-form turrets
following the target and position-form turrets taking the position, and
attacks its own position for the no-target form (the community tree's
null-position fix). A `BaikonurLaunchPower` calls the
base action; at a location it then makes its `DetonationObject` at the
target on the source object's team, even when the base declined while
paused; its at-object form runs the base action at the object's position
without a detonation, and its locationless form still sets
`DOOR_1_OPENING` even while paused: the rocket lifts off. A missing
detonation template or source team skips only the detonation. A power
fired at an object or with no target, and an `OCLSpecialPower` or
`BaikonurLaunchPower` fired at a location, first tells a matching
`MissileLauncherBuildingUpdate` to wait `DoorWaitOpenTime` before closing
over `DoorCloseTime` or half the time to the next ready frame, whichever
is sooner; a paused timer tells no update module and does not trigger the
power. Door model conditions, FX and sounds remain the client's. An
`OCLSpecialPower` creates its list at its `CreateLocation` (the source for
the no-target form) and its view object at that position when it would make
one; the no-target form's delivery reuses the owner as its transport, and a
list mixing it with another nugget stops by name. A trigger with no location
at all that would make a view object still stops by name. A disabled object
does nothing. Other power modules stop by name.

A unit given new orders while it moves out of someone's way keeps that
move, as in retail. It updates in place of the new state until it ends,
and its own move data stays apart from the new state's. When it ends it
takes the unit's path with it, so a new move that has no path and is no
longer waiting for one fails, as the original's does.

A script can tell a team to attack a named unit (TEAM_ATTACK_NAMED,
`AIGroup::groupAttackObject`). Members that are not held attack, nearest
the victim first. Riders of an overlord, transport, garrison, tunnel,
cave or other open container that lets them fire attack too, if they
could, in the container's rider order; a tunnel's or cave's riders are
its shared tunnel-system list. A spawner's slaves without free will are
told to attack.

A weapon that kills its firer (`SUICIDE`) does so. With a damage radius,
the firer is given a huge amount of the weapon's damage when it comes up
among those in range, whatever the other masks say. Without a radius, the
firer gets that damage, from itself, in place of the victim's.

A bike (`RiderChangeContain`) that dies does what a transport does when it
dies, except that each rider coming off is destroyed with the dead bike.
A rider leaving a living bike follows `RiderChangeContain::onRemoving`: the bike
clears the entry's weapon-set flag and object status, gives the rider its
veterancy level and returns to zero, then becomes unselectable and, if it was
not moving, immobile; with no replacement rider it is killed with
`DEATH_TOPPLED` after `ScuttleDelay`. A rider leaving while another
replaces it (`m_containing`) neither starts the scuttle nor is removed by
`removeFromContainViaIterator`.

`DAMAGE_STATUS` damage takes no health: its amount is a duration in
milliseconds, converted to frames and rounded up, for the weapon's
`DamageStatusType`. Every object's `StatusDamageHelper` clears any
different status it set, sets the new one and wakes that many frames later
(the floor of the duration) to clear it; the same status again only
restarts the timer.

Subdual damage works on a body with a `SubdualDamageCap`. It adds to the
body's subdual damage, up to the cap, instead of taking health; the rest
of the damage still runs as usual. Once that reaches the body's greatest
health, the object is disabled as `SUBDUED` until it drops back below.
The `SubdualDamageHelper` wakes on each gain. Every heal rate, it takes
back the heal amount as unresistable subdual damage, and it sleeps once
none is left. The disabledness pauses every special-power countdown and
is passed to the container's `friend_getRider` (an Overlord's or
rider-change bike's first rider, a Helix's portable structure) and, after
an `aiIdle`, to a `SPAWNS_ARE_THE_WEAPONS` object's live slaves. Clearing
it unpauses, clears the first rider when the old frame was `FOREVER`, and
clears the slaves. A subdued container's passengers are ordered to idle;
an internet center's `MONEY_HACKER` riders are told to hack again when its
subdual clears (`reference/ea-ActiveBody.cpp:1280-1300`,
`reference/ea-OpenContain.cpp:1405-1436`).

An aircraft in the air that approaches its victim to attack it heads
straight there on a path of two nodes (`computeAttackPath`). The target is
`Weapon::computeApproachTarget`: along the line from the victim to the
aircraft, measured between their bounding circles, at nine tenths of the
weapon's range from the victim. An aircraft that hovers or has wings then
takes the first cell it could claim within range, spiralling out from
that place (`adjustTargetDestination`). A straight path already ending
there stays.

An aircraft inside its weapon's minimum range of its victim backs off:
- It heads out from the victim, halfway between the weapon's ranges plus
  both bounding circles.
- In the air, it goes the way it is facing rather than turning back.
- The place is kept on the map, a cell inside its edges.

A missile subdued by subdual damage is jammed (`projectileNowJammed`). It
shows `JAMMED`, loses its victim, and heads instead for a place scattered
from the victim it tracked, or from its goal position. The scatter is a
whole random number up to `DistanceScatterWhenJammed` on each axis, since
the original passes reals where it takes integers. Other projectiles
ignore being subdued.

A weapon's historic bonus works. Each weapon template keeps its blows,
oldest first. Blows older than the global `HistoricDamageLimit` drop off.
The frames are unsigned, as in the original, so before that many frames
have passed every blow drops off at once. A weapon whose bonus weapon is
not itself counts its blows within the bonus time, and within the bonus
radius (in two dimensions) of this one. With enough, counting this one,
the bonus weapon fires at the place from the source and the list empties.
Otherwise this blow is added to the list. A bonus with no live source
cannot fire: `dealDamageInternal` requires a source and
`createAndFireTempWeapon` loads the temporary weapon from it, so the bonus
fires nothing and the list still clears while the triggering blow's own
damage lands.

A WanderAIUpdate works. Each frame, a wanderer standing still sets off
to a place a whole random 5 to 50 off on each axis, then updates as a
plain AI; it never sleeps. Its machine is the plain AIStateMachine, so
it moves as any unit does. Reaching a waypoint, it chooses uniformly
among all the waypoint's links, including the one just used
(`ALLOW_BACKTRACK`), and leaves the machine's goal at the waypoint
reached.

A held slave flung by its slow death (a Stinger soldier, say) is set
free first, as its SlavedUpdate hears of its slaver's death: it forgets
the slaver and guard point, becomes selectable and is no longer held,
so it flies with its own physics.

A HelicopterSlowDeathBehavior works. It begins as a slow death does,
then picks a frame for its blade to fly off, spirals to the left from
where it faces at its forward speed, spins about itself at its least
spin, and its locomotor lifts gravity less its fall fraction and brakes
no more than allowed. Once its update wakes, until it lands it spins
(the spin ping-ponging between least and most), is pushed along the
spiral (whose speed damps), and on the blade's frame runs the blade's
creation list at the blade bone and a veteran's pilot ejection. It
lands on its highest layer's ground (or in a tree), is held and marked
SPECIAL_DAMAGED, and after its delay runs its blow-up list, leaves its
rubble with its transform and is destroyed. The sound and smoke are the
client's.

A JetSlowDeathBehavior works. A jet not significantly above the terrain,
or held at deck height, runs only its ground-death creation list and is
destroyed; the deck-height status is cleared either way. Airborne, it
begins as a slow death does, records the death frame for its secondary
list, runs its initial list, starts its roll rate and its locomotor's
lift at less than gravity with no turn. Its update rolls (multiplying
the rate), resolves its layer and height with slop for bridges, detects
a tree or the ground and runs its hit-ground list once and starts its
pitch, runs its secondary list once after its delay, then its final
blow-up list and destroys it after the final delay. Its effects and
audio are the client's.

An assault transport follows waypoint and ordinary paths, takes moves
to a position or object, and runs the base `AIAttackMoveToState` for an
attack move. Its machine is the plain `AIStateMachine`; as
its `aiDoCommand` does, any such order from outside the AI first resets
it, forgetting its members (who keep their leave to chase) until its
next update takes its riders on again. It also enters or gets healed
through the base enter path and moves out of allies' way on the base
path. Attacking an object and idling still take the generic base paths
without the transport's reset or `retrieveMembers`, and the transport's
attack-object and designated-target assault state remain unported.

A HiveStructureBody passes damage of its propagated types, from a shooter
still alive, to the slave of its spawner, or else to the rider of its
container nearest the shooter in two dimensions, the first of equals. A
transport, overlord or garrison uses its contained list; a heal, parachute
or other open container uses the objects naming it as their container, in
entry order; a tunnel's or cave's own list is empty. With none to pass it
to, damage of its swallowed types does nothing; otherwise, and with no
shooter, it takes the damage as a structure. A moving crusher's first
overlap gives it a zero-amount `DAMAGE_CRUSH` from the crusher, which it
passes (or swallows) the same way; zero damage changes no health and is
not recorded as the last damage source, but a repulsable crushee still
becomes a repulsor when repulsors are on.

A RebuildHoleExposeDie leaves a hole. A building of an active player
other than the neutral one, not under construction, leaves its hole on
its team, where it stood and facing as it faced, re-registered as big as
the building was, with its name, on the pathfinding map, and with the
data's greatest health (its health kept, then clipped). The hole starts
waiting for a worker, and those attacking the building attack the hole
if the data says so. A RebuildHoleBehavior restarts the wait when its
worker or reconstruction is gone, unmasking itself, and a hurt hole
heals a fraction of its greatest health each frame. When it dies, its
worker and it are destroyed. An AI player adopts a hole left by its lost
building by matching the lost spawner ID, scanning newest-first and
keeping the last match; a captured building skips hole matching, and no
matching hole keeps the rebuild delay. A finished replacement reattaches
to its build-list entry by equivalent template and the hole's reconstructed
building ID. The worker is made when the wait runs out, as above.

An UndeadBody gets a second life. On its first life, health-damaging
damage (healing counts, as retail's check lets it) other than
unresistable that would kill it leaves it a hit point; once taken, it is
fully healed to its second life's greatest health, wears its SECOND_LIFE
armor, and begins one of its applicable slow deaths, rolled by their
probabilities as on a death. A BattleBusSlowDeathBehavior so begun (not
a real death) starts its first death: its start list runs, it idles,
stops, is thrown up (less its shock resistance) and spun on each of its
yaw, pitch and roll axes by a whole random step of -1, 0 or 1 times the
physics data's shock maxima, and its riders take their share of damage.
Past its ground check and on the ground it lands: its landing list runs, it is marked
SECOND_LIFE, idles, stops and is held. Thereafter, left empty, it is
killed (PENALTY, EXTRA_4) once its delay passes without riders, checked
every half second. A real death marks itself so and is the base's.

An opt-in stock-map gate, `crates/logic/tests/skirmish_headless_gate.rs`
(`IRON_DUNES_INSTALL`; optional `IRON_DUNES_HUMAN_FACTION` and
`IRON_DUNES_AI_FACTION`, both default `FactionAmerica`;
`IRON_DUNES_AI_FACTIONS`, a comma list of up to seven factions giving one
computer slot per entry after the human slot; optional `IRON_DUNES_MAP` and
`IRON_DUNES_FRAMES`, default `Tournament Desert` and 900), assembles a
skirmish through `prepare_skirmish_game_sides`, adds the replay observer,
sets
`VICTORY_NOBUILDINGS` at `startNewGame`'s point, places the map objects, runs
the initial partition update and `PlayerList::newMap`, then calls
`frame::update_objects` until the first error, reporting that error and frame
without hard-coding them. Every occupied slot is skirmish-marked
(`reference/ea-GameLogic.cpp:1425-1427`); every occupied computer slot gets an
`AISkirmishPlayer`, while the human gets none; `ForceSkirmishAI` stays false
(`reference/ea-AI.cpp:927`), so the map's civilians keep their own types
(`reference/ea-Player.cpp:768-787`). `IRON_DUNES_AI_FACTIONS` makes the slots
mutual enemies in their own free-for-all teams
(`reference/ea-GameLogic.cpp:1356-1392`); the first two slots keep fixed start
positions 0 and 1, and each later slot takes the free map-cache start spot
farthest from every taken spot, as `populateRandomStartPosition`'s
unplaced-team branch does (`reference/ea-GameLogic.cpp:944-1039`), with too
few start positions an error rather than a panic. The full gate requires every
occupied slot to place a starting building and fails rather than passing
without advancing frames. `crates/logic/tests/ai_skirmish/skirmish_gate_maps.rs` runs the setup-only path for
`Tournament Desert`, `Eastern Everglades`, `Mountain Guns`, `Rocky Rampage` and
`Hovercraft`, checks those per-map player types plus `Tournament Desert`'s one
campaign civilian, and reports `Hovercraft`'s missing `Player_1_Start` as a
skip. A four-player free-for-all with US, China and GLA AIs runs 20,000 frames
with no stop on Golden Oasis, Fallen Empire and Homeland Alliance.

An opt-in stock campaign gate, `crates/logic/tests/scripts/campaign_headless_gate.rs`
(`IRON_DUNES_INSTALL`; optional `IRON_DUNES_CAMPAIGN_MAP` default `MD_USA01`,
`IRON_DUNES_FRAMES` default 900, `IRON_DUNES_DIFFICULTY` `easy`, `normal` or
`hard` (or 0, 1 and 2) default `normal`, and `IRON_DUNES_CHALLENGE_GENERAL`
for a `GC_` map), loads a campaign or General's Challenge `.map` from the
archives and runs `game_logic::start_campaign_game`, or
`start_challenge_game` for a `GC_` map: the observer side and
team, `validate_sides`,
`TeamFactory::reset`, `PlayerList::new_game`, the script engine and
`VICTORY_NOBUILDINGS`. It then performs the terrain and art setup, places the
map objects, runs the initial partition update and `PlayerList::newMap`, and
advances `frame::update_objects` with no player input until the first stop. A
`GC_` map or a mission of a challenge campaign uses retail's challenge path:
the challenge game info has only slot 0 occupied, by the local human general
(`ChallengeMenu.cpp:186-196`), so `isSkirmishOrSkirmishReplay` stays false
and `prepare_for_mp_or_skirmish` is not called
(`reference/ea-GameLogic.cpp:1228-1242,1313-1316`); the map's authored
opponent general sides, teams and scripts stay as loaded. The gate draws the
slot's color from `MultiplayerSettings` and its start position from the map
cache as `populateRandomSideAndColor` and `populateRandomStartPosition` do,
builds the `player0` dictionary without a `playerIsSkirmish` mark, calls
`start_challenge_game`, places initial network buildings only for that
occupied slot, and after `newMap` applies `apply_challenge_relationships`. It prints one
`campaign outcome` line with the map, first stop and frame, frames run,
local-player defeat, single-alliance victory, script `VICTORY`/`DEFEAT` state
and the loaded script/action/condition inventory, plus local-defeat and
script-`DEFEAT` diagnostics, then fails on that stop rather than accepting it.
All 15 `MD_` campaign maps and all 9 `GC_` maps run 9,000 frames at normal
difficulty with no stop. `MD_CHI04`'s idle defeat and `MD_GLA04`'s idle
victory are authored map-script outcomes, not port gaps.
The difficulty
is recorded in `CampaignManager::current_difficulty` and printed because the
ported logic does not consume it yet; script execution counters are not
exposed.

A reusable headless scenario core, `crates/port-tools/src/headless.rs`,
performs the same two-slot America skirmish assembly: the startup INI CRC
files (with the upgrade center initialized before `Default\Upgrade.ini`),
the command-button/set overrides and `Data\Scripts\SkirmishScripts.scb`, a
stock map selected from the archives, `LogicalMap`/`TerrainLogic`/
`WorldHeightMap`, `prepare_skirmish_game_sides`, the replay observer,
`VICTORY_NOBUILDINGS`, terrain and art, `script_engine::new_map_for_players`
for the staged sides, map and starting-network object placement, the initial
partition update and `PlayerList::newMap`. `ScenarioOptions` names the map,
seed, warm-up frames simulated without the callback, and callback frames;
`run_scenario` calls the callback with the live object list and context
immediately before each `frame::update_objects`, returns a callback error
unchanged, and records the first partition, `ai_player::new_map` or
object-update error in `ScenarioSummary.stop`. `stock_maps` lists sorted
unique `.map` archive names and `find_stock_map` selects the first
case-insensitive substring match, defaulting to `IRON_DUNES_MAP` and then
`Tournament Desert` when no map is named. Both search the Zero Hour
directory's archives in `_stricmp` order before the base game's, with the
first archive winning, matching the engine's mount order; the tool never
writes into an installation. A missing starting waypoint leaves that slot
without a starting building instead of reproducing the gate's assertion. The
crate declares `ai_crc` and `crc_report` companion modules whose files are
absent from this tree, so `oxide-hour-tools` does not build until they land.

On the stock maps, 170 run the first three frames of their objects' and players'
updates, including `startNewGame`'s last partition update and `newMap`. The
none stop any more. Collisions shove, topple, fire a collide weapon whose
object meets its statuses, or note what they touch; on these frames no weapon
collide meets its statuses and no mine is set off. Tunnel defenders, starting on frame
1 in their tunnels' footprints, whose cells have no zone until the
zones are calculated again on frame 2, find no path and take the
closest one out. On the way, hovering and flying units
lift toward their preferred heights, workers idle as dozers, supply
trucks and Chinooks turn idle, stealthy units stealth, hurt computer
units look for heal pads, bone effects start their timers, objects
without AI that overlap are pushed apart, idle deploying units stay
packed, delivery aircraft wait, healers with no one to heal sleep, demo
traps scan, radars extend, floating objects ride the water, damaged
objects' continuous weapons and Spectre deployments wait, lookouts find
no enemy near, stealth detectors find no one, bridges stand, spawners
set their slaves' times, angry mobs bud their first members (who move
off where they stand), Stinger sites put their soldiers on their spawn
points, tunnel networks put their first defender out at their exits to
follow the path away, trains find their tracks and hitch their
carriages and start off, railed transports head for their paths' closest ends, carriers park their jets on their decks, troop crawlers and listening outposts take in their riders,
empty tunnels, transports, Helixes, assault transports and countermeasures wait,
animation-steered units take their turns' conditions, strategy centers
wait with no battle plan,
and hordes gather (3 units are in one by frame 1, most horde modules
first counting later in the first second).
No repulsor is in range of any unit as the maps start. The pathfinder
classifies the cells of 167 maps (11,859,132 clear, 3,409,041 cliff,
2,027,262 water, 709,495 obstacle, 31,494 blocked by a bridge, 18,360
impassable and 1,877 rubble), and the 219 bridges' layers (80,798 clear,
30,947 blocking the bridge, 107,534 off it), with 6,045 ground cells
leading onto them; it zones 151 maps;
the busiest uses 29,515 of the 30,000 cell infos. Of the 11,762 AI
modules, 10,302 start with a current locomotor and 966 with none; the
494 on the three water grid maps are unknown. 71 module types are due on
frame 1 across the maps, most often physics (11,177), the AI (10,886),
the weapon status helper (10,673) and garrisons (8,994).

Round 028. Units attack a bridge through its two attack points, inset half
the bridge's width from its ends: range checks, goal positions and attack
paths use the nearer point in 2D, turrets aim at the nearer point in 3D, a
contact weapon needs a collision, and a shot at a bridge uses the undersized
minimum range while damaging the bridge itself. `StructureCollapseUpdate`
runs its initial, burst and final phases with the height following gravity;
an `InternetHackContain` dies as a transport contain does. An upgradable
`GenerateMinefieldBehavior` field replaces its mines with the EMP mines on
`Upgrade_ChinaEMPMines`; other fields ignore it. A garrison rider leaving an
enclosing garrison exits at the container, one leaving a non-enclosing
garrison keeps its station's x and y and drops to the ground, and a
transport rider on a bridge exits on the container's layer. Deleting a
structure runs its on-delete cleanup: an executed `PowerPlantUpgrade`
removes its power bonus, neutron missiles delete with an empty callback.
Black Lotus steals the hard-coded 1,000 (not the effect value), never more
than the target player has, after the stock preparation; a target gone or
stealthed and undetected before the trigger gives nothing. Construction adds
the scaffold condition and suppresses damage conditions, awaiting
construction at zero; sold objects keep theirs. `StructureToppleUpdate`'s
falling update is ported; the other unported special-ability kinds still
stop by name.

Round 030 ports more of the AI, death, production and scripting without
claiming a new milestone: team generic hooks (computer players only), a
`VICTORY_NOBUILDINGS` elimination pass with the player presence queries and
`Player::killPlayer`, queue-head cancellation of a disallowed unit,
`compute_attack_path`'s victimless fixed-position search, `StructureToppleUpdate`'s
die side and `UpgradeDie`, parking-place exit accessors, the team status,
skill-point and supply-truck script actions, the science and command-button
script conditions, a deploy-style position attack's range, a garrisoned
rider's position fire point, directional radius damage, and the Helix napalm
bomb with persistent preparation. The remaining limitations are the ones
listed in `COMPATIBILITY.md`.

Round 031 ports more of the skirmish setup, AI, aircraft, containers and
minefields without claiming a new milestone: the skirmish side preparation
and standard scripts (staged, not called by `startNewGame`), skirmish
build-list adoption through `newMap`, the uncalled skirmish power-plant
choice, temporary attack moves, missile garrison clearance, the four
locomotor height behaviors, aircraft paths that ignore a combat drop's
target (the drop's first path still jogs), Chinook passenger attacks,
rappel layers over rubble bridges, heal-pad ejection on defection,
rectangular box minefields, and stealth over open-container riders. The
remaining limitations are the ones listed above.
