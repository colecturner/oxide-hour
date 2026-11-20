#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# compare_shell.sh <script> <out dir>
#
# Walk the port's shell through a script (`oxide-hour-viewer play
# --shell-script`) and compare each screen it saves with retail's
# (<out dir>/retail-NAME.png from tools/retail_shell_screenshots.sh with
# the same script) by tools/compare_retail.py --shell. Writes
# <out dir>/port-NAME.png, compare-NAME-side.png, compare-NAME.txt and
# summary.txt.
#
# Environment: VIEWER (default $CARGO_TARGET_DIR/release/oxide-hour-viewer)
# and SIZE (default the retail shots' size). SKIRMISH_INI: a Skirmish.ini
# copied into the config dir (OXIDE_HOUR_CONFIG_DIR, which must then be
# set) before the run, as tools/retail_shell_screenshots.sh copies it into
# retail's profile.
set -euo pipefail
if [ $# -ne 2 ]; then
  sed -n '2,17p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SCRIPT=$(realpath "$1")
OUT=$(realpath -m "$2")
VIEWER=${VIEWER:-${CARGO_TARGET_DIR:-$ROOT/target}/release/oxide-hour-viewer}
mkdir -p "$OUT"
if [ -n "${SKIRMISH_INI:-}" ]; then
  : "${OXIDE_HOUR_CONFIG_DIR:?SKIRMISH_INI needs OXIDE_HOUR_CONFIG_DIR}"
  mkdir -p "$OXIDE_HOUR_CONFIG_DIR"
  tr -d '\r' < "$SKIRMISH_INI" > "$OXIDE_HOUR_CONFIG_DIR/Skirmish.ini"
fi
mapfile -t NAMES < <(sed 's/#.*//' "$SCRIPT" | awk '$2 == "shot" { print $3 }')
first=$OUT/retail-${NAMES[0]}.png
SIZE=${SIZE:-$( [ -f "$first" ] && magick identify -format '%wx%h' "$first" || echo 1024x768)}
"$VIEWER" play --shell-script "$SCRIPT" --screenshot "$OUT/port.png" --size "$SIZE" \
  --no-audio --no-music > "$OUT/port.log" 2>&1 || {
  echo "the port's shell run failed (see $OUT/port.log)" >&2
  exit 1
}
: > "$OUT/summary.txt"
for n in "${NAMES[@]}"; do
  R=$OUT/retail-$n.png
  if [ ! -f "$R" ]; then
    echo "$n: no $R (run tools/retail_shell_screenshots.sh first)" | tee -a "$OUT/summary.txt"
    continue
  fi
  python3 -I "$ROOT/tools/compare_retail.py" --shell "$R" "$OUT/port-$n.png" "$OUT/compare-$n" > /dev/null
  echo "$n: $(sed -n 3p "$OUT/compare-$n.txt" | sed 's/ over.*//')" | tee -a "$OUT/summary.txt"
done
