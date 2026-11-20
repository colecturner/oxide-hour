#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# craft_oracle.sh <crafted.rep> <out dir> [oracle exe]
#
# Play a replay written by `craft-replay` in the retail oracle and keep the
# full logic CRC of every frame. A crafted replay has no MSG_LOGIC_CRC
# records, so the oracle's own per-frame CRCs are the ground truth: the
# replay is copied with C=100 changed to C=001, and the oracle exe with the
# CRC-mismatch pause skipped (as tools/retail_per_frame_crc.sh does).
#
# OXIDE_HOUR_TRACE_ROOT names the oracle tree (default target/zh-trace: its
# game/ copy and prefix/; use target/zh-trace-s1 or -s2 for another slot,
# and run under that slot's flock). Nothing is written to the installation.
#
# Output: <out dir>/oracle-crcs.txt, one "frame CRC" line per frame, from
# the log's "Appended Playback CRC on frame N" lines. Object dumps are only
# written for frames 1..2 and are deleted afterwards. The prefix is stopped
# once the header's last frame is logged.
set -euo pipefail
if [ $# -lt 2 ]; then
  sed -n '2,17p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
REP=$(realpath "$1")
OUT=$(realpath -m "$2")
EXE=${3:-generalszh-rng.exe}
Z=${OXIDE_HOUR_TRACE_ROOT:-$ROOT/target/zh-trace}
GAME=$Z/game
mkdir -p "$OUT"
python3 -I - "$REP" "$OUT/replay-c001.rep" <<'PY'
import sys
d = open(sys.argv[1], "rb").read()
if d.count(b"C=100;") != 1:
    raise SystemExit("expected exactly one C=100; in the replay GameInfo")
open(sys.argv[2], "wb").write(d.replace(b"C=100;", b"C=001;", 1))
PY
# The header's frame count (GENREP, two time_t, then frameDuration).
END=$(python3 -I -c 'import struct,sys; print(struct.unpack_from("<I", open(sys.argv[1],"rb").read(), 14)[0])' "$REP")
PEXE=generalszh-crafted.exe
cp -f "$GAME/$EXE" "$GAME/$PEXE"
python3 -I - "$GAME/$PEXE" <<'PY'
import sys
p = sys.argv[1]
d = bytearray(open(p, "rb").read())
sig = b"\x8b\x11\xff\x92\x00\x01\x00\x00\x85\xc0\x75\x13"
at = d.find(sig)
if at < 0 or d.find(sig, at + 1) >= 0:
    raise SystemExit("oracle exe does not have exactly one CRC-pause branch signature")
d[at + len(sig) - 2] = 0xEB
open(p, "wb").write(d)
PY
P="${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton 11.0}/files"
export WINEPREFIX=$Z/prefix WINEDEBUG=-all
export PATH="$P/bin:$PATH" WINEDLLPATH="$P/lib/wine:$P/lib64/wine"
export LD_LIBRARY_PATH="$P/lib:$P/lib64:${LD_LIBRARY_PATH:-}"
U="$WINEPREFIX/drive_c/users/steamuser/Documents/Command and Conquer Generals Zero Hour Data"
mkdir -p "$U/Replays/perframe"
rm -f "$U/Replays/perframe/"*.rep
cp "$OUT/replay-c001.rep" "$U/Replays/perframe/perframe.rep"
cd "$GAME"
rm -rf crcdump-crafted
rm -f DebugLogFile_Instance0*.txt
LIMIT=${OXIDE_HOUR_ORACLE_TIMEOUT:-2400}
(
  t=0
  until tr -d '\r' 2>/dev/null < DebugLogFile_Instance02.txt |
    grep -q "Appended Playback CRC on frame $END:" || [ $t -ge "$LIMIT" ]; do
    sleep 5
    t=$((t + 5))
  done
  sleep 5
  wineserver -k
) &
WATCH=$!
START=$(date +%s)
wine "$PEXE" -headless -SaveDebugCRCPerFrame crcdump-crafted \
  -DebugCRCFromFrame 1 -DebugCRCUntilFrame 2 \
  -LogObjectCRCs -replay 'perframe/*.rep' > "$OUT/oracle-stdout.txt" 2>&1 || true
kill "$WATCH" 2>/dev/null || true
tr -d '\r' < DebugLogFile_Instance02.txt |
  grep -oE "Appended Playback CRC on frame [0-9]+: [0-9A-F]+" |
  awk '{gsub(":","",$6); print $6, $7}' > "$OUT/oracle-crcs.txt"
rm -rf crcdump-crafted
echo "oracle: $(wc -l < "$OUT/oracle-crcs.txt") CRC frames (last frame $END) in $(( $(date +%s) - START )) s"
