#!/bin/bash
# retail_crc_trace.sh <replay.rep> <out dir> [until frame]
#
# Produces a retail-equivalent per-frame CRC trace of a Zero Hour 1.04 replay
# with the community GeneralsGameCode "vc6-releaselog" build (VC6, release,
# debug logging on) linked against the static VC6 runtime. Wine's own
# msvcrt.dll changes floating-point results, so the stock (DLL runtime)
# releaselog build mismatches retail under Wine; the static build replays
# the corpus with matching CRCs.
#
# Everything runs in a copy: target/zh-trace/game is a reflink copy of the
# install plus generalszh.exe, and target/zh-trace/prefix is a private Wine
# prefix. Nothing is written into the game installation.
#
# Setup (once):
#   I="$HOME/.local/share/Steam/steamapps/common/Command & Conquer Generals - Zero Hour"
#   mkdir -p target/zh-trace && cp -a --reflink=auto "$I/." target/zh-trace/game
#   cp <static vc6-releaselog generalszh.exe> target/zh-trace/game/
#   (build: CMake preset vc6-releaselog with CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded
#    and RTS_DEBUG_CRASHING=OFF)
# ZH_EXE selects another exe in the game copy (e.g. a DEBUG_RANDOM_LOGIC build).
# Corpus user maps go to the prefix's
#   drive_c/users/steamuser/Documents/Command and Conquer Generals Zero Hour Data/Maps
set -e
REP=$(realpath "$1"); OUT=$(realpath -m "$2"); UNTIL=${3:-2001}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
Z="$ROOT/target/zh-trace"
P="${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton 11.0}/files"
export WINEPREFIX="$Z/prefix" WINEDEBUG=-all PATH="$P/bin:$PATH" \
  WINEDLLPATH="$P/lib/wine:$P/lib64/wine" LD_LIBRARY_PATH="$P/lib:$P/lib64:$LD_LIBRARY_PATH"
[ -d "$WINEPREFIX/drive_c" ] || wine wineboot -i
U="$WINEPREFIX/drive_c/users/steamuser/Documents/Command and Conquer Generals Zero Hour Data"
mkdir -p "$U/Replays/trace"; rm -f "$U/Replays/trace/"*.rep; cp "$REP" "$U/Replays/trace/"
cd "$Z/game"; rm -rf crcdump
wine "${ZH_EXE:-generalszh.exe}" -headless -SaveDebugCRCPerFrame crcdump -DebugCRCUntilFrame "$UNTIL" \
  -LogObjectCRCs -replay 'trace/*.rep' | tee "$Z/last-run.log"
mkdir -p "$OUT"; rm -rf "$OUT/frames"; mv crcdump "$OUT/frames"
cp DebugLogFile_Instance0*.txt "$OUT/" 2>/dev/null || true
echo "trace: $OUT/frames ($(ls "$OUT/frames" | wc -l) frames)"
