#!/bin/bash
# Headless 1v1 skirmish on every map in tools/skirmish_maps.txt, with the
# factions rotating, four games at a time. Each line reports how the game
# ended; "no stop" means it ran the full frame budget without error.
#
#   tools/skirmish_matrix.sh [outdir] [frames]   (defaults: target/matrix-logs 30000)
#
# Environment: IRON_DUNES_INSTALL, IRON_DUNES_BASE_INSTALL and
# IRON_DUNES_TOOLCHAIN as in replay_progress.sh.
set -u
cd "$(dirname "$0")/.."
OUT=${1:-$PWD/target/matrix-logs}; FR=${2:-30000}; mkdir -p "$OUT" target/tmp
: "${IRON_DUNES_INSTALL:?set IRON_DUNES_INSTALL to the Zero Hour installation}"
export IRON_DUNES_BASE_INSTALL=${IRON_DUNES_BASE_INSTALL:-$IRON_DUNES_INSTALL/ZH_Generals}
if [ -n "${IRON_DUNES_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$IRON_DUNES_TOOLCHAIN/cargo RUSTUP_HOME=$IRON_DUNES_TOOLCHAIN/rustup
  export PATH=$IRON_DUNES_TOOLCHAIN/cargo/bin:$PATH
fi
export CARGO_TARGET_DIR=$PWD/target/matrix TMPDIR=$PWD/target/tmp CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6}
cargo test --release -p oxide-hour-logic --test skirmish_headless_gate --no-run > "$OUT/build.log" 2>&1 || { echo BUILD FAILED; exit 1; }
F=(FactionAmerica FactionChina FactionGLA FactionAmericaAirForceGeneral FactionAmericaLaserGeneral FactionAmericaSuperWeaponGeneral FactionChinaTankGeneral FactionChinaInfantryGeneral FactionChinaNukeGeneral FactionGLAToxinGeneral FactionGLADemolitionGeneral FactionGLAStealthGeneral)
i=0; while read -r m; do h=${F[$((i%12))]}; a=${F[$(((i*5+7)%12))]}; echo "$m|$h|$a"; i=$((i+1)); done < tools/skirmish_maps.txt > "$OUT/jobs"
one() { IFS='|' read -r M H A <<<"$1"; n=${M// /_}
  IRON_DUNES_MAP="$M" IRON_DUNES_HUMAN_FACTION=$H IRON_DUNES_AI_FACTION=$A IRON_DUNES_FRAMES=$FR timeout 3600 cargo test -q --release -p oxide-hour-logic --test skirmish_headless_gate -- --nocapture > "$OUT/$n.log" 2>&1
  s=$(grep -hE '^no stop|stop at frame|first stop|^Error|Unsupported' "$OUT/$n.log" | head -2 | tr '\n' ' ' | cut -c1-300); echo "$n [$H vs $A]: $s"; }
export -f one; export OUT FR
xargs -d '\n' -P4 -I{} bash -c 'one "$@"' _ {} < "$OUT/jobs"
echo MATRIX DONE
