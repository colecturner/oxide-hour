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
The host environment must support the harness sandbox. A blocked operation or
account refresh may need host approval; do not bypass sandbox failures.

For each assignment, include the objective, relevant upstream symbols, owned
files, untouched existing edits, required tests and expected report. Ask for
files changed, behavioral evidence, tests run and unresolved differences.
Codex reviews the resulting diff and verifies tests. Use concurrent read-only
workers for research; serialize edits sharing files. Do not launch open-ended
implementation loops or automatically commit or push.

Start the continuation by reviewing the current dirty diff against the latest
commits and porting plan. The existing AI-player and rebuild-hole edits must be
understood before another writer touches those files. The prior Claude chat is
not automatically imported: repository history, source and project documents
are the available handoff record.

## Current handoff

The first supervised milestone completes AI adoption of a destroyed building's
rebuild hole. It matches the prior building ID, preserves the original object
scan order, leaves captured buildings on the delayed-rebuild path, and uses
unsigned wrapping arithmetic for the rebuild-delay comparison. The fixture now
starts the building alive and destroys it through its normal death module.
Regression tests cover adoption, duplicate matching holes and captured buildings.

AI completion now also reconnects a finished replacement to its build-list
entry using equivalent templates and the hole's reconstructed-building ID.
Four private unit tests cover matching, mismatches and direct-match precedence.

Supervisor validation: 385 tests pass in each of debug and release; formatting,
Clippy with warnings denied, and all four reference-fixture generators pass.
The earlier cached binaries embed `/work/target/tmp`; use a fresh output
directory such as `CARGO_TARGET_DIR=target/codex` when checking this host.

Next: replace the unsupported hole-worker spawn branch with the original
reconstruction lifecycle. Confirm construction is free for rebuilds, status
changes preserve other flags, and masking does not unregister the object from
the partition. Use the pinned RebuildHoleBehavior, WorkerAIUpdate, DozerAIUpdate
and Object sources. Add timer, cost, ownership, masking and completion tests.

The launcher uses `target/agent-toolchain` when available and shares
`target/codex` build output. These paths are ignored by Git. The harness isolates
its temporary directory, so a supervisor toolchain installed only under `/tmp`
may not be visible to worker subprocesses.
