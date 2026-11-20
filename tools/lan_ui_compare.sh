#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# The interface of a LAN game's clients against each other and against a
# solo game: tools/lan_two_viewers.sh plays one LAN game of real viewers over
# loopback, each bot-played and writing its interface state
# (LAN_UI_DUMP=1, $OUT/<tag>.ui); then each client's recording
# (config-<tag>/Replays/LastReplay.rep) is played headless as that client's
# slot (`oxide-hour-viewer ui-dump`, $OUT/<tag>-solo.ui), and
# tools/lan_ui_compare.py checks that every client showed what a solo game
# shows its player, only its own player's state, and no draw-check
# violation.
#
#   tools/lan_ui_compare.sh [outdir] [max frames] [map]
#     (defaults: target/lan-ui-compare 6000 "Tournament Island")
#
# Environment: as tools/lan_two_viewers.sh (OXIDE_HOUR_INSTALL,
# OXIDE_HOUR_BASE_INSTALL, OXIDE_HOUR_MOD_DIR for ShockWave, LAN_VIEWER_BIN,
# LAN_JOINERS, LAN_AI, LAN_OBSERVER, ...). LAN_BOT_JOIN defaults to 0 here,
# so every player acts; LAN_UI_DUMP_EVERY (default 30) spaces the dumps.
#
#   LAN_JOINERS=3 tools/lan_ui_compare.sh target/lan-ui4 6000 "Golden Oasis"
set -u
cd "$(dirname "$0")/.."
OUT=${1:-$PWD/target/lan-ui-compare}; FRAMES=${2:-6000}; MAP=${3:-Tournament Island}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
export LAN_UI_DUMP=1 LAN_BOT_JOIN=${LAN_BOT_JOIN:-0}
bash tools/lan_two_viewers.sh "$OUT" "$FRAMES" "$MAP" || { echo "LAN UI COMPARE: THE LAN GAME FAILED"; exit 1; }
BIN=${LAN_VIEWER_BIN:-${CARGO_TARGET_DIR:-$PWD/target/lan-viewers}/release/oxide-hour-viewer}
tags=()
for ui in "$OUT"/*.ui; do
  tag=$(basename "$ui" .ui)
  case "$tag" in *-solo) continue ;; esac
  tags+=("$tag")
done
pids=()
for tag in "${tags[@]}"; do
  rep="$OUT/config-$tag/Replays/LastReplay.rep"
  [ -s "$rep" ] || { echo "$tag: NO RECORDING ($rep)"; exit 1; }
  "$BIN" ui-dump "$rep" --out "$OUT/$tag-solo.ui" --every "${LAN_UI_DUMP_EVERY:-30}" \
    > "$OUT/$tag-solo.log" 2>&1 & pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid" || { echo "A SOLO RUN FAILED (see $OUT/*-solo.log)"; exit 1; }; done
python3 tools/lan_ui_compare.py "$OUT" "${tags[@]}"
