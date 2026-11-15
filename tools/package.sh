#!/bin/bash
# Builds the single-file game: the release viewer for Linux and Windows,
# each with a content pack of the installation plus a data mod appended.
#
#   tools/package.sh [--linux-only] [--check]
#
# Writes (all under target/, never committable, since a pack holds the
# game's own assets):
#   target/packs/<profile>.idpk     the content pack
#   target/dist/iron-dunes-linux    viewer + pack
#   target/dist/iron-dunes.exe      viewer.exe + pack (x86_64-pc-windows-gnu)
#
# A packaged program needs no installation: with no IRON_DUNES_* setting it
# mounts <program>.idpk beside it if present, else the pack inside it.
#
# Environment:
#   IRON_DUNES_INSTALL       Zero Hour directory (required)
#   IRON_DUNES_BASE_INSTALL  Generals directory (default: none)
#   IRON_DUNES_MOD_DIR       mod laid over the game (default: assets/shockwave
#                            when it exists, else the stock game)
#   IRON_DUNES_TOOLCHAIN     directory holding cargo/ and rustup/, as for
#                            tools/ci_local.sh (optional)
#   CARGO_TARGET_DIR         default target; Windows builds go to its
#                            x86_64-pc-windows-gnu/release
#   CARGO_BUILD_JOBS         default 4
#   IRON_DUNES_PACK_DIR      default target/packs
#   IRON_DUNES_DIST_DIR      default target/dist
#
# The Windows build links with rust-lld and rust-mingw's self-contained
# libraries; it needs the x86_64-pc-windows-gnu target and the dlltool shim
# at $IRON_DUNES_TOOLCHAIN/mingw-shim/x86_64-w64-mingw32-dlltool (made by
# the Windows toolchain setup). --check also compares the pack with the
# directories it came from, byte for byte.
set -eu
cd "$(dirname "$0")/.."
ROOT=$PWD
WINDOWS=1
CHECK=0
for arg in "$@"; do
  case $arg in
    --linux-only) WINDOWS=0 ;;
    --check) CHECK=1 ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done
: "${IRON_DUNES_INSTALL:?set IRON_DUNES_INSTALL to the Zero Hour directory}"
BASE=${IRON_DUNES_BASE_INSTALL:-}
if [ -z "${IRON_DUNES_MOD_DIR+x}" ] && [ -d "$ROOT/assets/shockwave" ]; then
  export IRON_DUNES_MOD_DIR=$ROOT/assets/shockwave
fi
PROFILE=stock
[ -n "${IRON_DUNES_MOD_DIR:-}" ] && PROFILE=$(basename "$IRON_DUNES_MOD_DIR")
TOOLCHAIN=${IRON_DUNES_TOOLCHAIN:-$ROOT/target/agent-toolchain}
if [ -n "${IRON_DUNES_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$IRON_DUNES_TOOLCHAIN/cargo RUSTUP_HOME=$IRON_DUNES_TOOLCHAIN/rustup
  export PATH=$IRON_DUNES_TOOLCHAIN/cargo/bin:$PATH
fi
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT/target}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}
PACKS=${IRON_DUNES_PACK_DIR:-$ROOT/target/packs}
DIST=${IRON_DUNES_DIST_DIR:-$ROOT/target/dist}
mkdir -p target/tmp "$PACKS" "$DIST"
export TMPDIR=${TMPDIR:-$ROOT/target/tmp}
# Never leave a debug-info build in the package.
unset CARGO_PROFILE_RELEASE_DEBUG

echo "== Linux release build"
cargo build --release -p iron-dunes-viewer -p iron-dunes-tools
TOOLS=$CARGO_TARGET_DIR/release/iron-dunes-tools
if [ $WINDOWS = 1 ]; then
  echo "== Windows release build"
  SHIM=$TOOLCHAIN/mingw-shim/x86_64-w64-mingw32-dlltool
  if [ ! -x "$SHIM" ]; then
    echo "missing $SHIM (the Windows toolchain setup makes it); or pass --linux-only" >&2
    exit 1
  fi
  CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=rust-lld \
  CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-Clinker-flavor=ld.lld -Clink-self-contained=yes -Cdlltool=$SHIM" \
    cargo build --release --target x86_64-pc-windows-gnu -p iron-dunes-viewer
fi

PACK=$PACKS/$PROFILE.idpk
echo "== content pack $PACK (${IRON_DUNES_MOD_DIR:-stock game})"
"$TOOLS" pack "$IRON_DUNES_INSTALL" "$PACK.part" ${BASE:+"$BASE"}
mv "$PACK.part" "$PACK"
if [ $CHECK = 1 ]; then
  "$TOOLS" pack-check "$IRON_DUNES_INSTALL" "$PACK" ${BASE:+"$BASE"}
fi

echo "== packages"
"$TOOLS" embed-pack "$CARGO_TARGET_DIR/release/iron-dunes-viewer" "$PACK" "$DIST/iron-dunes-linux"
if [ $WINDOWS = 1 ]; then
  "$TOOLS" embed-pack "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/iron-dunes-viewer.exe" "$PACK" "$DIST/iron-dunes.exe"
fi
ls -l "$DIST"
