# Iron Dunes agent handoff

Work only in this repository. Read README.md, docs/PORTING_PLAN.md (start with
its Current state), the supervisor handoff `.handoff/HANDOFF.md` and the
topic files of docs/compatibility/ for the code you touch (the index is
docs/COMPATIBILITY.md) before choosing an implementation.
This is a faithful Rust port: inspect the pinned upstream symbols and community
changes, preserve observable ordering and arithmetic, and compare reference
traces. Never weaken expected results to make a port pass. Keep proprietary game
assets outside version control and never write into the game installation.

Claude Opus, in the main session, owns milestone selection, compatibility
decisions, task boundaries and review of final submissions. It keeps the live
state in the supervisor handoff (`.handoff/HANDOFF.md`, ignored) and rewrites
that file at the end of each session. Work is delegated as follows:

- Replay-divergence hunts and client porting that need the session's context go
  to `fork` agents in their own worktrees, briefed by `target/tmp/fork-brief.md`.
  Each has one build dir (`target/fork<X>`, CARGO_BUILD_JOBS=4) and its own oracle
  slot. Each delivers a patch and a COMPATIBILITY-style note, not a push.
- Routine work goes to Sonnet subagents: corpus comparisons, applying patches,
  commit hygiene, cleanup and gate babysitting.
- Claude Fable 5.2 serves as an advisor, not an editor. Ask it when a hunt stalls
  twice, before a risky design choice, or for an independent review of a large
  diff, and hand it the evidence.
- Run at most about five build-heavy agents while a gate runs (six otherwise).
  Give writers disjoint files. Agents run focused checks only; the supervisor
  runs the full gate.

Agents get the objective, exact reference files, owned files, toolchain commands
and acceptance checks. They report missing tooling instead of installing
duplicate toolchains. Prefer the pinned files directly under reference/ over
recursive searches through entire upstream checkouts. Never assume an agent's
report proves its changes pass: review the diff and reproduce the checks. Never
launch interactive game windows or inject desktop input; verify the client
headlessly (`iron-dunes-viewer context-test`, `--shell-script`/`--game-script`
screenshots, tests).

Inspect `git status` and `git diff` first. Preserve all pre-existing edits and
do not reset, stash, commit, or push them without explicit instructions. The
live status, not a remembered file list, says what is pending.

Use focused regression tests for a subsystem, then the local CI gate
(`tools/gates.sh TAG` runs all three below at once), `tools/ci_local.sh`: formatting, Clippy, reference-fixture regeneration and
debug and release workspace tests (the same steps as
.github/workflows/check.yml, which only runs when started by hand). For replay
parity also run `tools/replay_progress.sh`, and for broad behaviour changes
`tools/skirmish_matrix.sh`. Do not rely on GitHub Actions: push only work that
passed the local gate, and batch pushes. Record missing prerequisites or
baseline failures.

Every push carries its documentation. Behaviour that departs from the source
gets a numbered note in the matching docs/compatibility/ topic file and a row
in the index table of docs/COMPATIBILITY.md. If the batch changes anything the
docs state (replay match counts, LAN stages, client checks, tools or
capabilities), update README.md, docs/DEVELOPING.md or docs/PLAYING.md as
needed, and docs/PORTING_PLAN.md (the current state and the progress log) in
the same push.
