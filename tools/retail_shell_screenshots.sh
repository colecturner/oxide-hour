#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# retail_shell_screenshots.sh <script> <out dir>
#
# Run the retail oracle (the rng build) windowed into its shell and save
# PNGs of the screens a script walks to, for comparison with the port's
# shell (tools/compare_retail.sh's shell mode).
#
# The game is driven from inside: a cave on serviceWindowsOS (0x403070,
# once a main loop pass, in the shell as in a game) counts its calls and,
# on the passes the script names, hands the WndProc (0x401050) a mouse
# message for ApplicationHWnd ([0xa3f028]) as Windows would, or calls
# W3D_TakeCompressedScreenshot(SCREENSHOT_PNG) (0x4909c0), which copies the
# back buffer (the frame drawn before that pass). No input from the desktop
# is needed, so the run does not depend on the window's focus.
#
# Script lines (# starts a comment), PASS a main loop pass:
#   PASS move X Y      WM_MOUSEMOVE at client pixel X,Y
#   PASS click X Y     WM_LBUTTONDOWN there, WM_LBUTTONUP 4 passes later
#   PASS shot NAME     a screenshot, saved as <out dir>/retail-NAME.png
#   PASS quit          the run ends (wineserver -k) once the shots are
#                      written
#
# Environment as tools/retail_screenshots.sh (OXIDE_HOUR_TRACE_ROOT,
# ZH_EXE, XRES, YRES, LOD, PROTON), plus
#   SHELL_ARGS   extra command line for the game (e.g. -noshellmap, which
#                puts BlankWindow.wnd behind the menus in place of the
#                shell map's 3D scene)
#   OXIDE_HOUR_ORACLE_TIMEOUT, OXIDE_HOUR_ORACLE_STALL  as there (default
#                900 s, and 180 s without the exe's CPU time moving)
#   REPLAY       a replay to start with -replay (its end shows the score
#                screen)
#   PLAYER_VIEW  1: with REPLAY, watch as the recording's local player
#                sees a live game (its shroud, scheme and HUD), as
#                tools/retail_screenshots.sh's PLAYER_VIEW does; the passes
#                then go on through the game, so a script can open the
#                in-game screens (the General's powers, diplomacy, the
#                quit and options menus) and shoot them, paused or not
#   STOP_FILE    run until this file exists (then STOP_GRACE seconds more,
#                default 30) rather than until the last shot, and copy the
#                newest replay to <out dir>/retail.rep: a LAN peer for
#                tools/lan_retail_mixed.sh
#   SKIRMISH_INI a Skirmish.ini to start the profile with (the skirmish
#                menu's map, side, colour and start position), so the run
#                and tools/compare_shell.sh's (same variable) start from
#                the same preferences rather than whatever an earlier run
#                left behind
#
# Output: <out dir>/retail-NAME.png. Nothing is written to the
# installation.
set -euo pipefail
if [ $# -lt 2 ]; then
  sed -n '2,49p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SCRIPT=$(realpath "$1")
OUT=$(realpath -m "$2")
Z=${OXIDE_HOUR_TRACE_ROOT:-$ROOT/target/zh-shots}
GAME=$Z/game
EXE=${ZH_EXE:-generalszh-rng.exe}
XRES=${XRES:-1024}
YRES=${YRES:-768}
mkdir -p "$OUT"
WORK=$OUT/work
mkdir -p "$WORK"

# The script as (pass, kind, a, b) rows: kind 0 a message (a = msg,
# b = lParam), 1 a shot, 2 the end.
python3 -I - "$SCRIPT" "$WORK/events.txt" "$WORK/shots.txt" <<'PY'
import sys
rows, shots = [], []
for line in open(sys.argv[1]):
    line = line.split("#", 1)[0].split()
    if not line:
        continue
    p, kind = int(line[0]), line[1]
    if kind in ("move", "click"):
        x, y = int(line[2]), int(line[3])
        lp = (y << 16) | x
        if kind == "move":
            rows.append((p, 0, 0x200, lp, 0))
        else:
            rows.append((p, 0, 0x200, lp, 0))
            rows.append((p + 1, 0, 0x201, lp, 1))
            rows.append((p + 5, 0, 0x202, lp, 0))
    elif kind == "shot":
        rows.append((p, 1, 0, 0, 0))
        shots.append((p, line[2]))
    elif kind == "quit":
        rows.append((p, 2, 0, 0, 0))
    else:
        raise SystemExit(f"unknown script line: {' '.join(line)}")
rows.sort()
with open(sys.argv[2], "w") as f:
    for r in rows:
        f.write(" ".join(map(str, r)) + "\n")
with open(sys.argv[3], "w") as f:
    for p, name in sorted(shots):
        f.write(f"{p} {name}\n")
PY

# The cave: [COUNT] counts the passes; each event is a compare and a call.
# The quit event sets [DONE], which the watcher below sees in the log as
# the screenshot thread's file appears; it only stops the run.
COUNT=0x944ff0
{
  echo ".intel_syntax noprefix"
  echo ".code32"
  echo ".globl _start"
  echo "_start:"
  echo "    pushad"
  echo "    inc dword ptr ds:$COUNT"
  echo "    mov eax, dword ptr ds:$COUNT"
  i=0
  while read -r p kind a b w; do
    echo "    cmp eax, $p"
    echo "    jne e$i"
    case $kind in
      0)
        echo "    push $b"
        echo "    push $w"
        echo "    push $a"
        echo "    push dword ptr ds:0xa3f028"
        echo "    mov eax, 0x401050"
        echo "    call eax"
        ;;
      1)
        echo "    push 0"
        echo "    push 1"
        echo "    mov eax, 0x4909c0"
        echo "    call eax"
        echo "    add esp, 8"
        ;;
      2) ;;
    esac
    echo "    mov eax, dword ptr ds:$COUNT"
    echo "e$i:"
    i=$((i + 1))
  done < "$WORK/events.txt"
  echo "    popad"
  echo "    sub esp, 0x1c"
  echo "    lea eax, [esp]"
  echo "    push 0x403077"
  echo "    ret"
} > "$WORK/cave.s"
as --32 "$WORK/cave.s" -o "$WORK/cave.o"
ld -m elf_i386 -Ttext=0x944120 -o "$WORK/cave.elf" "$WORK/cave.o"
objcopy -O binary -j .text "$WORK/cave.elf" "$WORK/cave.bin"
PEXE=generalszh-shell.exe
python3 -I - "$GAME/$EXE" "$GAME/$PEXE" "$WORK/cave.bin" "${PLAYER_VIEW:-0}" <<'PY'
import struct, sys
src, dst, cave = sys.argv[1], sys.argv[2], open(sys.argv[3], "rb").read()
exe = bytearray(open(src, "rb").read())
def at_va(va):
    return va - 0x401000 + 0x1000
if sys.argv[4] == "1":
    # startNewGame's `if (m_gameMode == GAME_REPLAY)` branch (the
    # ReplayObserver as the local player) skipped, as in
    # tools/retail_screenshots.sh.
    at = at_va(0x4B9111)
    if exe[at - 7:at + 2] != bytes.fromhex("83bd9c000000037548"):
        raise SystemExit("unexpected bytes at the GAME_REPLAY branch (not the rng build?)")
    exe[at] = 0xEB
# The minimized-window sleep and draw skip (Win32GameEngine::update's
# `while (IsIconic(ApplicationHWnd)) Sleep(5)` and W3DDisplay::draw's
# test), skipped as in tools/retail_screenshots.sh, so a window the
# desktop minimizes keeps running and drawing.
at = at_va(0x402FC1)
if exe[at - 5:at + 6] != bytes.fromhex("50ffd385c00f849b000000"):
    raise SystemExit("unexpected bytes at Win32GameEngine::update's IsIconic loop")
exe[at:at + 6] = b"\xe9" + struct.pack("<i", 0x403062 - (0x402FC1 + 5)) + b"\x90"
at = at_va(0x421990)
if exe[at - 8:at + 6] != bytes.fromhex("ff158453940085c00f8536060000"):
    raise SystemExit("unexpected bytes at W3DDisplay::draw's IsIconic test")
exe[at:at + 6] = b"\x90" * 6
assert exe[0x208:0x20D] == b".text"
struct.pack_into("<I", exe, 0x208 + 8, 0x544000)
# .text writable, for the pass counter in its slack.
ch = struct.unpack_from("<I", exe, 0x208 + 0x24)[0]
struct.pack_into("<I", exe, 0x208 + 0x24, ch | 0x80000000)
cave_va = 0x944120
count_va = 0x944FF0
if any(exe[at_va(cave_va):at_va(0x945000)]):
    raise SystemExit("cave space not empty (not the rng build?)")
if len(cave) > count_va - cave_va:
    raise SystemExit("script too long for the cave")
exe[at_va(cave_va):at_va(cave_va) + len(cave)] = cave
# serviceWindowsOS: sub esp,0x1c; lea eax,[esp+0x0]; push esi.
hook = 0x403070
if bytes(exe[at_va(hook):at_va(hook) + 8]) != bytes.fromhex("83ec1c8d44240056"):
    raise SystemExit("unexpected bytes at serviceWindowsOS (not the rng build?)")
exe[at_va(hook):at_va(hook) + 7] = b"\xe9" + struct.pack("<i", cave_va - (hook + 5)) + b"\x90\x90"
if exe[at_va(0x4909C0):at_va(0x4909C0) + 6] != bytes.fromhex("64a100000000"):
    raise SystemExit("W3D_TakeCompressedScreenshot is not at 0x4909c0")
if exe[at_va(0x401050):at_va(0x401050) + 3] != bytes.fromhex("558bec"):
    raise SystemExit("WndProc is not at 0x401050")
open(dst, "wb").write(exe)
PY

P="${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton 11.0}/files"
export WINEPREFIX=$Z/prefix WINEDEBUG=-all
export PATH="$P/bin:$PATH" WINEDLLPATH="$P/lib/wine:$P/lib64/wine"
export LD_LIBRARY_PATH="$P/lib:$P/lib64:${LD_LIBRARY_PATH:-}"
for dll in d3d8 d3d9; do
  [ -f "$GAME/$dll.dll" ] || cp "$P/lib/wine/dxvk/i386-windows/$dll.dll" "$GAME/"
done
export WINEDLLOVERRIDES="d3d8,d3d9=n,b"
U="$WINEPREFIX/drive_c/users/steamuser/Documents/Command and Conquer Generals Zero Hour Data"
mkdir -p "$U/Replays/perframe" "$U/Screenshots"
LOD=${LOD:-High}
for f in Options.ini Options_Instance02.ini; do
  touch "$U/$f"
  sed -i -E '/^(Ideal)?StaticGameLOD|^DynamicLOD/d' "$U/$f"
  printf 'StaticGameLOD = %s\r\nIdealStaticGameLOD = %s\r\nDynamicLOD = no\r\n' "$LOD" "$LOD" >> "$U/$f"
done
if [ -n "${SKIRMISH_INI:-}" ]; then
  sed 's/\r*$/\r/' "$SKIRMISH_INI" > "$U/Skirmish.ini"
fi
rm -f "$U/Replays/perframe/"*.rep "$U/Screenshots/"sshot_*.png
EXTRA=()
if [ -n "${REPLAY:-}" ]; then
  cp "$REPLAY" "$U/Replays/perframe/perframe.rep"
  EXTRA=(-replay 'perframe/*.rep')
fi
NSHOTS=$(wc -l < "$WORK/shots.txt")
cd "$GAME"
LIMIT=${OXIDE_HOUR_ORACLE_TIMEOUT:-900}
STALL=${OXIDE_HOUR_ORACLE_STALL:-180}
# The exe's CPU time (utime + stime, in clock ticks) from /proc, found by
# its process name (comm is the first 15 characters of the exe's name).
exe_cpu() {
  local stat comm
  for stat in /proc/[0-9]*/stat; do
    comm=$(cut -d' ' -f2 "$stat" 2>/dev/null) || continue
    if [ "$comm" = "(${PEXE:0:15})" ]; then
      awk '{ print $14 + $15 }' "$stat" 2>/dev/null && return
    fi
  done
  echo -1
}
(
  t=0
  last_cpu=-1
  still=0
  until if [ -n "${STOP_FILE:-}" ]; then [ -e "$STOP_FILE" ]; else
    [ "$(ls "$U/Screenshots/" 2>/dev/null | grep -c '^sshot_.*\.png$')" -ge "$NSHOTS" ]; fi; do
    if [ $t -ge "$LIMIT" ]; then
      echo "timeout after ${t}s" >&2
      break
    fi
    sleep 2
    t=$((t + 2))
    # A stopped oracle uses no CPU: kill it once its CPU time has not
    # moved for STALL seconds.
    cpu=$(exe_cpu)
    if [ "$cpu" -ge 0 ] && [ "$cpu" = "$last_cpu" ]; then
      still=$((still + 2))
      if [ $still -ge "$STALL" ]; then
        echo "stalled: no CPU time for ${still}s at ${t}s" >&2
        break
      fi
    else
      still=0
    fi
    last_cpu=$cpu
  done
  sleep "$([ -n "${STOP_FILE:-}" ] && echo "${STOP_GRACE:-30}" || echo 5)"
  wineserver -k
) &
WATCH=$!
# shellcheck disable=SC2086
wine "$PEXE" -win -xres "$XRES" -yres "$YRES" -noaudio -nomusic -novideo ${SHELL_ARGS:-} \
  "${EXTRA[@]}" > "$WORK/oracle-stdout.txt" 2>&1 || true
kill "$WATCH" 2>/dev/null || true
mapfile -t SHOTS < <(ls "$U/Screenshots/" | grep '^sshot_.*\.png$' | sort)
mapfile -t NAMES < <(cut -d' ' -f2 "$WORK/shots.txt")
if [ ${#SHOTS[@]} -ne ${#NAMES[@]} ]; then
  echo "error: ${#SHOTS[@]} screenshots for ${#NAMES[@]} shots" >&2
fi
for i in "${!SHOTS[@]}"; do
  [ "$i" -lt ${#NAMES[@]} ] || break
  mv "$U/Screenshots/${SHOTS[$i]}" "$OUT/retail-${NAMES[$i]}.png"
done
if [ -n "${STOP_FILE:-}" ]; then
  REP=$(ls -t "$U/Replays/"*.rep 2>/dev/null | head -n 1 || true)
  [ -z "$REP" ] || cp "$REP" "$OUT/retail.rep"
fi
ls "$OUT"/retail-*.png 2>/dev/null
