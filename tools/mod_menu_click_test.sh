#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Click the Options screen's mod button and Accept with `play --shell-script`,
# and check that IronDunes.ini was written and the viewer restarted with the
# other profile. Needs the shell script step (`--shell-script`) and, for the
# ShockWave directory, OXIDE_HOUR_INSTALL and OXIDE_HOUR_MOD_DIR.
#
#   tools/mod_menu_click_test.sh <viewer> [config-dir]
#
# The click coordinates are for the default 1280x800 window. The restart runs
# the same script again, so the run is cut off after a few seconds; the log
# must show the first restart and IronDunes.ini must then name a mod.
set -eu
VIEWER=${1:?usage: mod_menu_click_test.sh <viewer> [config-dir]}
CONFIG=${2:-$(mktemp -d)}
export OXIDE_HOUR_CONFIG_DIR=$CONFIG
SCRIPT=$(mktemp)
cat >"$SCRIPT" <<'EOF'
5 click 1030 339   # main menu: Options
10 click 816 451   # options: the mod button
15 click 626 725   # options: Accept (saves, restarts)
EOF
LOG=$(mktemp)
timeout "${SECONDS_LIMIT:-12}" "$VIEWER" play --no-audio --shell-script "$SCRIPT" >"$LOG" 2>&1 || true
grep -E '^mod:' "$LOG" | head -4
grep -q '^mod: switching to' "$LOG" || { echo "FAIL: no switch"; exit 1; }
[ "$(grep -c '^mod: running the' "$LOG")" -ge 2 ] || { echo "FAIL: no restart"; exit 1; }
grep -E '^Mod = ' "$CONFIG/IronDunes.ini"
echo "ok"
