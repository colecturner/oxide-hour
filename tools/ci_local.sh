#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Local CI gate: the same checks as .github/workflows/check.yml, run on this
# machine. Stops at the first failing step and prints its errors.
#
#   tools/ci_local.sh [logdir]          (default: target/ci-logs)
#
# Environment:
#   OXIDE_HOUR_TOOLCHAIN  optional directory holding cargo/ and rustup/
#                         (e.g. target/agent-toolchain); otherwise the cargo
#                         on PATH is used.
#   CARGO_BUILD_JOBS      build parallelism (default 6).
# Build output goes to target/ci and temporary files to target/tmp, so the
# run never depends on /tmp space.
set -u
cd "$(dirname "$0")/.."
L=${1:-$PWD/target/ci-logs}
mkdir -p "$L" target/tmp
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
export CARGO_TARGET_DIR=$PWD/target/ci TMPDIR=$PWD/target/tmp
# One run at a time per target dir: a second run's `rm -rf debug` below would
# delete the first run's dependencies mid-test (the c108 gate failed that way).
exec 9>"$CARGO_TARGET_DIR.lock"
flock 9
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6}
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0

step() {
  n=$1; shift
  "$@" > "$L/$n.log" 2>&1; c=$?
  echo "$n exit=$c"
  if [ $c != 0 ]; then
    grep -E '^(error|warning: unused|test .* FAILED|failures:|---- )|panicked|Diff in' "$L/$n.log" | head -40
    echo "CI FAILED at $n (log: $L/$n.log)"
    exit $c
  fi
}
totals() { grep -hE '^test result' "$L/$1.log" | awk -v n="$1" '{p+=$4;f+=$6} END{print n, "passed", p, "failed", f}'; }

step fmt cargo fmt --all -- --check
step clippy cargo clippy --workspace --all-targets -- -D warnings
step fixtures bash -c 'python3 tools/generate_rng_fixtures.py && python3 tools/generate_refpack_fixtures.py && python3 tools/generate_ini_fixtures.py && python3 tools/generate_script_templates.py && git diff --exit-code -- crates/engine-core/tests/fixtures/ crates/formats/tests/fixtures/ crates/map/src/script_templates.rs'
step test-debug cargo test --workspace --no-fail-fast
totals test-debug
rm -rf "$CARGO_TARGET_DIR/debug"
step test-release cargo test --workspace --release --no-fail-fast
totals test-release
echo "CI PASSED"
