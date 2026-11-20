#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/../env_compat.sh"
# Source this to run the Windows build under Proton's wine:
#
#   . tools/windows/wine_env.sh
#   tools/windows/wine_prefix.sh            (once per prefix)
#   wine "$WIN_RELEASE/oxide-hour-tools.exe" replay some.rep
#
# Environment:
#   PROTON            Proton install (default: Steam's "Proton 11.0", as
#                     tools/craft_oracle.sh uses).
#   WINEPREFIX        default target/windows/wineprefix: its own prefix,
#                     never the oracle's.
#   CARGO_TARGET_DIR  as for build.sh (default target/windows).
#   WINEDEBUG         default -all.
# OXIDE_HOUR_INSTALL and OXIDE_HOUR_BASE_INSTALL, when set to unix paths,
# are rewritten to wine's Z: drive so the Windows executables can open them.
_wine_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
PROTON=${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton 11.0}
_wine_files=$PROTON/files
export WINEPREFIX=${WINEPREFIX:-$_wine_root/target/windows/wineprefix}
export WINEDEBUG=${WINEDEBUG:--all}
export PATH="$_wine_files/bin:$PATH"
export WINEDLLPATH="$_wine_files/lib/wine:$_wine_files/lib64/wine"
export LD_LIBRARY_PATH="$_wine_files/lib:$_wine_files/lib64:${LD_LIBRARY_PATH:-}"
WIN_RELEASE=${CARGO_TARGET_DIR:-$_wine_root/target/windows}/x86_64-pc-windows-gnu/release
mkdir -p "$WINEPREFIX"

# A unix path as wine's Z: path.
winpath() {
  local p=$1
  echo "Z:${p//\//\\}"
}
for _wine_var in OXIDE_HOUR_INSTALL OXIDE_HOUR_BASE_INSTALL OXIDE_HOUR_REPLAY_CORPUS; do
  if [[ ${!_wine_var:-} == /* ]]; then
    export "$_wine_var=$(winpath "${!_wine_var}")"
  fi
done
unset _wine_var
