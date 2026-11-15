#!/bin/bash
# Prepares the wine prefix from tools/windows/wine_env.sh for the viewer.
# The viewer imports d3dcompiler_47.dll (wgpu's DX12 backend); under
# Proton's wine that pulls in wined3d.dll, which needs Proton's vkd3d DLLs.
# Proton's own launcher copies them into each prefix; plain `wine` does not,
# so this does. Real Windows 10 and later ship d3dcompiler_47.dll already.
set -eu
. "$(dirname "$0")/wine_env.sh"
# Creates the prefix on first use. Proton ships no `wineboot` launcher, so
# run the builtin through `wine`.
wine wineboot -u >/dev/null 2>&1 || true
wineserver -w 2>/dev/null || true
cp "$_wine_files"/lib/vkd3d/x86_64-windows/*.dll "$WINEPREFIX/drive_c/windows/system32/"
if [ -d "$WINEPREFIX/drive_c/windows/syswow64" ]; then
  cp "$_wine_files"/lib/vkd3d/i386-windows/*.dll "$WINEPREFIX/drive_c/windows/syswow64/"
fi
echo "vkd3d DLLs installed into $WINEPREFIX"
