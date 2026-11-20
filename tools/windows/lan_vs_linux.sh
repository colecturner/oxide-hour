#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/../env_compat.sh"
# The Windows viewer under Proton's wine plays a LAN 1v1 over loopback
# against the Linux viewer, as tools/lan_two_viewers.sh does for two Linux
# viewers: main menu, LAN lobby, game options, start, the host played by
# the bot, the joiner idle by default. Both write a report; the script
# checks that both games ended, saw no desync and agree on every CRC frame
# they both ran.
#
#   tools/windows/lan_vs_linux.sh [outdir] [max frames] [map]
#     (defaults: target/lan-vs-linux 30000 "Tournament Desert")
#
# Environment:
#   LAN_WINE_ROLE (default join): the role the wine viewer plays (join or
#   host); the Linux viewer plays the other one.
#   OXIDE_HOUR_INSTALL, OXIDE_HOUR_BASE_INSTALL, OXIDE_HOUR_TOOLCHAIN as in
#   tools/lan_two_viewers.sh. CARGO_TARGET_DIR (default target/lan-viewers)
#   for the Linux build; WIN_TARGET_DIR (default target/windows) for the
#   Windows one. LAN_VIEWER_BIN / LAN_WIN_SKIP_BUILD=1 skip the builds.
#   PROTON, WINEPREFIX as in tools/windows/wine_env.sh; run
#   tools/windows/setup_toolchain.sh and tools/windows/wine_prefix.sh once.
#   LAN_HEADLESS=0 shows the windows on the desktop; by default each viewer
#   runs inside its own headless cage compositor (wine through cage's
#   Xwayland) when cage is installed.
#   LAN_SPEED, LAN_TIMEOUT, LAN_BOT_HOST, LAN_BOT_JOIN, LAN_SURRENDER_AT
#   (the joiner surrenders at that frame, so the game ends on its own) and
#   LAN_DIRECT=1 (no broadcasts; the two meet through Direct Connect) as
#   in tools/lan_two_viewers.sh.
# Both builds must come from the same simulation source, or the lobby
# refuses the join on the exe CRC.
set -u
cd "$(dirname "$0")/../.."
ROOT=$PWD
OUT=${1:-$ROOT/target/lan-vs-linux}; FRAMES=${2:-30000}; MAP=${3:-Tournament Desert}
WINE_ROLE=${LAN_WINE_ROLE:-join}
case "$WINE_ROLE" in host) LINUX_ROLE=join ;; join) LINUX_ROLE=host ;;
  *) echo "LAN_WINE_ROLE must be host or join"; exit 2 ;; esac
mkdir -p "$OUT" target/tmp
OUT=$(cd "$OUT" && pwd)
: "${OXIDE_HOUR_INSTALL:?set OXIDE_HOUR_INSTALL to the Zero Hour installation}"
export OXIDE_HOUR_BASE_INSTALL=${OXIDE_HOUR_BASE_INSTALL:-$OXIDE_HOUR_INSTALL/ZH_Generals}
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
export TMPDIR=${TMPDIR:-$ROOT/target/tmp}
LINUX_TARGET=${CARGO_TARGET_DIR:-$ROOT/target/lan-viewers}
WIN_TARGET=${WIN_TARGET_DIR:-$ROOT/target/windows}
SPEED=${LAN_SPEED:-4}; TIMEOUT=${LAN_TIMEOUT:-1800}

BIN=${LAN_VIEWER_BIN:-}
if [ -z "$BIN" ]; then
  CARGO_TARGET_DIR=$LINUX_TARGET cargo build --release -p oxide-hour-viewer > "$OUT/build-linux.log" 2>&1 \
    || { echo "LINUX BUILD FAILED (see $OUT/build-linux.log)"; exit 1; }
  BIN=$LINUX_TARGET/release/oxide-hour-viewer
fi
if [ "${LAN_WIN_SKIP_BUILD:-0}" != 1 ]; then
  CARGO_TARGET_DIR=$WIN_TARGET tools/windows/build.sh build -p oxide-hour-viewer > "$OUT/build-windows.log" 2>&1 \
    || { echo "WINDOWS BUILD FAILED (see $OUT/build-windows.log)"; exit 1; }
fi
EXE=$WIN_TARGET/x86_64-pc-windows-gnu/release/oxide-hour-viewer.exe

# The lobby refuses a join between different builds (exe_crc, which
# covers build.rs's hash of the simulation's source, `simsrc-<16 hex>`);
# catch a tree that changed between the two builds here instead of as a
# join that never succeeds. Both binaries embed that hash, and the commit
# (`<HEAD>[-dirty-<crc>]`) for information.
lid=$(grep -a -o -m1 'simsrc-[0-9a-f]\{16\}' "$BIN" | head -1)
wid=$(grep -a -o -m1 'simsrc-[0-9a-f]\{16\}' "$EXE" | head -1)
HEAD=$(git rev-parse HEAD 2>/dev/null)
if [ -n "$HEAD" ]; then
  lc=$(grep -a -o -m1 "$HEAD\(-dirty-[0-9a-f]\{8\}\)\?" "$BIN" | head -1)
  wc=$(grep -a -o -m1 "$HEAD\(-dirty-[0-9a-f]\{8\}\)\?" "$EXE" | head -1)
  # A binary that never prints build_identity may drop the string.
  echo "build commit: linux ${lc:-(not embedded)}, windows ${wc:-(not embedded)}"
fi
echo "sim source: linux $lid, windows $wid"
[ -n "$lid" ] && [ "$lid" = "$wid" ] || { echo "BUILDS DIFFER: rebuild both from the same tree"; exit 1; }
rm -f "$OUT/host.report" "$OUT/join.report"

# Leftovers of an earlier run hold the lobby's and the game's ports. The
# wine prefix's explorer.exe keeps the display it started with, so stop the
# prefix's wineserver too: the next wine starts fresh inside its own cage.
pkill -f -- '--lan-auto (host|join)' 2>/dev/null
( CARGO_TARGET_DIR=$WIN_TARGET; . tools/windows/wine_env.sh; wineserver -k 2>/dev/null )
# A prefix without Proton's vkd3d DLLs cannot load d3dcompiler_47.dll, and
# the viewer then exits with status 53 before printing anything.
if ! ( CARGO_TARGET_DIR=$WIN_TARGET; . tools/windows/wine_env.sh
       [ -f "$WINEPREFIX/drive_c/windows/system32/libvkd3d-1.dll" ] ); then
  CARGO_TARGET_DIR=$WIN_TARGET tools/windows/wine_prefix.sh > "$OUT/wine-prefix.log" 2>&1 \
    || { echo "WINE PREFIX SETUP FAILED (see $OUT/wine-prefix.log)"; exit 1; }
  ( CARGO_TARGET_DIR=$WIN_TARGET; . tools/windows/wine_env.sh; wineserver -k 2>/dev/null )
fi
sleep 0.5

WRAP=()
if [ "${LAN_HEADLESS:-1}" != 0 ] && command -v cage > /dev/null; then
  WRAP=(env WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER_ALLOW_SOFTWARE=1 cage --)
fi
SURRENDER_AT=${LAN_SURRENDER_AT:-}; DIRECT=${LAN_DIRECT:-0}
extra_flags() { # role: the flags LAN_SURRENDER_AT and LAN_DIRECT add
  EXTRA=()
  [ "$1" = join ] && [ -n "$SURRENDER_AT" ] && EXTRA+=(--lan-surrender-at "$SURRENDER_AT")
  if [ "$DIRECT" != 0 ]; then
    EXTRA+=(--lan-no-broadcast --lan-auto-direct)
    [ "$1" = join ] && EXTRA+=(127.0.0.1)
  fi
  return 0
}
run_linux() { # role ip name bot-level
  local bot=(--lan-auto-bot "$4"); [ "$4" = none ] && bot=()
  extra_flags "$1"
  timeout -k 10 "$TIMEOUT" "${WRAP[@]}" "$BIN" play --no-audio --no-music \
    --lan-loopback --lan-ip "$2" --lan-name "$3" --lan-window 640x400 \
    --lan-auto "$1" "${bot[@]}" "${EXTRA[@]}" --lan-auto-map "$MAP" \
    --lan-max-frames "$FRAMES" --lan-speed "$SPEED" --lan-report "$OUT/$1.report" \
    > "$OUT/$1.log" 2>&1
}
run_wine() { # role ip name bot-level
  (
    CARGO_TARGET_DIR=$WIN_TARGET
    . tools/windows/wine_env.sh
    local bot=(--lan-auto-bot "$4"); [ "$4" = none ] && bot=()
    extra_flags "$1"
    cd "$OUT"
    # Run wineserver in the foreground of the cage session so the cage
    # exits when the viewer does, not when wine's helpers do.
    timeout -k 10 "$TIMEOUT" "${WRAP[@]}" sh -c 'wine "$@"; s=$?; wineserver -k; exit $s' wine \
      "$EXE" play --no-audio --no-music \
      --lan-loopback --lan-ip "$2" --lan-name "$3" --lan-window 640x400 \
      --lan-auto "$1" "${bot[@]}" "${EXTRA[@]}" --lan-auto-map "$MAP" \
      --lan-max-frames "$FRAMES" --lan-speed "$SPEED" \
      --lan-report "$(winpath "$OUT/$1.report")" \
      > "$OUT/$1.log" 2>&1
  )
}
run_role() { # role ip name bot-level
  if [ "$1" = "$WINE_ROLE" ]; then run_wine "$@"; else run_linux "$@"; fi
}
start=$(date +%s)
run_role host 127.0.0.1 Host "${LAN_BOT_HOST:-0}" & HOST=$!
# Wine takes longer to start; give a wine host time to open its lobby.
sleep $([ "$WINE_ROLE" = host ] && echo 8 || echo 2)
run_role join 127.0.0.2 Joiner "${LAN_BOT_JOIN:-none}" & JOIN=$!
trap 'kill $HOST $JOIN 2>/dev/null; pkill -f -- "--lan-auto (host|join)" 2>/dev/null' EXIT
wait $HOST; HS=$?; wait $JOIN; JS=$?
echo "wine plays $WINE_ROLE; host exit $HS, join exit $JS, $(( $(date +%s) - start ))s wall"
for r in host join; do
  [ -f "$OUT/$r.report" ] && sed -i 's/\r$//' "$OUT/$r.report"
done

fail=0
for r in host join; do
  if [ ! -s "$OUT/$r.report" ]; then echo "$r: NO REPORT (see $OUT/$r.log)"; fail=1; continue; fi
  echo "$r: $(grep -E '^(outcome|decided_frame|frames_run|wall_secs|desync|crc_checks|stop)' "$OUT/$r.report" | tr '\n' ' ')"
  grep -q '^desync none' "$OUT/$r.report" || { echo "$r: DESYNC"; fail=1; }
  grep -q '^stop ' "$OUT/$r.report" && { echo "$r: THE LOGIC STOPPED"; fail=1; }
  grep -qE '^outcome (victory|defeat|draw|frame-cap)' "$OUT/$r.report" || { echo "$r: THE GAME DID NOT END"; fail=1; }
done
[ $fail = 0 ] || { echo "LAN VS LINUX FAILED"; exit 1; }

# The CRC frames both ran must carry the same CRCs.
grep '^crc ' "$OUT/host.report" | sort > "$OUT/host.crcs"
grep '^crc ' "$OUT/join.report" | sort > "$OUT/join.crcs"
common=$(comm -12 <(awk '{print $2}' "$OUT/host.crcs" | sort) <(awk '{print $2}' "$OUT/join.crcs" | sort) | wc -l)
join -1 2 -2 2 <(sort -k2,2 "$OUT/host.crcs") <(sort -k2,2 "$OUT/join.crcs") | awk '$3 != $5 {print "CRC MISMATCH at frame " $1 ": " $3 " vs " $5; bad=1} END {exit bad}' || fail=1
[ "$common" -gt 0 ] || { echo "NO COMMON CRC FRAMES"; fail=1; }
ho=$(sed -n 's/^outcome //p' "$OUT/host.report"); jo=$(sed -n 's/^outcome //p' "$OUT/join.report")
hd=$(sed -n 's/^decided_frame //p' "$OUT/host.report"); jd=$(sed -n 's/^decided_frame //p' "$OUT/join.report")
case "$ho/$jo" in
  victory/defeat|defeat/victory|draw/draw|frame-cap/frame-cap) ;;
  *) echo "OUTCOMES DISAGREE: host $ho, join $jo"; fail=1 ;;
esac
[ "$hd" = "$jd" ] || { echo "DECIDED ON DIFFERENT FRAMES: $hd vs $jd"; fail=1; }
[ $fail = 0 ] || { echo "LAN VS LINUX FAILED"; exit 1; }
echo "LAN VS LINUX OK (wine $WINE_ROLE): host $ho, join $jo at frame $hd; $common common CRC frames match"
