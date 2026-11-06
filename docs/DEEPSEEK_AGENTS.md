# DeepSeek workers supervised by Codex

Repository: https://github.com/colecturner/iron-dunes.git

The launcher uses the locally installed DeepSeek Harness 0.2.1-rc.5, its
`deepseek-account` sign-in, and `deepseek-flash` with high reasoning effort.
That harness's model catalog names this model DeepSeek-V4.1-Flash. This is a
provider alias, not an immutable version pin. Codex remains the supervisor;
workers are external harness processes, not Codex's built-in subagents.

Run from this checkout:

```sh
python3 tools/deepseek_agent.py --check
python3 tools/deepseek_agent.py 'Read the porting plan and suggest one bounded next task. Do not edit.'
python3 tools/deepseek_agent.py --session-id session-RETURNED-ID 'Continue the review.'
```

`--check` composes configuration without calling the model. Normal calls emit
JSON events including the session ID and final result. Omit the task or pass
`-` to supply a longer assignment on stdin. Sessions and local configuration
live under the ignored `.deepseek/` directory. Account credentials remain in
the existing home-directory store. No API key is embedded in project files.
The launcher locates the pinned npm-cached installation; if it moves, set
`IRON_DUNES_DSH_PACKAGE` to the directory containing that version's package.json.

Workers default to the harness's read-only sandbox. Add `--write` only for an
assigned implementation task with explicit files and acceptance checks; this
uses the harness's workspace-write policy and retains its approval behavior.
The one final validator also needs `--write` to build, run the full suite and
write logs under `.deepseek/`, but must not edit source while doing so: send a
source fix back to a focused implementation worker. The host environment must
support the harness sandbox. A blocked operation or account refresh may need
host approval; do not bypass sandbox failures.

## Batch workflow

`python3 tools/deepseek_batch.py .deepseek/batches/<name> [task ...]` runs a
batch's `tasks.json` (objects with `name`, `prompt`, `write`, optional `cwd`
worktree, `timeout` and `session`) up to 18 at a time and collects
`submissions.json`. A task with a `cwd` worktree uses that checkout's launcher
and build directory; isolated waves live in `.deepseek/worktrees/`.

The supervisor (Codex or Claude) sets each milestone, the compatibility decisions and the final review; it
does not need to poll workers step by step. A batch may run up to 18
DeepSeek-V4.1-Flash workers: bounded implementation tasks, independent source
reviewers and exactly one final validator. Every concurrent writer owns a
disjoint set of files; readers do not edit. Batch assignments and reports live
under the ignored `.deepseek/batches/<batch>/` directory (`submissions.json`
plus event logs) and persist as the handoff record, but a worker's report is not
proof: the supervisor reviews the diff and the final validator runs the full checks.

For each assignment include the objective, relevant upstream symbols, owned
files, untouched existing edits, required tests and expected report. Ask for
files changed, behavioral evidence, tests run and unresolved differences. Use
concurrent read-only workers for research; serialize edits sharing files. Do
not launch open-ended implementation loops or automatically commit or push.
Workers report missing tooling instead of installing their own.

Start the continuation by reviewing the current dirty diff against the latest
commits and porting plan. The existing AI-player, rebuild-hole,
reconstruction-death, special-ability and containment changes must be
understood before another writer touches those files. The prior Claude chat is
not automatically imported: repository history, source and project documents
are the available handoff record.

## Current handoff

The prior milestone's AI adoption of a lost building's hole and
`onStructureProduced` reattachment are in history. The pending tree adds:

- The rebuild-hole lifecycle: after `WorkerRespawnDelay` the hole spawns
  `WorkerObjectName` on its team at its position; the worker builds a free
  `UNDER_CONSTRUCTION | RECONSTRUCTING` replacement or resumes the existing one.
  Attackers move to the reconstruction before masking, its producer is the
  hole, mines' sticky bombs retarget, and completion transfers the name and
  destroys the worker and hole. Masking only sets `MASKED` and does not
  unregister the partition. Deleting a hole without a death destroys its
  tracked worker when the hole leaves the list at the end of the frame.
- The reconstruction-loss callback: a dying `RECONSTRUCTING` object finds its
  producer, restarts the hole's rebuild process (killing a tracked worker,
  resetting the wait and unmasking) and transfers attackers back. A missing
  producer does nothing; a producer without rebuild behavior still receives
  the attackers.
- Black Lotus `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` and the `Object::defect`
  it needs: production is cancelled and refunded, the target and its parked
  units defect, `isKickOutOnCapture` riders leave (a garrisonable building is
  emptied instead of changing team), and the private `UNDETECTED_DEFECTOR`
  status is read by `Object::getRelationship` and cleared by firing
  (`preFireCurrentWeapon`/`fireCurrentWeapon`) or by the object's absolute
  `ObjectDefectionHelper` timer. That helper is a Normal-phase scheduled module,
  so it updates after the Initial-phase AI rather than in a post-loop scan.
  Client laser, flashing, EVA and audio remain unported.
- `GarrisonContain::onDie`: riders take the configured share of their greatest
  health and are then removed through `GarrisonContain::removeAllContained`;
  its kill override is the base's empty one and stealth riders are not exposed
  on death.
- Captured containers: `TransportContain::onCapture` (and
  `RiderChangeContain::onCapture`, which extends it) ejects everyone at once
  when the transport was sniped (`DISABLED_UNMANNED`), otherwise orders each
  rider out through its AI over updates. `RiderChangeContain` transfers
  veterancy, clears the rider entry's weapon set and object status, and
  scuttles the riderless bike. `TunnelContain::onCapture` moves the tunnel
  between `TunnelTracker` registrations, retargets or caves in the old system's
  riders, and registers the tunnel with its new owner even when it was the old
  owner's last one. The callbacks are wired through `capture::on_capture`, not
  only exercised directly by tests.
- Shared special-power timers: a starts-paused shared timer starts the
  controlling player's ready frame during construction (`pauseCountdown(TRUE)`
  → `getPercentReady` → `isReady` → `getOrStartSpecialPowerReadyFrame`), with
  the player threaded through `BehaviorRefs`; a later query with no player at
  hand falls back to the module's own fields.
- Demo trap detonation: dead with `DetonateWhenKilled`, in the detonation
  weapon slot, or triggered by proximity, it fires its detonation weapon at
  itself (unless under construction or sold), kills itself and sets
  `detonated`. The former `Unsupported` path is gone.
- Jet slow death: a jet on the ground or at deck height runs only its
  ground-death OCL and is destroyed; an airborne one rolls, loses lift, runs
  its hit-ground, secondary and final OCLs and is destroyed after the final
  delay. `death.rs` and `frame.rs` dispatch it.
- Flight-deck cleanup promotion: an idle jet behind a vacated front space is
  swapped into it, marked `REASSIGN_PARKING` and sent straight to the front
  prep; `JetAIUpdate` consumes and clears the status instead of taxiing
  through the hangar creation points.
- Railroad collision: carriages and waiting or coasting locomotives shove and
  return; only a running locomotive kills over `KillSpeedMin` or deals CRUSH
  damage below it, and only that actual impact sets the fall, bounce,
  airborne-friction and yaw values.
- Stealth's `STEALTH_NOT_WHILE_TAKING_DAMAGE` (bit `0x80`, the
  `TAKING_DAMAGE` condition) blocks stealth for non-healing damage a frame
  old or newer, except the `0xffff_ffff` sentinel.
- Parachute release and airborne death apply the zero-force wake after
  setting `ALLOW_TO_FALL` (and `IS_IN_FREEFALL` on death), so a sleeping
  rider's physics starts falling at once.
- The launcher's atomic shared profile files, `--timeout` process-group
  cleanup and `--task-file` are already in HEAD (`31fd7eb`); no launcher diff is
  pending.

Focused tests are `crates/logic/tests/rebuild_hole.rs` (6),
`reconstruction_death.rs` (4), `lotus_capture.rs` (3), `capture.rs` (7; the
production refund, parked units, garrison death, defector relationships, dead
mine and firing-defector cases), `special_power.rs` (6), `container_capture.rs`
(5), `defection_phase.rs` (3), `demo_trap_detonation.rs` (4),
`flight_deck_promotion.rs` (4), `jet_slow_death.rs` (6), `parachute.rs` (2),
`railroad_collision.rs` (5) and `stealth_damage.rs` (5). The final validator
ran formatting, Clippy with warnings denied, and debug and release workspace
tests: **445 passed, 0 failed in each**. It did not rerun the four fixture
generators or the opt-in stock-map placement smoke, per the validator
assignment; round-003 logs record no fixture diff and 170 maps running their
default three frames (179.39 s). Logs for round-006 are under
`.deepseek/batches/round-006/`.

Remaining limitations: selling a tunnel or checking an enemy tunnel's occupants
for stealth still stops by name, a garrison's rally point and healing, the
generic instant ordering path cannot exit garrisons, a bike's scuttle
model-condition and selection visuals and rider replacement after payload
creation, and the client's capture/defector UI, laser, flashing, EVA and audio.
`GarrisonContain`'s `onDamage` remains a no-op as in the original. The optional
300-frame all-map blockers probe was not run: three frames already take about
three minutes for all 170 maps.

The launcher uses `target/agent-toolchain` when available and shares
`target/codex` build output. These paths are ignored by Git. The harness isolates
its temporary directory, so a supervisor toolchain installed only under `/tmp`
may not be visible to worker subprocesses.
