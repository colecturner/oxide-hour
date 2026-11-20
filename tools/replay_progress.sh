#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Run every corpus replay until its first recorded MSG_LOGIC_CRC mismatch and
# print one line per replay: the CRC checks matched and the first mismatch.
#
#   tools/replay_progress.sh
#
# Environment (read-only use of your own installation and replay corpus):
#   OXIDE_HOUR_INSTALL         Zero Hour installation
#   OXIDE_HOUR_BASE_INSTALL    Generals installation (default $OXIDE_HOUR_INSTALL/ZH_Generals)
#   OXIDE_HOUR_REPLAY_CORPUS   corpus root holding Replays/
#                              (default reference/checkouts/GeneralsReplays-src/GeneralsZH/1.04)
#   OXIDE_HOUR_TOOLCHAIN       optional toolchain directory, as in ci_local.sh
set -u
cd "$(dirname "$0")/.."
: "${OXIDE_HOUR_INSTALL:?set OXIDE_HOUR_INSTALL to the Zero Hour installation}"
export OXIDE_HOUR_BASE_INSTALL=${OXIDE_HOUR_BASE_INSTALL:-$OXIDE_HOUR_INSTALL/ZH_Generals}
export OXIDE_HOUR_REPLAY_CORPUS=${OXIDE_HOUR_REPLAY_CORPUS:-$PWD/reference/checkouts/GeneralsReplays-src/GeneralsZH/1.04}
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
export CARGO_TARGET_DIR=$PWD/target/allrng TMPDIR=$PWD/target/tmp CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}
mkdir -p target/tmp
cargo build -q --release -p oxide-hour-tools 2>&1 | tail -3
RP=$OXIDE_HOUR_REPLAY_CORPUS/Replays
ls "$RP" | while read -r f; do
  out=$(timeout 1800 "$CARGO_TARGET_DIR/release/oxide-hour-tools" replay "$RP/$f" 2>&1)
  echo "$f | $(echo "$out" | grep -E 'crc checks' | tail -1 | tr '\t' ' ') | $(echo "$out" | grep -E 'MISMATCH|Unsupported|Error|unsupported' | head -1 | tr '\t' ' ' | cut -c1-160)"
done
