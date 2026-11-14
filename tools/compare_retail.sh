#!/bin/bash
# compare_retail.sh <replay.rep> <out dir> FRAME...
#
# Render each FRAME of a replay in the port as a retail replay shows it
# (`iron-dunes-viewer watch3d --retail-view`, the window at retail's
# screenshot size), then compare it with retail's screenshot of the same
# frame, <out dir>/retail-<frame>.png from tools/retail_screenshots.sh,
# using tools/compare_retail.py. Writes <out dir>/port-<frame>.png,
# compare-<frame>-side.png and compare-<frame>.txt, and a summary of the
# mean SSIM per frame in <out dir>/summary.txt.
#
# Environment: IRON_DUNES_INSTALL (and the corpus variables) as for the
# viewer; VIEWER names the viewer binary (default
# $CARGO_TARGET_DIR/release/iron-dunes-viewer, else target/release's).
# Each frame plays the replay from its start; effects warm up for two
# seconds before the frame.
set -euo pipefail
if [ $# -lt 3 ]; then
  sed -n '2,17p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
REP=$(realpath "$1")
OUT=$(realpath -m "$2")
shift 2
VIEWER=${VIEWER:-${CARGO_TARGET_DIR:-$ROOT/target}/release/iron-dunes-viewer}
mkdir -p "$OUT"
: > "$OUT/summary.txt"
for f in "$@"; do
  R=$OUT/retail-$f.png
  if [ ! -f "$R" ]; then
    echo "frame $f: no $R (run tools/retail_screenshots.sh first)" | tee -a "$OUT/summary.txt"
    continue
  fi
  size=$(magick identify -format '%wx%h' "$R")
  from=$((f > 60 ? f - 60 : 0))
  "$VIEWER" watch3d "$REP" --from "$from" --retail-view --size "$size" \
    --screenshot-after "$f" --screenshot "$OUT/port-$f.png" > "$OUT/port-$f.log" 2>&1 || {
    echo "frame $f: the port's render failed (see $OUT/port-$f.log)" | tee -a "$OUT/summary.txt"
    continue
  }
  python3 -I "$ROOT/tools/compare_retail.py" "$R" "$OUT/port-$f.png" "$OUT/compare-$f" > /dev/null
  echo "frame $f: $(sed -n 3p "$OUT/compare-$f.txt")" | tee -a "$OUT/summary.txt"
done
