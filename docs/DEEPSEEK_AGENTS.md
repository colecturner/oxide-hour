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

Claude supervised batches `claude-019a` to `claude-063` (logs under
`.deepseek/batches/`), merging ten reviewed and validated waves into `main`.
The pattern: implementers in an isolated worktree off `main`, one read-only
reviewer per task, fix workers for confirmed findings, a rebase onto the
latest `main` with a 3-way apply, then one validator and one docs worker.
The last committed wave (wave-028: bridge attack points, structure collapse
and the China EMP minefield, garrison and non-ground door exits, on-delete for
power plants and missiles, Black Lotus cash stealing, construction and sold
model conditions) was validated by the supervisor: fmt, Clippy with warnings
denied, fixture regeneration with no diff, and debug and release workspace
tests, **952 passed, 0 failed, 0 ignored**. Its `COMPATIBILITY.md` and
`PORTING_PLAN.md` updates were not written; the proposed wording is in the
worker submissions under `.deepseek/batches/claude-056`, `-057`, `-060` and
`-061`.

The DeepSeek account ran out of balance (`ACCOUNT_QUOTA: Insufficient
Balance`) during wave-029. Its worktree `.deepseek/worktrees/wave-029` (base
`dad35b2`) holds unreviewed, unvalidated work: script team priority and nearest
capture, AI build-list unit creation, aircraft path goals without a current
locomotor, water locomotors, demo-trap weapon slot and reinforcement
containers, plus partial jet docking, carrier taxi and railroad end-of-line
work whose workers stopped mid-task. Treat it as a draft: rebase onto `main`,
review every task, then validate. Planned but unstarted tasks are in the
`plan*` submissions of `claude-053` and `claude-058`.

Remaining explicit stops include `StructureToppleUpdate` and `UpgradeDie`
death, parking-place production exits, and those listed in
`COMPATIBILITY.md`.
