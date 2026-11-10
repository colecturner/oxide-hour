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
worktree, `timeout` and `session`) and collects `submissions.json`.
Concurrency is `DS_MAX_WORKERS` (default 6; 18 parallel workers with their
builds exhausted memory). A task with a `cwd` worktree uses that checkout's
launcher and build directory; isolated waves live in `.deepseek/worktrees/`.

The supervisor (Codex or Claude) sets each milestone, the compatibility decisions and the final review; it
does not need to poll workers step by step. A batch may run up to 6
DeepSeek-V4.1-Flash workers at once: bounded implementation tasks, independent source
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

Start a continuation by reviewing `git status`, the latest commits, the
porting plan's Current milestone and `.deepseek/HANDOFF.md`. A prior chat is
not automatically imported: repository history, source, project documents and
the ignored `.deepseek/` records are the available handoff record.

## opencode workers

`tools/opencode_batch.py` runs the same `tasks.json` batches through the
opencode CLI (`opencode-go/deepseek-v4.1-flash#max` by default; override with
`OPENCODE_MODEL`, and the binary with `OPENCODE_CLI`), writing the same
`<name>.done.json` and `submissions.json`. Read-only tasks use opencode's
`plan` agent and writers its `build` agent. Workers run with the scoped
permissions in `tools/opencode_workers.json` rather than `--auto`: edits in
the checkout, cargo and read-only shell commands only, no git writes, network
or other directories.

## Current handoff

The live supervisor handoff is `.deepseek/HANDOFF.md` (ignored): the current
milestone's per-replay status and leads, interrupted workers and their saved
patches, and tooling notes. Older handoffs sit beside it as
`HANDOFF-<date>.md`.

The supervision pattern that has worked: implementers in an isolated worktree
off `main` (`git worktree add .deepseek/worktrees/<name> main`, with
`target/zh-trace`, `target/retail-traces` and `reference/checkouts` symlinked
in), one read-only reviewer per task, fix workers for confirmed findings, a
rebase onto the latest `main`, then one validator running `tools/ci_local.sh`,
`tools/replay_progress.sh` and `tools/skirmish_matrix.sh`. Point workers'
`TMPDIR` at `target/tmp`: `/tmp` is a small per-user tmpfs. Nothing in the
repository depends on DeepSeek beyond the launcher scripts.

Merged waves' final diffs are kept in `.deepseek/archive/<wave>.patch`. The
draft branch `claude/wave-029` (unreviewed, on `dad35b2`) and the planned but
unstarted tasks in `.deepseek/batches/claude-053` and `claude-058` predate the
replay milestone; recheck them against `main` before reuse.
