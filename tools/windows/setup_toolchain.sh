#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/../env_compat.sh"
# One-time (idempotent) setup for cross-building the Windows viewer and
# tools on Linux, with no system packages and no mingw gcc, clang or zig:
#
#   tools/windows/setup_toolchain.sh
#
# Environment:
#   OXIDE_HOUR_TOOLCHAIN  optional directory holding cargo/ and rustup/
#                         (e.g. target/agent-toolchain); otherwise the rustup
#                         and cargo on PATH are used. The dlltool shim goes to
#                         $OXIDE_HOUR_TOOLCHAIN/mingw-shim, else
#                         target/agent-toolchain/mingw-shim.
#
# Pieces and where they come from:
# 1. The x86_64-pc-windows-gnu standard library: `rustup target add`
#    (rust-std, MIT/Apache-2.0). It ships only crt2.o and dllcrt2.o.
# 2. The mingw-w64 runtime and import libraries (libmsvcrt.a, libmingw32.a,
#    libmingwex.a, libgcc.a, libgcc_eh.a, libkernel32.a, ...): taken from
#    the Rust project's `rust-mingw` component for the same rustc version,
#    downloaded from static.rust-lang.org and copied into the target's
#    lib/self-contained directory, where `-Clink-self-contained=yes` finds
#    them. They are mingw-w64 (ZPL/public domain for the CRT) and GCC
#    runtime libraries (GPL with the GCC Runtime Library Exception); no
#    licence needs accepting. Only the .a files are used; the component's
#    Windows executables are not.
# 3. The linker: rust-lld, which ships with every rustup toolchain.
# 4. tools/windows/dlltool.py as `x86_64-w64-mingw32-dlltool` (this repo);
#    see its header for why.
set -eu
cd "$(dirname "$0")/../.."
ROOT=$PWD
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
TARGET=x86_64-pc-windows-gnu
SHIM_DIR=${OXIDE_HOUR_TOOLCHAIN:-$ROOT/target/agent-toolchain}/mingw-shim

rustup target add $TARGET

VERSION=$(rustc -V | awk '{print $2}')
SYSROOT=$(rustc --print sysroot)
SC=$SYSROOT/lib/rustlib/$TARGET/lib/self-contained
STAMP=$SC/.rust-mingw-version
if [ -f "$SC/libmsvcrt.a" ] && [ "$(cat "$STAMP" 2>/dev/null)" = "$VERSION" ]; then
  echo "rust-mingw $VERSION libraries already installed"
else
  TMP=$(mktemp -d "${TMPDIR:-$ROOT/target/tmp}/rust-mingw.XXXXXX")
  trap 'rm -rf "$TMP"' EXIT
  curl -sSfL -o "$TMP/channel.toml" "https://static.rust-lang.org/dist/channel-rust-$VERSION.toml"
  URL=$(grep -A8 "^\[pkg.rust-mingw.target.$TARGET\]" "$TMP/channel.toml" \
    | grep '^xz_url' | head -1 | sed 's/^xz_url = "\(.*\)"$/\1/')
  [ -n "$URL" ] || { echo "no rust-mingw for rustc $VERSION" >&2; exit 1; }
  curl -sSfL -o "$TMP/rust-mingw.tar.xz" "$URL"
  mkdir "$TMP/ex"
  tar -xJf "$TMP/rust-mingw.tar.xz" -C "$TMP/ex"
  find "$TMP/ex" -name '*.a' -exec cp {} "$SC/" \;
  echo "$VERSION" > "$STAMP"
  echo "installed rust-mingw $VERSION libraries into $SC"
fi

mkdir -p "$SHIM_DIR"
install -m 755 tools/windows/dlltool.py "$SHIM_DIR/x86_64-w64-mingw32-dlltool"
echo "dlltool shim: $SHIM_DIR/x86_64-w64-mingw32-dlltool"
