# Compatibility contract

## Baseline

Target stock Zero Hour 1.04 first, using EA's `GeneralsMD` tree as the source
reference. The published source also contains later integration work, so it
cannot alone certify retail equivalence. Establish a local retail executable,
asset hashes, patch version, language, maps, and replay corpus as the eventual
behavioral reference. Do not treat unpinned community main as the specification.
See `reference/sources.json` for the two exact revisions inspected.

Original gameplay quirks remain unless an explicit compatibility decision says
otherwise. Memory safety and input bounds checks may differ for malformed input;
record such differences. Balance changes and gameplay fixes belong in a future,
separately versioned ruleset. There is no community gameplay mode implemented yet.

## Findings from both RandomValue.cpp implementations

1. The generator uses six 32-bit words and wrapping addition. Its `ADC` macro
   reuses `ax` for both input and output. In later additions, the carry test reads
   the already assigned `ax`; replacing it with an ideal mathematical
   add-with-carry changes behavior. The Rust port preserves macro semantics.
2. Original integer calls with equal bounds consume randomness. Community
   `GetGameLogicRandomValue` preserves this under `RETAIL_COMPATIBLE_CRC`, while
   its non-retail path and client/audio methods skip consumption. This port uses
   original mapping for all streams.
3. A wrapped integer range width of zero returns the upper bound without
   advancing state. This includes the full signed 32-bit range. The Rust code
   makes wrapping explicit. The host C++ harness uses `-fwrapv` for the original
   signed arithmetic; that is an intentional model of Win32 behavior.
4. Logic, client, and audio must use independent states. Never borrow simulation
   randomness for visual effects or sound variation.
5. Float mapping remains unported. Source expression agreement is insufficient
   to certify historical x87 rounding, intermediate precision, or instruction
   selection. Test raw float bit patterns against the target executable before
   promising replay determinism.

## Evidence and limitations

The committed fixture contains 2,656 complete transitions from extracted C++
functions: six seeded sequences, bounded integers, equal bounds, full-range and
reversed bounds, and manually constructed carry/rollover states. Both upstream
references agree with the community retail flag enabled. Rust tests compare
results and all six state words. Tests also cover initialization and separation
of presentation streams.

These tests do not execute either full C++ engine or the retail binary. They do
not prove whole-game parity, old replay compatibility, multiplayer protocol
compatibility, save compatibility, or identical floating-point behavior. No
licensed game installation was inspected during setup.

## Required future parity measurements

- Deterministic command order, object IDs, update scheduling, and RNG call order.
- Original 30 simulation frames per second (`Common/GameCommon.h`); rendering
  cadence must not drive simulation. Avoid accumulating a rounded 33 ms tick.
- Original INI inheritance, duplicates, defaults, case rules, and file priority.
- Movement/pathfinding tie-breaking, collision, targeting, projectile timing,
  damage, economy, build queues, upgrades, scripts, AI, and victory conditions.
- Snapshot field order, byte order, checksum algorithm, and serialized versions.
- Reference replay command streams and per-frame state comparisons; compare
  original CRCs only after their serialized input and algorithm are matched.
- Visual captures and audio-event traces for the same camera and scenario.

Architecture changes such as unordered hash iteration, parallel object updates,
generic physics, or replacement navigation algorithms must not silently alter
simulation order or outcomes.
