#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# The full pre-push gate: the local CI (tools/ci_local.sh), replay parity
# (tools/replay_progress.sh) and the skirmish matrix (tools/skirmish_matrix.sh),
# run at once.
#
#   tools/gates.sh TAG
#
# Writes target/gates/TAG-{ci,replay,matrix}.txt and prints a summary. The
# replay and matrix runs need OXIDE_HOUR_INSTALL, OXIDE_HOUR_BASE_INSTALL and
# OXIDE_HOUR_REPLAY_CORPUS. Set them yourself or put them in a local env file:
# OXIDE_HOUR_ENV (default target/tmp/env.sh), sourced from the repository root
# when it exists. The CI run unsets them, as its install-free tests expect.
# OXIDE_HOUR_TOOLCHAIN is passed through to ci_local.sh.
#
# The matrix rebuilds when sources change, so do not edit the tree while a
# gate runs. Push only after all three pass: CI PASSED, no replay's first
# mismatch earlier than before, and only the expected Hovercraft map error.
set -u
cd "$(dirname "$0")/.."
TAG=${1:?usage: tools/gates.sh TAG}
ENV_FILE=${OXIDE_HOUR_ENV:-target/tmp/env.sh}
OUT=target/gates
mkdir -p "$OUT"
load_env() { if [ -f "$ENV_FILE" ]; then . "$ENV_FILE"; fi; . tools/env_compat.sh; }

(
  load_env
  env -u OXIDE_HOUR_INSTALL -u OXIDE_HOUR_REPLAY_CORPUS -u OXIDE_HOUR_BASE_INSTALL \
    -u IRON_DUNES_INSTALL -u IRON_DUNES_REPLAY_CORPUS -u IRON_DUNES_BASE_INSTALL \
    bash tools/ci_local.sh > "$OUT/$TAG-ci.txt" 2>&1
  echo "CI EXIT $?" >> "$OUT/$TAG-ci.txt"
) &
( load_env; bash tools/replay_progress.sh > "$OUT/$TAG-replay.txt" 2>&1 ) &
( load_env; bash tools/skirmish_matrix.sh "target/matrix-logs-$TAG" > "$OUT/$TAG-matrix.txt" 2>&1 ) &
wait

echo "== CI"; tail -4 "$OUT/$TAG-ci.txt"
echo "== replay"; cut -c1-140 "$OUT/$TAG-replay.txt"
echo "== matrix"
echo "no stop: $(grep -c "no stop" "$OUT/$TAG-matrix.txt")"
grep -v "no stop" "$OUT/$TAG-matrix.txt" | cut -c1-200 | head
echo "GATE DONE $TAG"
