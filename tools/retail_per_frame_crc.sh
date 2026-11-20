#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# retail_per_frame_crc.sh <replay.rep> <out dir> [from frame] [until frame]
#
# Produce per-frame retail object CRCs for a replay.  The community build
# normally computes the logic CRC every 100 frames; this copies the replay
# with its GameInfo CRC interval changed from C=100 to C=001 (the same byte
# length), and copies the oracle executable with the CRC-mismatch pause
# skipped, so every frame is logged even though the recorded CRC queue no
# longer lines up.
#
# The game copy and Wine prefix are the ones set up by tools/retail_crc_trace.sh:
#   target/zh-trace/game   reflinked copy of the installation plus the oracle exe
#   target/zh-trace/prefix private Wine prefix
# Nothing is written into the game installation.  Set OXIDE_HOUR_TRACE_ROOT
# to use another target/zh-trace tree (for example the main checkout's when
# running from a worktree).  ZH_EXE names the oracle executable in the game
# copy; the pause branch is located by signature (or16 and the rng build).
#
# Output: <out dir>/frames/DebugFrame_%06d.txt and the instance logs.
set -euo pipefail

if [ $# -lt 2 ]; then
  sed -n '2,24p' "$0" >&2
  exit 2
fi

REP=$(realpath "$1")
OUT=$(realpath -m "$2")
FROM=${3:-0}
UNTIL=${4:-4000}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
Z=${OXIDE_HOUR_TRACE_ROOT:-$ROOT/target/zh-trace}
GAME=$Z/game
ZH_EXE=${ZH_EXE:-generalszh-or16.exe}

if [ ! -d "$GAME" ]; then
  cat >&2 <<EOF
error: no game copy at $GAME
Set up the trace copy once, as tools/retail_crc_trace.sh documents:
  mkdir -p "$Z"
  cp -a --reflink=auto "\$OXIDE_HOUR_INSTALL/." "$GAME"
  cp <static vc6-releaselog generalszh.exe> "$GAME/"
EOF
  exit 1
fi
if [ ! -f "$GAME/$ZH_EXE" ]; then
  echo "error: $GAME/$ZH_EXE is missing" >&2
  exit 1
fi

mkdir -p "$OUT"
PATCHED_REP="$OUT/replay-c001.rep"
PATCHED_EXE="$GAME/generalszh-perframe.exe"

# Same byte length, so the rest of the replay header stays put.
python3 - "$REP" "$PATCHED_REP" <<'PY'
import sys
src, dst = sys.argv[1], sys.argv[2]
data = open(src, "rb").read()
old = b"C=100;"
if data.count(old) != 1:
    raise SystemExit("expected exactly one C=100; in the replay GameInfo")
data = data.replace(old, b"C=001;", 1)
open(dst, "wb").write(data)
PY

# The oracle build's RecorderClass::handleCRCMessage (or16 addresses):
#   005f7232  mov edx,[ecx]; call [edx+0x100]   ; winGetFocus()
#   005f723a  test eax,eax
#   005f723c  75 13   jne +0x13             ; focused: no pause
# Change jne to jmp so a mismatch never calls setGamePaused.  The branch is
# found by its byte signature, which is unique in each oracle build (or16,
# and the rng build that matches retail), rather than by address.
cp -f "$GAME/$ZH_EXE" "$PATCHED_EXE"
python3 - "$PATCHED_EXE" <<'PY'
import sys
path = sys.argv[1]
data = bytearray(open(path, "rb").read())
sig = b"\x8b\x11\xff\x92\x00\x01\x00\x00\x85\xc0\x75\x13"
at = data.find(sig)
if at < 0 or data.find(sig, at + 1) >= 0:
    raise SystemExit("oracle exe does not have exactly one CRC-pause branch signature")
data[at + len(sig) - 2] = 0xEB
open(path, "wb").write(data)
PY

P="${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton 11.0}/files"
export WINEPREFIX=${WINEPREFIX:-$Z/prefix} WINEDEBUG=-all
export PATH="$P/bin:$PATH"
export WINEDLLPATH="$P/lib/wine:$P/lib64/wine"
export LD_LIBRARY_PATH="$P/lib:$P/lib64:${LD_LIBRARY_PATH:-}"
[ -d "$WINEPREFIX/drive_c" ] || wine wineboot -i
U="$WINEPREFIX/drive_c/users/steamuser/Documents/Command and Conquer Generals Zero Hour Data"
mkdir -p "$U/Replays/perframe"
rm -f "$U/Replays/perframe/"*.rep
cp "$PATCHED_REP" "$U/Replays/perframe/perframe.rep"

cd "$GAME"
rm -rf crcdump-perframe
# The game plays the replay to its end; once the last requested frame is
# written there is nothing more to log, so stop this prefix's Wine server
# then (unless OXIDE_HOUR_TRACE_FULL is set).
if [ -z "${OXIDE_HOUR_TRACE_FULL:-}" ]; then
  LAST=$(printf 'crcdump-perframe/DebugFrame_%06d.txt' $((UNTIL - 1)))
  ( until [ -f "$LAST" ]; do sleep 5; done; sleep 15; wineserver -k ) &
  WATCH=$!
fi
wine "$(basename "$PATCHED_EXE")" -headless \
  -SaveDebugCRCPerFrame crcdump-perframe \
  -DebugCRCFromFrame "$FROM" -DebugCRCUntilFrame "$UNTIL" \
  -LogObjectCRCs -replay 'perframe/*.rep' || true
[ -n "${WATCH:-}" ] && kill "$WATCH" 2>/dev/null || true

rm -rf "$OUT/frames"
mv crcdump-perframe "$OUT/frames"
cp DebugLogFile_Instance0*.txt "$OUT/" 2>/dev/null || true
echo "per-frame trace: $OUT/frames ($(ls "$OUT/frames" | wc -l) frames)"
