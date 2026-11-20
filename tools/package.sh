#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Builds the single-file game: the release viewer for Linux and Windows,
# each with a content pack of the installation plus a data mod appended.
#
#   tools/package.sh [--linux-only] [--check] [--no-pack]
#
# Writes (all under target/, never committable, since a pack holds the
# game's own assets):
#   target/packs/<profile>.idpk                    the content pack
#   target/dist/oxide-hour-<version>-linux         viewer + pack
#   target/dist/oxide-hour-<version>-windows.exe   viewer.exe + pack
#                                                  (x86_64-pc-windows-gnu)
#   target/dist/SHA256SUMS                         of the files above
#   target/dist/oxide-hour-linux, oxide-hour.exe   links to the newest pair
#
# --no-pack writes oxide-hour-<version>-{linux,windows.exe}-nopack instead:
# the viewer alone, holding none of the game's files, which finds an owned
# installation (OXIDE_HOUR_INSTALL, else the Steam libraries or, on Windows,
# the retail installer's registry key). Only these can be given to others.
#
# A packaged program needs no installation: with no OXIDE_HOUR_* setting it
# mounts <program>.idpk beside it if present, else the pack inside it.
#
# <version> is the workspace version and the commit (0.1.0+1a2b3c4d, with
# .dirty for uncommitted changes), or OXIDE_HOUR_VERSION; the binaries print
# it for --version. The build is reproducible: paths of the machine are
# remapped (--remap-path-prefix), so two builds of one commit, from any
# checkout, are byte for byte the same. See RELEASING.md.
#
# Environment:
#   OXIDE_HOUR_INSTALL       Zero Hour directory (required unless --no-pack)
#   OXIDE_HOUR_BASE_INSTALL  Generals directory (default: none)
#   OXIDE_HOUR_MOD_DIR       mod laid over the game (default: assets/shockwave
#                            when it exists, else the stock game)
#   OXIDE_HOUR_VERSION       the version to embed (default: see above)
#   OXIDE_HOUR_TOOLCHAIN     directory holding cargo/ and rustup/, as for
#                            tools/ci_local.sh (optional)
#   CARGO_TARGET_DIR         default target; Windows builds go to its
#                            x86_64-pc-windows-gnu/release
#   CARGO_BUILD_JOBS         default 4
#   OXIDE_HOUR_PACK_DIR      default target/packs
#   OXIDE_HOUR_DIST_DIR      default target/dist
#
# The Windows build links with rust-lld and rust-mingw's self-contained
# libraries; it needs the x86_64-pc-windows-gnu target and the dlltool shim
# at $OXIDE_HOUR_TOOLCHAIN/mingw-shim/x86_64-w64-mingw32-dlltool (made by
# the Windows toolchain setup). --check also compares the pack with the
# directories it came from, byte for byte.
set -eu
cd "$(dirname "$0")/.."
ROOT=$PWD
WINDOWS=1
CHECK=0
NOPACK=0
for arg in "$@"; do
  case $arg in
    --linux-only) WINDOWS=0 ;;
    --check) CHECK=1 ;;
    --no-pack) NOPACK=1 ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done
if [ $NOPACK = 0 ]; then
  : "${OXIDE_HOUR_INSTALL:?set OXIDE_HOUR_INSTALL to the Zero Hour directory}"
fi
BASE=${OXIDE_HOUR_BASE_INSTALL:-}
if [ -z "${OXIDE_HOUR_MOD_DIR+x}" ] && [ -d "$ROOT/assets/shockwave" ]; then
  export OXIDE_HOUR_MOD_DIR=$ROOT/assets/shockwave
fi
PROFILE=stock
[ -n "${OXIDE_HOUR_MOD_DIR:-}" ] && PROFILE=$(basename "$OXIDE_HOUR_MOD_DIR")
TOOLCHAIN=${OXIDE_HOUR_TOOLCHAIN:-$ROOT/target/agent-toolchain}
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT/target}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}
PACKS=${OXIDE_HOUR_PACK_DIR:-$ROOT/target/packs}
DIST=${OXIDE_HOUR_DIST_DIR:-$ROOT/target/dist}
mkdir -p target/tmp "$PACKS" "$DIST"
export TMPDIR=${TMPDIR:-$ROOT/target/tmp}
# Never leave a debug-info build in the package.
unset CARGO_PROFILE_RELEASE_DEBUG

if [ -z "${OXIDE_HOUR_VERSION:-}" ]; then
  workspace=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
  commit=$(git rev-parse --short=8 HEAD)
  dirty=
  git diff --quiet HEAD -- || dirty=.dirty
  OXIDE_HOUR_VERSION=$workspace+$commit$dirty
fi
export OXIDE_HOUR_VERSION
VERSION=$OXIDE_HOUR_VERSION
echo "== version $VERSION"

# Reproducible builds: the paths of this checkout, the target directory
# (build scripts' OUT_DIR, which include!() names), the cargo registry and
# the toolchain are remapped, so panic messages and file!() hold no path of
# the machine (later prefixes win, so the nested ones come last). The flags
# go through CARGO_ENCODED_RUSTFLAGS (unit-separated) so paths with spaces
# survive; RUSTFLAGS would split them. The Windows link also leaves out the
# PE header's link time (lld's --no-insert-timestamp).
US=$'\x1f'
REMAP="--remap-path-prefix=$ROOT=/oxide-hour"
REMAP+="$US--remap-path-prefix=$CARGO_TARGET_DIR=/target"
REMAP+="$US--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
REMAP+="$US--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup"

echo "== Linux release build"
CARGO_ENCODED_RUSTFLAGS=$REMAP cargo build --release -p oxide-hour-viewer -p oxide-hour-tools
TOOLS=$CARGO_TARGET_DIR/release/oxide-hour-tools
if [ $WINDOWS = 1 ]; then
  echo "== Windows release build"
  SHIM=$TOOLCHAIN/mingw-shim/x86_64-w64-mingw32-dlltool
  if [ ! -x "$SHIM" ]; then
    echo "missing $SHIM (the Windows toolchain setup makes it); or pass --linux-only" >&2
    exit 1
  fi
  CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=rust-lld \
  CARGO_ENCODED_RUSTFLAGS="-Clinker-flavor=ld.lld$US-Clink-self-contained=yes$US-Cdlltool=$SHIM$US-Clink-arg=--no-insert-timestamp$US$REMAP" \
    cargo build --release --target x86_64-pc-windows-gnu -p oxide-hour-viewer
fi

LINUX_OUT=$DIST/oxide-hour-$VERSION-linux
WINDOWS_OUT=$DIST/oxide-hour-$VERSION-windows.exe
VIEWER_LINUX=$CARGO_TARGET_DIR/release/oxide-hour-viewer
VIEWER_WINDOWS=$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/oxide-hour-viewer.exe
if [ $NOPACK = 1 ]; then
  echo "== asset-free programs"
  LINUX_OUT+=-nopack
  WINDOWS_OUT=$DIST/oxide-hour-$VERSION-windows-nopack.exe
  cp "$VIEWER_LINUX" "$LINUX_OUT"
  [ $WINDOWS = 1 ] && cp "$VIEWER_WINDOWS" "$WINDOWS_OUT"
else
  PACK=$PACKS/$PROFILE.idpk
  echo "== content pack $PACK (${OXIDE_HOUR_MOD_DIR:-stock game})"
  "$TOOLS" pack "$OXIDE_HOUR_INSTALL" "$PACK.part" ${BASE:+"$BASE"}
  mv "$PACK.part" "$PACK"
  if [ $CHECK = 1 ]; then
    "$TOOLS" pack-check "$OXIDE_HOUR_INSTALL" "$PACK" ${BASE:+"$BASE"}
  fi
  echo "== packages"
  "$TOOLS" embed-pack "$VIEWER_LINUX" "$PACK" "$LINUX_OUT"
  ln -sfn "$(basename "$LINUX_OUT")" "$DIST/oxide-hour-linux"
  if [ $WINDOWS = 1 ]; then
    "$TOOLS" embed-pack "$VIEWER_WINDOWS" "$PACK" "$WINDOWS_OUT"
    ln -sfn "$(basename "$WINDOWS_OUT")" "$DIST/oxide-hour.exe"
  fi
fi
# The checksums of every versioned file in the directory, newest included.
( cd "$DIST" && find . -maxdepth 1 -type f -name 'oxide-hour-*' -printf '%f\n' | sort \
    | xargs -r sha256sum > SHA256SUMS )
ls -l "$DIST"
