#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/../env_compat.sh"
# Cross-builds release Windows executables (x86_64-pc-windows-gnu) on Linux
# with rust-lld and the libraries tools/windows/setup_toolchain.sh installs:
#
#   tools/windows/build.sh [cargo subcommand] [cargo args...]
#   tools/windows/build.sh                  (build viewer and tools)
#   tools/windows/build.sh clippy -p oxide-hour-viewer -- -D warnings
#
# Environment:
#   OXIDE_HOUR_TOOLCHAIN  as for tools/ci_local.sh and setup_toolchain.sh.
#   CARGO_TARGET_DIR      default target/windows; executables land in
#                         $CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release.
#   CARGO_BUILD_JOBS      build parallelism (default 4).
set -eu
cd "$(dirname "$0")/../.."
ROOT=$PWD
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
SHIM=${OXIDE_HOUR_TOOLCHAIN:-$ROOT/target/agent-toolchain}/mingw-shim/x86_64-w64-mingw32-dlltool
if [ ! -x "$SHIM" ]; then
  echo "missing $SHIM: run tools/windows/setup_toolchain.sh first" >&2
  exit 1
fi
mkdir -p target/tmp
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$ROOT/target/windows}
export TMPDIR=${TMPDIR:-$ROOT/target/tmp}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=rust-lld
# ld.lld is the stable spelling of rust-lld's GNU (mingw) flavour;
# self-contained links rust-mingw's CRT objects and import libraries.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-Clinker-flavor=ld.lld -Clink-self-contained=yes -Cdlltool=$SHIM"
if [ $# -eq 0 ]; then
  set -- build -p oxide-hour-viewer -p oxide-hour-tools
fi
SUB=$1
shift
cargo "$SUB" --release --target x86_64-pc-windows-gnu "$@"
