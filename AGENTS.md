# Iron Dunes agent handoff

Work only in this repository. Read README.md, docs/PORTING_PLAN.md and the
relevant sections of docs/COMPATIBILITY.md before choosing an implementation.
This is a faithful Rust port: inspect the pinned upstream symbols and community
changes, preserve observable ordering and arithmetic, and compare reference
traces. Never weaken expected results to make a port pass. Keep proprietary game
assets outside version control and never write into the game installation.

Codex supervises DeepSeek-V4.1-Flash workers through
`python3 tools/deepseek_agent.py`. See docs/DEEPSEEK_AGENTS.md. Delegate bounded
tasks with explicit file ownership and acceptance checks. Review worker changes
and run the appropriate checks before accepting them. Parallel writers must
have disjoint files; otherwise work sequentially. Never assume a worker's report
proves that its changes pass tests.

Keep GPT on milestone selection, task boundaries, compatibility decisions and
final review. Use DeepSeek Flash for bounded source comparison, implementation,
regression tests and documentation. Default to one implementation worker and
one independent source reviewer; add workers only for independent work that
shortens the critical path. Reuse worker sessions for follow-up corrections.
Give workers exact reference files, available toolchain commands and acceptance
checks. Workers should report missing tooling to the supervisor instead of
independently installing duplicate toolchains. Prefer the pinned files directly
under reference/ over recursive searches through entire upstream checkouts.
Workers run only their assigned focused checks; the supervisor owns full
workspace validation to avoid duplicate debug/release builds. Research workers
return source evidence without running tests unless explicitly assigned them.

Inspect `git status` and `git diff` first. Preserve all pre-existing edits and
do not reset, stash, commit, or push them without explicit instructions. The
handoff began with edits in crates/logic/src/ai_player.rs,
crates/logic/src/rebuild_hole.rs and crates/logic/tests/ai_player.rs; recheck the
live status instead of treating this list as permanent.

Use focused regression tests for a subsystem, then the relevant CI checks in
.github/workflows: formatting, Clippy, reference-fixture regeneration and debug
and release workspace tests. Record missing prerequisites or baseline failures.
