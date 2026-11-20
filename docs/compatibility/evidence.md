# Evidence and open measurements

Part of the [compatibility notes](../COMPATIBILITY.md).

## Evidence and limitations

The committed fixtures contain 2,656 complete integer transitions from
extracted C++ functions: six seeded sequences, bounded integers, equal bounds,
full-range and reversed bounds, and manually constructed carry/rollover states;
and 2,080 float transitions over the ranges the object modules use, empty and
reversed widths, and raw values that round up to 2^32. Both upstream
references agree with the community retail flag enabled. Rust tests compare
results and all six state words. Tests also cover initialization and separation
of presentation streams.

These tests do not execute either full C++ engine or the retail binary. They do
not prove whole-game parity, old replay compatibility, multiplayer protocol
compatibility, save compatibility, or identical floating-point behavior. The
BIG reader and file resolution have been run against a local Steam 1.04
installation (Zero Hour folder, base game in its `ZH_Generals` subfolder): all
36 archives opened, and of 40,347 directory records only PatchZH.big's empty
`Data\*` record fails to resolve by its own name, as finding 4 predicts. No
installation data is committed.

Observations from that installation, all following from the rules above:

- The installation still contains the stale `Data\INI\INIZH.big` (99
  entries). Retail deletes it before loading (file-system finding 7); had it
  loaded, it would sort before the root `INIZH.big` and supply the INI files
  they share. The retail INI CRC checkpoints confirm it must not load.
- The first pass recurses into `ZH_Generals` and mounts the base archives
  after the Zero Hour ones; the `InstallPath` pass then mounts them again and
  they supply nothing new. This matches the original whenever `InstallPath`
  points inside the Zero Hour folder.
- Loose files exist under `Data\` (for example cursors) but none shadow an
  archived name.

## Required future parity measurements

- Deterministic command order, object IDs, update scheduling, and RNG call order.
- Original 30 simulation frames per second (`Common/GameCommon.h`); rendering
  cadence must not drive simulation. Avoid accumulating a rounded 33 ms tick.
- Original INI inheritance, duplicates, defaults, case rules, and file priority.
- Name key allocation order: retail `m_nextID` is 2,265 after the Object
  directory.
- Movement/pathfinding tie-breaking, collision, targeting, projectile timing,
  damage, economy, build queues, upgrades, scripts, AI, and victory conditions.
- Snapshot field order, byte order, checksum algorithm, and serialized versions.
- Reference replay command streams and per-frame state comparisons; compare
  original CRCs only after their serialized input and algorithm are matched.
- Visual captures and audio-event traces for the same camera and scenario.

Architecture changes such as unordered hash iteration, parallel object updates,
generic physics, or replacement navigation algorithms must not silently alter
simulation order or outcomes.
