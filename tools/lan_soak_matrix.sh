#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# The LAN soak matrix: lan-soak for each peer count (2, 3, 4, 8) and link
# (lan, vpn, bad), each without and with a peer killed at a third of the game
# (it rejoins 3 s later), plus ShockWave runs when OXIDE_HOUR_SW_DIR names a
# ShockWave directory, and rows where one pair of peers cannot reach each
# other straight.
#
#   tools/lan_soak_matrix.sh OUT_DIR [FRAMES] [PARALLEL]
#
# FRAMES defaults to 9000 (5 minutes at 30 fps; the soaks run on a real-time
# clock, so each takes about that long), PARALLEL to 4. Each run writes
# OUT_DIR/<name>.txt; OUT_DIR/summary.txt collects the SOAK lines and ends
# with MATRIX DONE. Needs OXIDE_HOUR_INSTALL (and OXIDE_HOUR_BASE_INSTALL)
# and OXIDE_HOUR_TOOLS (default target/release/oxide-hour-tools). A run's
# exit status is in its file's last line. Runs use loopback addresses
# 127.0.N.x from N = OXIDE_HOUR_SOAK_IP_BASE (default 70) up, one N per run,
# so two matrices side by side need bases at least 40 apart. Each run's seed
# depends on its place in the list only, so matrices compare run for run.
set -u
OUT=${1:?usage: tools/lan_soak_matrix.sh OUT_DIR [FRAMES] [PARALLEL]}
FRAMES=${2:-9000}
PARALLEL=${3:-4}
TOOLS=${OXIDE_HOUR_TOOLS:-target/release/oxide-hour-tools}
mkdir -p "$OUT"
KILL=$((FRAMES / 3))

runs=()
for peers in 2 3 4 8; do
  for link in lan vpn bad; do
    runs+=("p${peers}-${link}|--peers $peers --profile $link")
    runs+=("p${peers}-${link}-kill|--peers $peers --profile $link --kill 1@$KILL")
  done
done
# The packet router dies, and one slow peer among fast ones.
runs+=("p4-vpn-killrouter|--peers 4 --profile vpn --kill 0@$KILL")
runs+=("p4-lan-slowpeer|--peers 4 --profile lan --slow-peer 2:bad")
# One client freezes for a second (a window drag, a texture load): the packet
# router, or another peer. Neither is network latency, so neither should
# raise the run-ahead.
HICCUP=$((FRAMES / 6))
runs+=("p2-lan-hiccup-router|--peers 2 --profile lan --hiccup 0@$HICCUP:1000")
runs+=("p4-lan-hiccup-router|--peers 4 --profile lan --hiccup 0@$HICCUP:1000")
runs+=("p4-lan-hiccup-peer|--peers 4 --profile lan --hiccup 2@$HICCUP:1000")
runs+=("p4-vpn-hiccup-router|--peers 4 --profile vpn --hiccup 0@$HICCUP:1000")
if [ -n "${OXIDE_HOUR_SW_DIR:-}" ]; then
  runs+=("sw-p2-vpn|--peers 2 --profile vpn --mod-dir $OXIDE_HOUR_SW_DIR")
  runs+=("sw-p4-bad-kill|--peers 4 --profile bad --kill 1@$KILL --mod-dir $OXIDE_HOUR_SW_DIR")
fi
# Asymmetric reachability (Enhanced mesh): one peer's packets to another are
# dropped from 20 s on, so that pair must go through the packet router; with
# the router killed besides, and with the blocked sender quitting.
runs+=("p3-lan-blocked|--peers 3 --profile lan --block 2>1@20")
runs+=("p4-vpn-blocked-killrouter|--peers 4 --profile vpn --block 2>3@20 --kill 0@$KILL")
runs+=("p3-lan-blocked-quit|--peers 3 --profile lan --block 2>1@20 --leave 2@$((FRAMES / 2)):quit")

base=${OXIDE_HOUR_SOAK_IP_BASE:-70}
seed=70
for run in "${runs[@]}"; do
  name=${run%%|*}
  args=${run#*|}
  while [ "$(jobs -rp | wc -l)" -ge "$PARALLEL" ]; do sleep 2; done
  (
    # shellcheck disable=SC2086
    "$TOOLS" lan-soak --frames "$FRAMES" --ip-base "$base" --seed $((seed * 7919)) $args \
      > "$OUT/$name.txt" 2>&1
    echo "exit $?" >> "$OUT/$name.txt"
  ) &
  base=$((base + 1))
  seed=$((seed + 1))
done
wait
{
  for run in "${runs[@]}"; do
    name=${run%%|*}
    line=$(grep '^SOAK ' "$OUT/$name.txt" | tail -1)
    echo "$name ${line:-NO SOAK LINE ($(tail -1 "$OUT/$name.txt"))}"
  done
  echo "MATRIX DONE"
} > "$OUT/summary.txt"
cat "$OUT/summary.txt"
