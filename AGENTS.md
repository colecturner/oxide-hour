# Iron Dunes agent handoff

Work only in this repository. Read README.md, docs/PORTING_PLAN.md (start with
its Current milestone), the supervisor handoff `.deepseek/HANDOFF.md` and the
relevant sections of docs/COMPATIBILITY.md before choosing an implementation.
This is a faithful Rust port: inspect the pinned upstream symbols and community
changes, preserve observable ordering and arithmetic, and compare reference
traces. Never weaken expected results to make a port pass. Keep proprietary game
assets outside version control and never write into the game installation.

GPT (Codex) owns milestone selection, compatibility decisions, task boundaries
and review of final submissions; it does not need to poll every worker step.
DeepSeek-V4.1-Flash workers run through `python3 tools/deepseek_agent.py` (see
docs/DEEPSEEK_AGENTS.md). A pool of up to 6 workers may run at once (more
exhausted memory; `DS_MAX_WORKERS` defaults to 6), but only with disjoint
file ownership: each file has one writer, source reviewers stay
read-only, and exactly one final validator owns full workspace checks. Default
to one implementation worker and one independent source reviewer; add workers
only for independent work that shortens the critical path. Reuse worker sessions
for follow-up corrections.

Give each worker the objective, exact reference files, owned files, available
toolchain commands and acceptance checks. Workers run only their assigned
focused checks; the final validator alone runs the full workspace suite to avoid
duplicate debug/release builds. That validator needs `--write` for build output
and logs under `.deepseek/` but must not edit source. Research workers return
source evidence without editing or running tests unless explicitly assigned.
Workers report missing tooling to the supervisor instead of installing duplicate
toolchains. Prefer the pinned files directly under reference/ over recursive
searches through entire upstream checkouts. Never assume a worker's report
proves its changes pass; review the diff and reproduce the checks.

Batch assignments, submissions and event logs live under the ignored
`.deepseek/` directory and persist as the handoff record; they are evidence to
review, not validation. A batch may combine planning, implementation,
independent source reviews and one final-validation submission. Record missing
prerequisites and baseline failures rather than hiding them.

Inspect `git status` and `git diff` first. Preserve all pre-existing edits and
do not reset, stash, commit, or push them without explicit instructions. The
live status, not a remembered file list, says what is pending.

Use focused regression tests for a subsystem, then the local CI gate,
`tools/ci_local.sh`: formatting, Clippy, reference-fixture regeneration and
debug and release workspace tests (the same steps as
.github/workflows/check.yml, which only runs when started by hand). For replay
parity also run `tools/replay_progress.sh`, and for broad behaviour changes
`tools/skirmish_matrix.sh`. Do not rely on GitHub Actions: push only work that
passed the local gate, and batch pushes. Record missing prerequisites or
baseline failures.
