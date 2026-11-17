#!/bin/bash
# headless_display.sh WxH COMMAND [ARG...]
#
# Run COMMAND on a private display that nothing shows: gamescope's headless
# backend (no window, no DRM output) with its own Xwayland, WxH pixels. The
# desktop's DISPLAY and WAYLAND_DISPLAY are removed from the environment, so
# neither the retail oracle (under Wine) nor the viewer can open a window on
# the user's session, and no input reaches them. Their own screenshots (the
# oracle's W3D_TakeCompressedScreenshot cave, the viewer's --screenshot)
# still draw with the GPU. COMMAND's exit status is returned.
#
# HEADLESS=0 runs COMMAND directly instead, on the desktop.
set -euo pipefail
if [ $# -lt 2 ] || ! [[ $1 =~ ^([0-9]+)x([0-9]+)$ ]]; then
  sed -n '2,12p' "$0" >&2
  exit 2
fi
W=${BASH_REMATCH[1]}
H=${BASH_REMATCH[2]}
shift
if [ "${HEADLESS:-1}" = 0 ]; then
  exec "$@"
fi
command -v gamescope > /dev/null || {
  echo "error: headless_display.sh needs gamescope (or HEADLESS=0 to use the desktop)" >&2
  exit 1
}
STATUS=$(mktemp)
# gamescope exits when its primary child does; the child records its status.
# The child writes to this script's stdout and stderr, reopened by path
# (gamescope does not pass its descriptors on); gamescope's own output goes
# to HEADLESS_LOG.
env -u DISPLAY -u WAYLAND_DISPLAY gamescope --backend headless \
  -W "$W" -H "$H" -w "$W" -h "$H" -- \
  sh -c 'p=$1; shift; "$@" >> "/proc/$p/fd/1" 2>> "/proc/$p/fd/2"; echo $? > "$0"' \
  "$STATUS" "$$" "$@" > "${HEADLESS_LOG:-/dev/null}" 2>&1 || true
code=$(cat "$STATUS" 2>/dev/null || true)
rm -f "$STATUS"
exit "${code:-1}"
