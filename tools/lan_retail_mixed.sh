#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# lan_retail_mixed.sh host|join OUTDIR
# lan_retail_mixed.sh check OUTDIR
#
# A mixed LAN game, headless: the retail oracle (the rng build, retail 1.04's
# simulation and lobby) and an Oxide Hour viewer on a private two-host
# network, in a user, network and mount namespace (`unshare -rnm`) with a
# veth pair: retail on 10.66.0.1, the port on 10.66.0.2. Nothing reaches
# the real network, the desktop or the game installation.
#
#   host   retail hosts (Alpine Assault, its defaults) and the port joins
#   join   the port hosts and retail joins from its lobby list
#   check  the port's report, then retail's recording: every CRC frame's
#          values from both players agree and the desync flag is clear
#
# Retail is driven by tools/retail_shell_screenshots.sh's in-exe mouse
# script on a private gamescope display; the port by --lan-auto, its bot
# issuing commands and surrendering at SURRENDER (default 3000) frames.
# Once the port exits, retail gets STOP_GRACE seconds more and is killed.
#
# Output: OUTDIR/port.log, port.report (CRC checks, outcome), the port's
# replay under OUTDIR/config-port/Replays, retail's shots and retail.rep
# (its recording: every MSG_LOGIC_CRC from both players and the header's
# desync flag).
#
# Environment: OXIDE_HOUR_TRACE_ROOT (the oracle tree, as for
# retail_shell_screenshots.sh), OXIDE_HOUR_INSTALL and
# OXIDE_HOUR_BASE_INSTALL, VIEWER (default target/release/oxide-hour-viewer),
# SURRENDER, PORT_ARGS (more viewer flags), PORT_TIMEOUT (default 1200 s),
# LIMIT (retail's, default 1500 s). Needs unshare, ip, nsenter, gamescope
# and cage.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
if [ $# -lt 2 ]; then
  sed -n '2,31p' "$0" >&2
  exit 2
fi
MODE=$1
OUT=$(realpath -m "$2")

if [ "$MODE" = check ]; then
  grep -E '^(net_profile|crc_checks|desync|outcome|frames_run|commands) ' "$OUT/port.report"
  python3 -I - "$OUT/retail.rep" <<'PY'
import struct, sys
d = open(sys.argv[1], "rb").read()
def wide(o):
    while d[o:o + 2] != b"\0\0":
        o += 2
    return o + 2
# GENREP, times, frame duration, desync and quit flags, disconnections.
o = wide(6 + 12 + 2 + 8) + 16              # replay name, SYSTEMTIME
o = wide(wide(o)) + 12                     # versions, number, exe and ini CRC
o = d.index(b"\0", o) + 1                  # game options
o = d.index(b"\0", o) + 1 + 16             # local player, four ints
size = {0: 4, 1: 4, 2: 1, 3: 4, 4: 4, 5: 4, 6: 12, 7: 8, 8: 16, 9: 4, 10: 2}
crcs = {}
while o < len(d):
    frame, kind, player = struct.unpack_from("<3I", d, o)
    o += 12
    n = d[o]
    o += 1
    types = []
    for _ in range(n):
        types += [d[o]] * d[o + 1]
        o += 2
    first = None
    for t in types:
        if first is None:
            first = d[o:o + size[t]]
        o += size[t]
    if kind == 1095:  # MSG_LOGIC_CRC
        crcs.setdefault(frame, set()).add(first)
bad = [f for f, v in crcs.items() if len(v) != 1]
print(f"retail crc_groups {len(crcs)} last {max(crcs, default=0)} "
      f"mismatched {len(bad)} desync {d[18]}")
sys.exit(1 if bad or d[18] or not crcs else 0)
PY
  exit
fi
case $MODE in
  host) PORT_ROLE=join ;;
  join) PORT_ROLE=host ;;
  *)
    sed -n '2,31p' "$0" >&2
    exit 2
    ;;
esac

if [ "${LAN_RETAIL_IN_NS:-0}" != 1 ]; then
  exec env LAN_RETAIL_IN_NS=1 unshare -rnm --fork bash "$0" "$@"
fi
# Inside the namespace: gamescope's Xwayland needs a socket dir it owns.
mount -t tmpfs none /tmp/.X11-unix
ip link set lo up
ip link add vA type veth peer name vB
unshare -n sleep infinity &
HOLD=$!
trap 'kill $HOLD 2>/dev/null || true' EXIT
sleep 0.3
ip link set vB netns "$HOLD"
ip addr add 10.66.0.1/24 dev vA
ip link set vA up
ip route add default dev vA
NSB=/proc/$HOLD/ns/net
nsenter --net="$NSB" sh -c 'ip link set lo up; ip addr add 10.66.0.2/24 dev vB;
  ip link set vB up; ip route add default dev vB'

rm -rf "$OUT"
mkdir -p "$OUT/config-port"
SCRIPT=$OUT/retail.script
# Main loop passes at 1024x768: Multiplayer, Network, then Create Game
# (host) or the first listed game and Join Game (join); the lower-left
# button (Play Game or Accept) is pressed until the game starts.
if [ "$MODE" = host ]; then
  printf '%s\n' '60 move 100 700' '100 click 824 223' '160 click 824 222' \
    '300 click 176 669' '1000 shot options' '1200 click 208 683' '1500 click 208 683' \
    '1800 click 208 683' '2100 click 208 683' > "$SCRIPT"
else
  printf '%s\n' '60 move 100 700' '100 click 824 223' '160 click 824 222' \
    '1400 move 390 181' '1420 click 390 181' '1500 click 398 669' '1600 shot joined' \
    '1700 click 208 683' '2000 click 208 683' '2300 click 208 683' > "$SCRIPT"
fi
STOP_FILE=$OUT/stop OXIDE_HOUR_ORACLE_TIMEOUT=${LIMIT:-1500} SHELL_ARGS=-quickstart \
  bash "$ROOT/tools/headless_display.sh" 1024x768 \
  bash "$ROOT/tools/retail_shell_screenshots.sh" "$SCRIPT" "$OUT" > "$OUT/retail.log" 2>&1 &
RETAIL=$!
# A retail host needs its lobby up before the port looks for games.
if [ "$MODE" = host ]; then sleep 25; else sleep 5; fi
VIEWER=${VIEWER:-$ROOT/target/release/oxide-hour-viewer}
STATUS=0
# shellcheck disable=SC2086
nsenter --net="$NSB" env OXIDE_HOUR_CONFIG_DIR="$OUT/config-port" WLR_BACKENDS=headless \
  WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER_ALLOW_SOFTWARE=1 \
  timeout -k 10 "${PORT_TIMEOUT:-1200}" cage -- "$VIEWER" play --no-audio --no-music \
  --lan-ip 10.66.0.2 --lan-name IronDunes --lan-window 640x400 --lan-auto "$PORT_ROLE" \
  --lan-auto-bot 0 --lan-surrender-at "${SURRENDER:-3000}" --lan-max-frames 100000 \
  --lan-report "$OUT/port.report" ${PORT_ARGS:-} > "$OUT/port.log" 2>&1 || STATUS=$?
echo "port exit $STATUS" >> "$OUT/port.log"
touch "$OUT/stop"
wait "$RETAIL" || true
echo "done: $OUT (check with $0 check $OUT)"
