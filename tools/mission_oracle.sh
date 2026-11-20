#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# mission_oracle.sh <map path in the game, e.g. 'Maps\MD_USA01\MD_USA01.map'> <out dir> <frames>
#
# Run a campaign or challenge map in the retail oracle with no player input,
# as the debug-only `-file` starts one, and keep its logic CRC for every
# frame up to <frames>. Retail never records single player games
# (Recorder.cpp:487), and a replay is always a multiplayer session, which
# turns a mission map into a skirmish (Recorder.cpp:1589-1600,
# GameLogic.cpp:1313-1316). A map started from the command line is a real
# GAME_SINGLE_PLAYER game: MSG_NEW_GAME(GAME_SINGLE_PLAYER,
# DIFFICULTY_NORMAL, 0), InitRandom(0) and no current campaign
# (GameEngine.cpp:693-714). Release builds lack `-file`, so the oracle exe
# is patched (tools/mission_oracle/mkmission.py) to send `-replay`'s
# argument to m_initialFile instead. A solo game in the DEBUG_CRC build
# computes the CRC every REPLAY_CRC_INTERVAL frames inside the
# -DebugCRCFromFrame window (GameLogic.cpp:3762-3789); the interval is 1.
#
# OXIDE_HOUR_MISSION_DIFFICULTY (easy, normal or hard; default normal)
# starts the game at that difficulty instead, as the shell's campaign start
# sends it in MSG_NEW_GAME (MainMenu.cpp:330-342); compare with
# `mission-crcs --difficulty` at the same one.
#
# OXIDE_HOUR_CHALLENGE_GENERAL=N with OXIDE_HOUR_CHALLENGE_MISSION=K (stock
# generalszh-rng.exe only) starts a General's Challenge game instead, as the
# challenge menu's play button does: general N's challenge campaign is
# current at its mission K, whose map must be <map>, and the challenge game
# info's one slot is the general's (ChallengeMenu.cpp:180-197, 661-694).
# Its load screen skips the Bink movie, which crashes a headless run
# (client-only; see mkmission.py). Compare with `mission-crcs --general N`.
#
# OXIDE_HOUR_TRACE_ROOT names the oracle tree (default target/zh-trace-np).
# OXIDE_HOUR_MOD_DIR, when set, is the ShockWave oracle tree's game dir
# (tools/shockwave_oracle_tree.sh). Nothing is written to the installation.
#
# Output: <out dir>/oracle-crcs.txt, one "frame CRC" line per frame.
# Compare with the port's `oxide-hour-tools mission-crcs` output using
# tools/craft_compare.py.
set -euo pipefail
if [ $# -lt 3 ]; then
  sed -n '2,33p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
MAP=$1
OUT=$(realpath -m "$2")
END=$3
Z=${OXIDE_HOUR_TRACE_ROOT:-$ROOT/target/zh-trace-np}
GAME=${OXIDE_HOUR_ORACLE_GAME:-$Z/game}
SRC=${OXIDE_HOUR_ORACLE_EXE:-generalszh-rng.exe}
mkdir -p "$OUT"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
PEXE=generalszh-mission.exe
case "${OXIDE_HOUR_MISSION_DIFFICULTY:-normal}" in
  easy) DIFF=0 ;;
  normal) DIFF=1 ;;
  hard) DIFF=2 ;;
  *)
    echo "OXIDE_HOUR_MISSION_DIFFICULTY must be easy, normal or hard" >&2
    exit 2
    ;;
esac
CHALLENGE=()
if [ -n "${OXIDE_HOUR_CHALLENGE_GENERAL:-}" ]; then
  CHALLENGE=("$OXIDE_HOUR_CHALLENGE_GENERAL" "${OXIDE_HOUR_CHALLENGE_MISSION:?OXIDE_HOUR_CHALLENGE_MISSION is needed with a general}")
fi
python3 -I "$ROOT/tools/mission_oracle/mkmission.py" "$GAME/$SRC" "$GAME/$PEXE" "$DIFF" "${CHALLENGE[@]}" > /dev/null
P="${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton 11.0}/files"
export WINEPREFIX=$Z/prefix WINEDEBUG=-all
export PATH="$P/bin:$PATH" WINEDLLPATH="$P/lib/wine:$P/lib64/wine"
export LD_LIBRARY_PATH="$P/lib:$P/lib64:${LD_LIBRARY_PATH:-}"
cd "$GAME"
rm -rf DebugLogFile_Instance0*.txt crcdump-mission
LIMIT=${OXIDE_HOUR_ORACLE_TIMEOUT:-3600}
(
  t=0
  # The debug log flushes late while object CRCs are logged, so a dump
  # run stops on its last DebugFrame file instead.
  LAST=$(printf 'crcdump-mission/DebugFrame_%06d.txt' "$END")
  # The newest frame the log has reached. The log is read by grep itself:
  # under pipefail a `cat | grep -q` pipeline fails with SIGPIPE once the
  # log is large (ShockWave's always is), so it never saw the stop line.
  # After the -DebugCRCUntilFrame window the CRC is still logged every
  # 100 frames, so a frame past END also means END has been written.
  reached() {
    grep -aohE 'Appended CRC on frame [0-9]+' DebugLogFile_Instance0*.txt 2>/dev/null |
      awk '{n = $5 + 0; if (n > m) m = n} END {print m + 0}' || true
  }
  until [ -n "${OXIDE_HOUR_ORACLE_DUMP:-}" ] && [ -s "$LAST" ] ||
    { [ -z "${OXIDE_HOUR_ORACLE_DUMP:-}" ] && [ "$(reached)" -ge "$END" ]; } ||
    [ $t -ge "$LIMIT" ]; do
    sleep 5
    t=$((t + 5))
  done
  sleep 5
  wineserver -k
) &
WATCH=$!
START=$(date +%s)
# OXIDE_HOUR_ORACLE_DUMP=FROM: also write the object CRC dumps
# (DebugFrame_%06d.txt) from frame FROM to <frames> into <out dir>/dump.
FROM=1
DUMP=()
if [ -n "${OXIDE_HOUR_ORACLE_DUMP:-}" ]; then
  FROM=$OXIDE_HOUR_ORACLE_DUMP
  rm -rf crcdump-mission
  DUMP=(-SaveDebugCRCPerFrame crcdump-mission -LogObjectCRCs)
fi
wine "$PEXE" -headless "${DUMP[@]}" -ReplayCRCInterval 1 -DebugCRCFromFrame "$FROM" \
  -DebugCRCUntilFrame $((END + 1)) -replay "$MAP" > "$OUT/oracle-stdout.txt" 2>&1 || true
kill "$WATCH" 2>/dev/null || true
if [ ${#DUMP[@]} -gt 0 ]; then
  rm -rf "$OUT/dump"
  mv crcdump-mission "$OUT/dump" 2>/dev/null || true
fi
cat DebugLogFile_Instance0*.txt | tr -d '\r' |
  grep -oE "Appended CRC on frame [0-9]+: [0-9A-F]+" |
  awk '{gsub(":","",$5); print $5, $6}' > "$OUT/oracle-crcs.txt"
cat DebugLogFile_Instance0*.txt | tr -d '\r' > "$OUT/oracle-log.txt"
rm -f "$PEXE"
echo "oracle: $(wc -l < "$OUT/oracle-crcs.txt") CRC frames (asked $END) in $(( $(date +%s) - START )) s"
