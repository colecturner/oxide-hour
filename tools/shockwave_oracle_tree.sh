#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Make an isolated ShockWave oracle tree from the stock one, for retail
# parity checks of ShockWave replays with tools/craft_oracle.sh:
#
#   tools/shockwave_oracle_tree.sh [shockwave-dir] [stock-tree] [new-tree]
#   OXIDE_HOUR_TRACE_ROOT=<new-tree> tools/craft_oracle.sh <rep> <out>
#
# Defaults: assets/shockwave, target/zh-trace, target/zh-trace-sw. The new
# tree is a copy of the stock tree's game/ (without its dumps, logs and
# extra executables; generalszh-rng.exe is kept) and prefix/. Never point it
# at the Steam install. The ShockWave archives are copied in read-only and
# renamed as Shockwave_Lnchr.dat does at launch (X.gib > X.big, so they load
# in retail's archive order), and the three loose stock scripts the launcher
# hides are renamed to .bcs. Nothing in the ShockWave directory is run or
# changed; no executable from it is copied.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SW=${1:-$ROOT/assets/shockwave}
SRC=${2:-$ROOT/target/zh-trace}
Z=${3:-$ROOT/target/zh-trace-sw}
if [ -e "$Z" ]; then echo "$Z exists"; exit 1; fi
[ -f "$SRC/game/generalszh-rng.exe" ] || { echo "no oracle tree at $SRC"; exit 1; }
mkdir -p "$Z"
rsync -a --exclude 'crcdump*' --exclude 'DebugLogFile*' --exclude 'generalszh-*.exe' \
  --exclude '*.log' "$SRC/game/" "$Z/game.tmp/"
mv "$Z/game.tmp" "$Z/game"
cp --reflink=auto "$SRC/game/generalszh-rng.exe" "$Z/game/generalszh-rng.exe"
cp -a --reflink=auto "$SRC/prefix" "$Z/prefix"
# The archives Shockwave_Lnchr.dat renames to .big (not its icon packs).
for gib in '!0Shwpatch' '!Shw_Challenge' '!Shw_ini' '!Shw_maps' '!Shw_scripts' '!Shw_wnd' \
  '!Shw2DArt' '!ShwAudio' '!ShwTextures' '!ShwVoice' '!ShwW3D'; do
  cp "$SW/$gib.gib" "$Z/game/$gib.big"
  chmod 444 "$Z/game/$gib.big"
done
S=$Z/game/Data/Scripts
for f in MultiplayerScripts.scb Scripts.ini SkirmishScripts.scb; do
  [ -e "$S/$f" ] && mv "$S/$f" "$S/${f%.*}.bcs"
done
touch "$Z/KEEP"
echo "made $Z: $(du -sh "$Z/game" | cut -f1) game, $(ls "$Z/game"/*.big | wc -l) archives"
