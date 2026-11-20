# Pathfinding

The pathfinder: cells, layers, searches, path patching and the port-only
speed-ups that keep results identical.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 31

`Pathfinder::getMoveAwayFromPath` allocates the start cell's info with
the half-cell-shifted start index, but `PathfindCell::allocateInfo` keeps
an existing info and its coordinates (`reference/ea-AIPathfind.cpp:1283-1290`,
`:10215-10256`), so the shifted index applies only to a newly allocated
info. With both, the corpus replays match their recorded CRCs through:
Kana 1000, `00-03-45` and `05-01-50` 900, `00-31-22` 1100, `00-41-30`,
`15-07-24` and `18-13-02` 800, `12-11-35` 700, `366648` 1300 and
`!Golden Replay #1` 1500.

### Note 38

The retail build defines `INFANTRY_MOVES_THROUGH_INFANTRY`
(`reference/ea-AIPathfind.h:51`), so `AIUpdateInterface::blockedBy`
never reports one infantry unit as blocked by another
(`reference/ea-AIUpdate.cpp:1332-1340`); the crossing dot test in the
`#else` branch is not compiled. `blockedBy` also returns false when the
other unit's AI is in its dead state. A collision-state oracle shows
retail returning unblocked for every logged infantry pair. With this,
`05-01-50` matches its recorded CRCs through frame 3100, `18-13-02`
through 2500, `12-11-35` through 2300, `00-03-45` through 2000,
`00-31-22` through 1900 and `15-07-24` through 1700.

### Note 61

`Pathfinder::adjustCoordToCell` takes the cell's height from
`TerrainLogic::getLayerHeight` with its default `clip = true`
(`ea-AIPathfind.cpp` 8960-8969), which only uses a bridge whose
`isPointOnBridge` contains the point (`ea-W3DTerrainLogic.cpp` 321-349,
`ea-TerrainLogic.cpp` 1671-1684). A path cell on a bridge layer but
outside the bridge's footprint therefore has the ground height. Kana's
frames 491 and 2445 then match the oracle's path point for object 332.

### Note 121

Zero Hour's `Pathfinder::moveAllies` leaves alone an ally that is
attacking (its machine `isInAttackState`) or busy, as well as one
moving or using an ability, so another unit's path does not push an
attacking tunnel defender out of its way. 00-03-45's defender 464
stepped aside mid-fire at frame 4373; the replay now matches its
recorded CRCs through frame 4400.

### Note 137

`Pathfinder::internalFindPath`'s wall-layer exits (`LAYER_WALL` with
zone 0 at the start or the goal) return without releasing the goal
and start cells' infos. Those infos stay out of the 30000-info pool,
as in retail; the community's fixed pathfinding releases them.

### Note 138

`PathfindCellInfo::m_costSoFar` and `m_totalCost` are `UnsignedShort`.
A search adds its costs in `UnsignedInt` but stores them wrapped to 16
bits, so a search whose costs pass 65535 wraps them and the cell
sorts to the open list's head. Replay 12-11-35 frame 4665 (a 12658-cell
search, against 14659 unwrapped) depends on it.

### Note 151

`groundCellsCallback` measures each line cell's width on that cell's
own layer. A group's ground-path line walked from a bridge deck
reads the ground beyond the deck's end, so a narrow bank cell stops
the line and the search takes its own diagonal. That moves the path's
nodes and every marcher's formation waypoint (Kana, frame 6877).

### Note 154

`Pathfinder::adjustDestination` with a group destination that
finds no cell close enough by path cost adjusts again as for a lone
unit. Without that fallback a group member kept its raw destination,
whose goal cells overlapped an ally's. The ally then failed
`checkDestination` and searched for its closest path instead
(00-03-45, frame 5697). `tightenPathCallback` also seeds each
`checkForAdjust` with the last destination it found.

### Note 180

`Pathfinder::moveAllies` reads the cells around each path node on that
node's own layer (`getCell(node->getLayer(), i, j)`,
`ea-AIPathfind.cpp:10143`). A unit standing on a bridge deck is
marked on the bridge layer's cells, so an ally whose path crosses the
deck tells it to move out of the way there as on the ground. The port
read only the ground layer's cells, found nobody on a bridge and moved
no one. In `00-31-22` at frame 7312 Battlemaster 976's attack path ran
along a bridge past the idle Battlemaster 999. Retail moved 999 aside,
a 17-cell move-away search, so it started moving at frame 7314; the
port left it standing. The replay's first recorded mismatch moves from
7400 to 8000.

### Note 195

`Pathfinder::findGroundPath` measures each neighbour's width on the
neighbour's own layer: `clearCellForDiameter(crusher, x, y,
newCell->getLayer(), pathDiameter)`
(`reference/community-AIPathfind.cpp:3496`,
`reference/ea-AIPathfind.cpp:7232`). The port passed the parent
cell's layer. That made no difference on one layer, but a step from a
bridge's layer to a ground cell outside the deck's footprint was
measured on the deck's cells, where retail reads the ground's,
including the bridge-impassable ground under the deck. In 00-31-22,
frame 9009's group ground path (`AIGroup::friend_moveVehicleToPos`)
left the layer-4 bridge at (1550.5, 1250.5) in retail and at
(1550.5, 1270.5) in the port. `friend_moveVehicleToPos` offsets each
column goal by 10 along the corner normal of the neighbouring nodes,
so Gattling Tank 1345's goal turned by about 0.0006 rad, and the quick
path it took there at update 9739 gave it a different transform from
CRC frame 9740. 00-31-22's first recorded mismatch moves from 9800 to
9900; the other replays are unchanged.

### Note 283

Patched path start cell. `Pathfinder::patchPath`
(reference/ea-AIPathfind.cpp:10394-10414) shifts the start cell of a
unit between cells a cell east (it adds the half cell to x twice, never
to y) and passes it to `allocateInfo` for the cell the unit stands on.
`allocateInfo` only gives a *new* info those coordinates; a cell that
already has an info keeps its own. A ground unit's own position is
marked on the cell it stands on, so in practice the search starts from
that cell. The port always searched from the shifted cell. The
move-away search already had this rule (c1fa280); `patch_path` now has
it too. Evidence (Golden, window bgold-rng53100): tunnel defender 12997
is blocked and stuck at 53122 and patches its path. Retail's patched
path steps from the unit straight to the old path's diagonal cell
(3290.5, 2840.5) (the `computePointOnPath` dump has 5 segments). The
port's went around through (3300.5, 2860.5) and (3290.5, 2850.5) (7
segments), so the unit turned the other way and its transform split at
53126. Change: `pathfind::search::patch_path` sets the start alias only
when the parent cell had no info. Regression test:
`crates/logic/tests/movement/patch_path_start_cell.rs` (fails without the fix
with the same one-cell detour). First mismatch: Golden 53200 (recorded
53235) → 55200 (recorded 55234). 366648 (13501 frames) and 00-03-45
(20866) still complete.

### Note 304

Locomotor choice on bridges: `chooseBestLocomotorForPosition` reads
`getCell(layer,x,y)` (AIPathfind.cpp:1038-1048). `valid_surfaces_at`
now takes the layer, and the callers pass the object's layer (ground
for object creation). Test: `pathfind::search`
`the_locomotor_surfaces_on_a_bridge_are_the_decks`.

### Note 314

**e4 11355: `Path::updateLastNode` takes the new point's layer.**
ea-AIPathfind.cpp:452-458: the last node gets the layer from
`getLayerForDestination`. The port kept the old layer, so the chase
path's end on bridge layer 4 was read as ground (findAttackPath cell
compare). The fix is in path.rs `update_last_node(pos, layer)`, with
callers in chase.rs (contact weapon) and ai/moving/path.rs (ultra accurate).
Test: path.rs `the_last_node_takes_the_layer_of_its_new_point`. e4 now
diverges at 15425 (was 11355).

### Note 427

The pathfinder's logical extent is the active boundary's.
`processPathfindQueue` takes `TheTerrainLogic->getExtent`, which is
`m_boundaries[m_activeBoundary]`, the one MAP_SWITCH_BORDER selects; the
port read the first boundary, so `checkForAdjust` snapped MD_USA04's
intro C130s to another goal (60 -> 300). Test:
`pathfind_logical_extent.rs`.

### Note 436

A structure's footprint reads its cached height above its own layer.
`Pathfinder::classifyObjectFootprint` (`AIPathfind.cpp:526`) skips a
structure "up in the air" by `getHeightAboveTerrain()`, which is
`Object::calculateHeightAboveTerrain` (height above `getLayerHeight`
on the object's own layer), cached in `m_cachedAltitudeAboveTerrain`
until the object moves (note 284). The port measured z less the
ground afresh, so the cache was never filled and a structure on a
wall layer was measured against the ground. Add and remove now read
`ai::height_above_terrain`. ShockWave crafted a3 (sw15craft): Stinger
site 522, stamped at 1132, kept height 0 when a neighbour's
`flattenTerrain` lowered the ground by 3.6 at 2112, so at 22341
`findAttackPath` (`AIPathfind.cpp:7036`) checked the view (616
cells) where the port skipped it (a3-defcon-ffa6 22341 -> match).
Test: `gla_sneak_attack_ocl_structure::a_structure_keeps_the_height_its_footprint_cached_when_the_ground_drops`.

### Note 460

A path cost out of cell infos leaves its lists.
`Pathfinder::checkPathCost` (AIPathfind.cpp 8596-8600) returns
`cellCount` when `allocateInfo` fails with the pool nearly empty,
without `cleanOpenAndClosedLists()`. The next search starts fresh
lists and the orphaned cells keep their infos, so a later
`releaseInfo` refuses them (cells still flagged open or closed).
The port cleaned the lists there, freed those infos and so ran the
pool dry later than retail; crafted sw16craft b7-deathvalley-air-4v4
diverged at 19856 over four goal-cell infos of a GLA Terrorist.
`check_path_cost` now returns without cleaning. Test:
`pathfind::search::tests::a_path_cost_out_of_cell_infos_leaves_its_
lists`. `patch_path`'s own case (a candidate goal whose `allocateInfo`
fails, where `patchPath` returns NULL with the start cell left on
the open list) was fixed afterwards in c2db6d53 and follows retail.
The hierarchical search's
allocate-failure cleanups have no counterpart in the source
(7560-7662), which ignores the result.

### Note 494

An open list joined to a stale search is walked, not indexed.
The port places cells on the open list from an index of cost runs,
not by the retail walk of putOnSortedOpenList
(AIPathfind.cpp:1511-1559). A search that runs out of cell infos
leaves its cells linked (note 460), and a later search can remove
such a cell from the open list, joining its list to the old chain.
The index then described only the new search's cells, so cells were
placed where the retail walk never reaches. The port now marks the
runs stale when a cell leaves the list without having been put on
it since the last clear, and uses the original walk until the next
clear. The oracle is the community build. sw16craft b7: first
mismatch moves from frame 21525 to 21541.

### Note 495

Cell infos are a pool; the open list walk is the community build's.
Retail draws PathfindCellInfos from a fixed pool (s_infoArray,
s_firstFree; AIPathfind.cpp:1105-1197) and its lists hold pointers
to infos. The port linked cells by map index, so a stale link to a
cell whose info had gone panicked in unlink; sw16craft b7 ended
after frame 23069. The port now models the pool, LIFO free list and
slot reuse, saved with the snapshot. The oracle is the community
build, whose forwardInsertionSortRetailCompatible stops after 5000
cells, clears m_nextOpen when the next info's cell has no info, and
ends on a null m_cell. Its putOnClosedList skips a closed head with
no info. The port does all of these. The community crash-fixed
pathfinder fallback (forceCleanCells, s_useFixedPathfinding) is
note 496's. The b7 first mismatch stays at frame 21541, but the
port no longer panics at 23069.

### Note 496

The pathfinder takes the community's crash-fixed pathfinding.
The oracle (the GeneralsGameCode vc6 rng build) is built with
`RETAIL_COMPATIBLE_PATHFINDING` and `RETAIL_COMPATIBLE_PATHFINDING_ALLOCATION`
(community `GameDefines.h:138-143`). It runs retail's pathfinding until a
search reaches a state where retail would dereference a cell without a
`PathfindCellInfo`. Then it sets `s_useFixedPathfinding` for the rest of the
map, runs `Pathfinder::forceCleanCells` (community `AIPathfind.cpp:116-145`),
prints "A pathfinding crash was prevented at frame N, now switching to the
crash fixed pathfinding.", shows it in game and plays `AllCheerSound`.
`Pathfinder::reset` clears the flags. Neither flag is saved or CRC'd.

The detection points:
- `releaseOpenList`/`releaseClosedList` reach a listed cell without an info.
  They set `s_forceCleanCells` and return, and `cleanOpenAndClosedLists`
  cleans once the list is let go (community `PathfindCell.cpp:686-740`,
  `AIPathfind.cpp:1105-1135`).
- `checkPathCost` finds an open-list head without an info before an
  insertion (`AIPathfind.cpp:4808-4818`).
- `prependCells` reaches a start without an info through a dangling parent.
  It ends the path at the cell before (`AIPathfind.cpp:5311-5339`).
- The hierarchical search runs out of infos for a bridge's end cells
  (`AIPathfind.cpp:3860-4024`).

The cleanup takes every info but the pool's last off its lists
(`forceCleanPathFindCellInfos` stops at `CELL_INFOS_TO_ALLOCATE - 1`) and
empties both lists. Then each ground cell, row by row (y outer), clears an
obstacle that got no info (`isObstructionInvalid`) and gives back its info
if it can. The release order sets the free list's order.

In fixed mode:
- `startPathfind` leaves the start off the open list, and the search puts
  it there with `putOnSortedOpenList`.
- The insertion sorts have no 5000-cell cap and cut no links.
  `forwardInsertionSort` and `reverseInsertionSort` place a cell after the
  last that costs no more. The port keeps its cost runs and does not keep
  `m_tail`.
- `releaseInfo` clears `m_pathParent` first.
- Every search cleans its lists before giving back the start's and the
  goal's infos.
- Obstacles and `m_blockedByAlly` are read from the cell itself (community
  `PathfindCell.cpp:100-480, 800-860`), and `setTypeAsObstacle` takes no
  info.

The cell always keeps its own obstacle, even with the retail pathfinding.
The port keeps that copy in `PathfindCell::own`, as bytes so the cell stays
64 bytes (`Movement::ally_fixed_count` is 16 bits for room). Two retail-mode
details of the community build are also ported:
- `releaseOpenList` clears only `m_open` and `releaseClosedList` only
  `m_closed`. The port cleared both, so a cell on both lists gave back its
  info early.
- `costSoFar` counts no turn when the parent's parent has no info
  (`PathfindCell.cpp:913-920`).

Port-only behaviour. Where both builds would crash, the port does not panic:
- A search's open-list head without an info switches (or, already switched,
  drops the list) and ends the search.
- An insertion into a list whose head has no info takes the list as empty.
- A release walk that is already switched stops at a cell without an info.

The world chunk is version 3. It adds the two flags and each cell's own
obstacle and blocked bit, ground cells first, then the layers'. A version 2
save takes its cells' obstacles from their infos, so an obstacle that got no
info is lost.

sw16craft b7-deathvalley-air-4v4 used to diverge at frame 21541. The
release-flag fix accounts for that; restoring the old clear-both makes
21541 return. Its next stop was a panic in `put_on_closed_list` at 29974.
Now b7 switches at frame 29129, the oracle's frame, and matches every frame
to the end (35000/35000). The game window does not show the message yet:
the frame's end prints it to stderr and raises the cheer sound
(`FxEvent::MiscSoundAt`). Note 498 now shows it in game.

_Later: note 498 replaces this note's stderr-only print with an in-game message._

### Note 527

Busy 8-player ShockWave games: a per-search clear-width cache for ground path
searches, and the LAN loop's frame-rate sample counts client plus logic time.
Patch: forkPERF13.patch (7dad0010).

- Skirmish AI `SKIRMISH_MOVE_TO_APPROACH_PATH` (action 249) finds a ground
  path with diameter 6, and `clearCellForDiameter` was recomputed for the same
  cells from every neighbour and in the optimiser (40-85 ms in one action). A
  per-search memo (`ClearMemo` in `MovementMemo`, never saved, compares equal)
  now keeps each cell's answer, plus a direct-index read for ground squares
  inside the map. It is valid because a search changes no cell kind, flag,
  standing unit or object; a debug build asserts every cached answer against
  a fresh walk. Results are identical: every-frame CRC md5s match on all 10
  stock corpus replays and ShockWave sw20craft e1-e8. Frames over 33 ms on
  sw12craft x1-twilight-ffa8 (20000 frames) fell 30 to 15, max 170 to 77 ms,
  and on sw17craft c4-twilight-ffa8 38 to 17.
- Behaviour fix (LAN only): `run_lan_game_with` fed the client callback's time
  and the logic frame's time into the busy-time average as two samples, so it
  averaged (L+C)/2 and the display fps reported to the run-ahead round was
  about twice what the machine could sustain. A peer slowed by busy frames or
  a slow client never pulled the frame rate down, and the others hit lockstep
  waits and pacing restarts. Each sample is now client plus logic, as one
  retail `GameEngine::update` is. Found from an 8-player playtest slowdown.
  `lan-soak --client-cost P:MS` (new) makes one peer's client spend that long
  per frame. 2 peers, `--display-fps auto`, `--client-cost 1:45`, 2400
  frames: before, the rate stayed at 30, peer 0 had 1755 slowed frames, peer
  1's clock restarted 800 times and commands waited 0.3 s; after, the rate
  adapts to 22-24, 370 and 48 slowed frames, 315 restarts and no waits.
- New profiling aid `OXIDE_HOUR_FRAME_PROFILE=MS` (per-phase times of slow
  frames) and `oxide-hour-viewer draw-check` with `OXIDE_HOUR_CLIENT_PROFILE=1`;
  both only read the clock. No simulation result changes.

### Note 529

Cheaper ground path searches (port-only, results identical).
Patch: forkPERF14.patch (709f09e0).

- The line walk toward the goal takes a fast step (`line_step_known`) when the
  generation's verdicts may be read: a STOP verdict ends the walk, and a PASS
  cell already on a list at no more than the step's cost only has its
  blocked-by-ally mark cleared, as `examine_cell_on_line` does. The cell-info
  pool's free-list links move to a separate array (`InfoPool::next_free`,
  derived data rebuilt when it does not cover the released infos). The
  neighbour loop reads the zone-block passable flag after the on-list and
  diagonal checks. Debug builds assert each fast verdict and the free list.
- Snapshot: the free-list cache is cleared on save and load. This also fixes a
  stale cache left by a load into a live pathfinder, where a stale `(slot,
  next)` matching the loaded head could give a wrong successor.
- Numbers: total time in searches over 3,000 cells on x1-twilight-ffa8 to frame
  6000 fell 2017 ms to 1315 ms (about 0.65), identical CRC md5. Full replays
  (loaded machine): x1 frames over 33 ms 40 to 38, max 84 to 63 ms; c4 724 to
  495, max 130 to 100 ms. Every-frame CRC md5s are identical on the 10 stock
  corpus replays, sw20craft and sw23craft.

### Note 532

The group ground path search checks the line to the goal cell by cell
(forkPERF15; port-only, results identical).

- `findGroundPath` walks the line from each popped cell to the goal with
  `iterateCellsAlongLine` and stops at the first cell already listed or too
  narrow, as retail does. The port had collected the whole line into a `Vec`
  first, costing the full line length (hundreds of cells on an 8-player map)
  plus an allocation per pop. `find_ground_path_unmemoized` now steps a
  `LineWalk` and examines each place as reached. Cells, order and results are
  unchanged; every-frame CRC counts and md5s are identical on 28 replays.
- x1-twilight-ffa8: worst frame 74 ms to 31 ms, frames over 33 ms 12 to 0;
  c4-twilight-ffa8: worst 56 ms to 39 ms, frames over 33 ms 8 to 2.
