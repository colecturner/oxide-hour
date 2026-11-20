#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# compare_retail.sh [--play] <replay.rep> <out dir> FRAME...
#
# Render each FRAME of a replay in the port as a retail replay shows it
# (`oxide-hour-viewer watch3d --retail-view`, the window at retail's
# screenshot size), then compare it with retail's screenshot of the same
# frame, <out dir>/retail-<frame>.png from tools/retail_screenshots.sh,
# using tools/compare_retail.py. Writes <out dir>/port-<frame>.png,
# compare-<frame>-side.png and compare-<frame>.txt, and a summary of the
# mean SSIM per frame in <out dir>/summary.txt.
#
# --play renders the frame as the recording's local player sees a live
# game instead (`oxide-hour-viewer play --replay`, with the control bar
# and the rest of the HUD), for retail shots taken with PLAYER_VIEW=1,
# and scores the HUD too (compare_retail.py --hud).
# With SELECT_CLIENT=1 (as for the retail shots) the recorded selections
# select on screen too (play --replay-selects).
#
# Environment: OXIDE_HOUR_INSTALL (and the corpus variables) as for the
# viewer; VIEWER names the viewer binary (default
# $CARGO_TARGET_DIR/release/oxide-hour-viewer, else target/release's).
# AT="X,Y" has the watch3d camera look at that point, as a radar click
# on the retail side (retail_screenshots.sh's LOOK) had retail's look;
# tools/radar_click.py gives both. A retail-<frame>.look beside the shot
# (the oracle's logged pivot, X,Y,Z) is used in its place.
# ORACLE_CLOCK=0 animates by retail's clock (33 ms a frame) in place of
# the oracle's (33.3; watch3d --oracle-clock, the default here).
# SHOT_LAG (default 1): the port renders FRAME minus this. Retail's shot
# of FRAME copies the back buffer when GameLogic::update logs that frame's
# CRC, before the update runs, so it holds the frame drawn after the
# previous update (a survey of 32 scenes scored best at 1: 13 scenes,
# against 12 at 0, with n2's construction animation and f1 gaining most).
# Each frame plays the replay from its start; effects warm up for two
# seconds before the frame. The viewer draws on a private headless display
# (tools/headless_display.sh; HEADLESS=0 uses the desktop).
set -euo pipefail
PLAY=0
if [ "${1:-}" = --play ]; then
  PLAY=1
  shift
fi
if [ $# -lt 3 ]; then
  sed -n '2,35p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
REP=$(realpath "$1")
OUT=$(realpath -m "$2")
shift 2
VIEWER=${VIEWER:-${CARGO_TARGET_DIR:-$ROOT/target}/release/oxide-hour-viewer}
mkdir -p "$OUT"
: > "$OUT/summary.txt"
for f in "$@"; do
  R=$OUT/retail-$f.png
  if [ ! -f "$R" ]; then
    echo "frame $f: no $R (run tools/retail_screenshots.sh first)" | tee -a "$OUT/summary.txt"
    continue
  fi
  size=$(magick identify -format '%wx%h' "$R")
  g=$((f > ${SHOT_LAG:-1} ? f - ${SHOT_LAG:-1} : f))
  from=$((g > 60 ? g - 60 : 0))
  if [ $PLAY = 1 ]; then
    run=("$VIEWER" play --replay "$REP" --no-audio --no-music --speed 16 --size "$size"
      --screenshot-after "$f" --screenshot "$OUT/port-$f.png")
    [ "${SELECT_CLIENT:-0}" = 1 ] && run+=(--replay-selects)
  else
    run=("$VIEWER" watch3d "$REP" --from "$from" --retail-view --size "$size"
      --screenshot-after "$g" --screenshot "$OUT/port-$f.png")
    # The oracle's own pivot at the shot (retail_screenshots.sh's
    # retail-<frame>.look) beats AT's radar-cell estimate: the oracle
    # re-pivots on the ground at the look point.
    # The oracle's sync time steps 33.3 ms a frame, retail's 33: its
    # looping animations run 1 % ahead (watch3d --oracle-clock).
    [ "${ORACLE_CLOCK:-1}" = 1 ] && run+=(--oracle-clock)
    if [ -s "$OUT/retail-$f.look" ]; then
      run+=(--at "$(cat "$OUT/retail-$f.look")")
    elif [ -n "${AT:-}" ]; then
      run+=(--at "$AT")
    fi
  fi
  "$ROOT/tools/headless_display.sh" "$size" "${run[@]}" > "$OUT/port-$f.log" 2>&1 || {
    echo "frame $f: the port's render failed (see $OUT/port-$f.log)" | tee -a "$OUT/summary.txt"
    continue
  }
  flags=()
  [ $PLAY = 1 ] && flags=(--hud)
  python3 -I "$ROOT/tools/compare_retail.py" "${flags[@]}" "$R" "$OUT/port-$f.png" "$OUT/compare-$f" > /dev/null
  line="frame $f: $(sed -n 3p "$OUT/compare-$f.txt")"
  [ $PLAY = 1 ] && line="$line; $(sed -n 4p "$OUT/compare-$f.txt")"
  echo "$line" | tee -a "$OUT/summary.txt"
done
