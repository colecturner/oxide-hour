#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# retail_screenshots.sh <replay.rep> <out dir> FRAME...
#
# Play a replay windowed in the retail oracle (the rng build, as
# tools/retail_per_frame_crc.sh sets it up) and save a PNG of the screen at
# each FRAME, for comparison with the port's render of the same frame.
#
# GameLogic::update logs "Appended Playback CRC on frame N" on each CRC
# frame (every 100th, as recorded). A cave on that log call calls
# W3D_TakeCompressedScreenshot(SCREENSHOT_PNG) when N is one of FRAMES: it
# copies the back buffer, which holds the frame drawn before that logic
# update, and writes Screenshots/sshot_*.png on a thread. For a FRAME that
# is not a multiple of 100 the replay is copied with C=100 changed to
# C=001, so that every frame is a CRC frame, and the exe skips the
# CRC-mismatch pause (as retail_per_frame_crc.sh does); the mismatch
# messages that follow then show at the top of the screen.
#
# The view is the replay's own start: the camera at the local player's
# start position with the default pitch, angle and height, which nothing
# moves (no input reaches the window, skirmish maps script no camera).
#
# Environment:
#   OXIDE_HOUR_TRACE_ROOT  oracle tree (default target/zh-shots: a copy of
#                          an oracle slot's game/ and prefix/, made once with
#                            mkdir -p target/zh-shots
#                            cp -a --reflink=auto target/zh-trace/{game,prefix} \
#                              target/zh-shots/
#                          to which this adds DXVK's d3d8.dll and d3d9.dll;
#                          Wine's own d3d8 crashes in DX8Wrapper's init).
#                          The game runs on a private headless display
#                          (tools/headless_display.sh, gamescope); HEADLESS=0
#                          puts its window on the desktop instead.
#   ZH_EXE                 oracle exe in game/ (default generalszh-rng.exe)
#   XRES, YRES             window size (default 1024x768)
#   LOD                    static game LOD preset written to the prefix's
#                          options (default High, the detail the port draws)
#   PROTON                 Proton directory (default Proton 11.0)
#   DYNAMIC_LOD            1: keep retail's dynamic LOD. By default
#                          W3DDisplay::draw's `if (m_enableDynamicLOD &&
#                          getShowDynamicLOD())` is skipped, so each draw
#                          forces the VeryHigh dynamic level, as a machine
#                          drawing above its MinimumFPS (25) gets. A static
#                          preset sets m_enableDynamicLOD from its
#                          StaticGameLODInfo, which is always TRUE (the
#                          Options.ini DynamicLOD line counts only for the
#                          Custom preset), and the oracle draws at a few
#                          frames a second under Wine, so the dynamic level
#                          would drop to Low and refuse every particle
#                          below AREA_EFFECT priority (smoke, exhaust,
#                          debris), which the port, drawing at VeryHigh,
#                          makes
#   PLAYER_VIEW            1: watch as the recording's local player, with
#                          that player's shroud, control bar scheme and
#                          HUD, as a live game shows them, in place of the
#                          ReplayObserver's (startNewGame's GAME_REPLAY
#                          branch at 0x4b9111 is skipped, so the local
#                          player stays the replay's local slot)
#   LOOK                   "FRAME:X,Y ...": on logic FRAME, a left click
#                          at client pixel X,Y (WM_MOUSEMOVE and
#                          WM_LBUTTONDOWN handed to the WndProc at
#                          0x401050 for ApplicationHWnd, WM_LBUTTONUP on
#                          the next hooked frame); on the radar
#                          (LeftHUDInput) it has the tactical view look
#                          at that radar cell. tools/radar_click.py gives
#                          the pixel of a world point and the point the
#                          port's watch3d --at then takes. FRAME is a
#                          multiple of 100 unless the shots make every
#                          frame hooked.
#   SELECT_CLIENT          1: the recorded selections select on screen too,
#                          as the click that made them did in the live
#                          game (playback changes only the logic's groups);
#                          for selection boxes and health bars, with the
#                          port's play --replay-selects
#   PARTICLES              1: on each hooked frame, log retail's particle
#                          count, its cap and the dynamic LOD's minimum
#                          priority, as createParticle's gate reads them,
#                          into <out dir>/particles.txt ("Particles F: N of
#                          M, min priority P"), the lines the viewer
#                          prints with OXIDE_HOUR_PARTICLE_COUNTS=1;
#                          2: instead, each priority list's length
#                          ("Prio F: c1 .. c13") on every hooked frame,
#                          and on each PDUMP frame (a space-separated
#                          list) every run of one system's particles
#                          along each list ("Run F: P template N"), as
#                          OXIDE_HOUR_PARTICLE_COUNTS=2 prints the
#                          viewer's; with PPOS=P, also "Pos F: name x y z
#                          size r g b" (bits in hex) for each particle
#                          of priority P on the PDUMP frames;
#                          PPOS_OFFS="0x.. 0x.." prints those dwords of
#                          the Particle in their place (1.04's layout:
#                          m_lifetimeLeft +0x13c, m_createTimestamp
#                          +0x140, m_alpha +0x144, m_alphaRate +0x148,
#                          m_color +0x150, m_colorRate +0x15c), beside
#                          the viewer's OXIDE_HOUR_PARTICLE_STATE lines
#   SCORCHES               1: on each shot frame, log the terrain's scorch
#                          marks ("Scorch F: L x y radius type", L 0 for
#                          the dynamic list and 1 for the static one, the
#                          floats' bits in hex) into <out dir>/scorches.txt
#   OXIDE_HOUR_ORACLE_TIMEOUT  seconds before the oracle is killed (default
#                          600 + the last frame / 8, or / 2 when every
#                          frame is a CRC frame)
#   OXIDE_HOUR_ORACLE_STALL    seconds without the exe's CPU time moving
#                          before it is killed as stalled (default 180)
#
# Output: <out dir>/retail-<frame>.png, and retail-<frame>.look: the
# tactical view's pivot at the shot (m_pos, "X,Y,Z"), which
# compare_retail.sh hands the port's watch3d as --at. The oracle is a
# GeneralsGameCode build whose W3DView::lookAt re-pivots the camera on the
# ground around the new point (resetPivotToGround); retail 1.04 keeps the
# start's ground level, which the port's --retail-view keeps without Z.
# Nothing is written to the installation.
set -euo pipefail
if [ $# -lt 3 ]; then
  sed -n '2,60p' "$0" >&2
  exit 2
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
REP=$(realpath "$1")
OUT=$(realpath -m "$2")
shift 2
FRAMES=("$@")
Z=${OXIDE_HOUR_TRACE_ROOT:-$ROOT/target/zh-shots}
GAME=$Z/game
EXE=${ZH_EXE:-generalszh-rng.exe}
XRES=${XRES:-1024}
YRES=${YRES:-768}
mkdir -p "$OUT"
WORK=$OUT/work
mkdir -p "$WORK"

EVERY=100
for f in "${FRAMES[@]}"; do
  [ $((f % 100)) -eq 0 ] || EVERY=1
done
read -r -a LOOKS <<< "${LOOK:-}"
for l in "${LOOKS[@]}"; do
  lf=${l%%:*}
  if [ $EVERY = 100 ] && [ $((lf % 100)) -ne 0 ]; then
    echo "LOOK frame $lf is not hooked (not a multiple of 100)" >&2
    exit 2
  fi
done
python3 -I - "$REP" "$WORK/replay.rep" "$EVERY" <<'PY'
import sys
d = open(sys.argv[1], "rb").read()
if sys.argv[3] == "1":
    if d.count(b"C=100;") != 1:
        raise SystemExit("expected exactly one C=100; in the replay GameInfo")
    d = d.replace(b"C=100;", b"C=001;", 1)
open(sys.argv[2], "wb").write(d)
PY

# The cave, in the .text slack after the rng build's code (VirtualSize
# raised to cover it). At 0x4ba781 GameLogic::update calls the logger
# with edi = TheGameLogic, whose frame is at +0x3c.
{
  echo ".intel_syntax noprefix"
  echo ".code32"
  echo ".globl _start"
  echo "_start:"
  echo "    pushad"
  if [ "${PARTICLES:-0}" = 1 ]; then
    # "Particles F: N of M, min priority P": TheParticleSystemManager
    # (0xa49cc0) m_particleCount (+0x84), TheGlobalData (0xa4936c)
    # m_maxParticleCount (+0x82c) and TheGameLODManager (0xa4aa10)
    # getMinDynamicParticlePriority (+0xcd4), as createParticle's gate
    # (0x4dcfa0) reads them.
    echo "    mov edx, dword ptr ds:0xa4aa10"
    echo "    push dword ptr [edx+0xcd4]"
    echo "    mov edx, dword ptr ds:0xa4936c"
    echo "    push dword ptr [edx+0x82c]"
    echo "    mov edx, dword ptr ds:0xa49cc0"
    echo "    push dword ptr [edx+0x84]"
    echo "    push dword ptr [edi+0x3c]"
    echo "    push OFFSET partfmt"
    echo "    mov eax, 0x8c8550"
    echo "    call eax"
    echo "    add esp, 20"
  fi
  if [ "${PARTICLES:-0}" = 2 ]; then
    # "Prio F: c1 .. c13": each priority list's length, walking
    # m_allParticlesHead[i] (+0xc + 4i) by Particle::m_overallNext
    # (+0x120), lowest priority first.
    echo "    mov ebx, dword ptr ds:0xa49cc0"
    echo "    mov ebp, 13"
    echo "pl:"
    echo "    mov esi, [ebx+ebp*4+0xc]"
    echo "    xor ecx, ecx"
    echo "pc:"
    echo "    test esi, esi"
    echo "    je pd"
    echo "    inc ecx"
    echo "    mov esi, [esi+0x120]"
    echo "    jmp pc"
    echo "pd:"
    echo "    push ecx"
    echo "    dec ebp"
    echo "    jnz pl"
    echo "    push dword ptr [edi+0x3c]"
    echo "    push OFFSET priofmt"
    echo "    mov eax, 0x8c8550"
    echo "    call eax"
    echo "    add esp, 60"
    # On the PDUMP frames, "Run F: P name N": each run of one system's
    # particles along each priority list (Particle::m_system +0x128,
    # ParticleSystem::m_template +0x334, the template's m_name +0x264,
    # whose characters follow the 4-byte AsciiStringData header).
    read -r -a PDUMPS <<< "${PDUMP:-}"
    echo "    mov eax, [edi+0x3c]"
    for f in "${PDUMPS[@]}"; do
      echo "    cmp eax, $f"
      echo "    je rs"
    done
    echo "    jmp rdone"
    echo "rs:"
    echo "    mov ebx, dword ptr ds:0xa49cc0"
    echo "    mov ebp, 1"
    echo "rl:"
    echo "    mov esi, [ebx+ebp*4+0xc]"
    echo "r1:"
    echo "    test esi, esi"
    echo "    je rn"
    echo "    mov edx, [esi+0x128]"
    echo "    xor ecx, ecx"
    echo "r2:"
    echo "    inc ecx"
    echo "    mov esi, [esi+0x120]"
    echo "    test esi, esi"
    echo "    je r3"
    echo "    cmp [esi+0x128], edx"
    echo "    je r2"
    echo "r3:"
    echo "    push ecx"
    echo "    mov eax, [edx+0x334]"
    echo "    mov eax, [eax+0x264]"
    echo "    test eax, eax"
    echo "    je r4"
    echo "    add eax, 4"
    echo "    jmp r5"
    echo "r4:"
    echo "    mov eax, OFFSET noname"
    echo "r5:"
    echo "    push eax"
    echo "    push ebp"
    echo "    push dword ptr [edi+0x3c]"
    echo "    push OFFSET runfmt"
    echo "    mov eax, 0x8c8550"
    echo "    call eax"
    echo "    add esp, 20"
    echo "    jmp r1"
    echo "rn:"
    echo "    inc ebp"
    echo "    cmp ebp, 14"
    echo "    jl rl"
    if [ -n "${PPOS:-}" ]; then
      # PPOS=P: also "Pos F: name x y z size r g b" (the floats' bits
      # in hex) for each particle of priority list P: Particle's
      # ParticleInfo follows the two vtables, m_pos at +0x14, m_size +0x40,
      # and m_color +0x150 (m_colorRate follows at +0x15c: in 1.04 the
      # fields from m_lifetimeLeft on sit 12 bytes before EA's source).
      echo "    mov esi, [ebx+$((PPOS * 4 + 0xc))]"
      echo "q1:"
      echo "    test esi, esi"
      echo "    je rdone"
      # PPOS_OFFS lists the dwords to print, in order (default: position,
      # size and m_color).
      offs=(${PPOS_OFFS:-0x14 0x18 0x1c 0x40 0x150 0x154 0x158})
      for ((k = ${#offs[@]} - 1; k >= 0; k--)); do
        o=${offs[k]}
        echo "    push dword ptr [esi+$o]"
      done
      echo "    mov edx, [esi+0x128]"
      echo "    mov eax, [edx+0x334]"
      echo "    mov eax, [eax+0x264]"
      echo "    test eax, eax"
      echo "    je q4"
      echo "    add eax, 4"
      echo "    jmp q5"
      echo "q4:"
      echo "    mov eax, OFFSET noname"
      echo "q5:"
      echo "    push eax"
      echo "    push dword ptr [edi+0x3c]"
      echo "    push OFFSET posfmt"
      echo "    mov eax, 0x8c8550"
      echo "    call eax"
      echo "    add esp, $(( (${#offs[@]} + 3) * 4 ))"
      echo "    mov esi, [esi+0x120]"
      echo "    jmp q1"
    fi
    echo "rdone:"
  fi
  echo "    mov eax, [edi+0x3c]"
  i=0
  for l in "${LOOKS[@]}"; do
    lf=${l%%:*}
    xy=${l#*:}
    lp=$(( (${xy#*,} << 16) | ${xy%,*} ))
    echo "    cmp eax, $lf"
    echo "    jne l$i"
    for m in "0x200 0" "0x201 1"; do
      set -- $m
      echo "    push $lp"
      echo "    push $2"
      echo "    push $1"
      echo "    push dword ptr ds:0xa3f028"
      echo "    mov eax, 0x401050"
      echo "    call eax"
    done
    echo "    jmp done"
    echo "l$i:"
    echo "    cmp eax, $((lf + EVERY))"
    echo "    jne m$i"
    echo "    push $lp"
    echo "    push 0"
    echo "    push 0x202"
    echo "    push dword ptr ds:0xa3f028"
    echo "    mov eax, 0x401050"
    echo "    call eax"
    echo "    mov eax, [edi+0x3c]"
    echo "m$i:"
    i=$((i + 1))
  done
  for f in "${FRAMES[@]}"; do
    echo "    cmp eax, $f"
    echo "    je shoot"
  done
  echo "    jmp done"
  echo "shoot:"
  echo "    push 0"
  echo "    push 1"
  echo "    mov eax, 0x4909c0"
  echo "    call eax"
  echo "    add esp, 8"
  # The tactical view's m_pos (TheTacticalView at 0xa4a620, the pivot
  # at +0x14): "Shot view F: X Y Z" with the floats' bits in hex.
  echo "    mov esi, dword ptr ds:0xa4a620"
  echo "    push dword ptr [esi+0x1c]"
  echo "    push dword ptr [esi+0x18]"
  echo "    push dword ptr [esi+0x14]"
  echo "    push dword ptr [edi+0x3c]"
  echo "    push OFFSET viewfmt"
  echo "    mov eax, 0x8c8550"
  echo "    call eax"
  echo "    add esp, 20"
  if [ "${SCORCHES:-0}" = 1 ]; then
    # "Scorch F: L x y radius type" (the floats' bits in hex) for each
    # scorch mark of the terrain's dynamic (L 0) and static (L 1) lists:
    # TheTerrainRenderObject (0xa47a64) m_scorches (+0x110) and
    # m_staticScorches (+0x114), each W3DScorch's std::deque<TScorch> of
    # 20-byte marks in 0x78-byte blocks (start cur/last/node at +0x18,
    # +0x20, +0x24, finish cur at +0x28).
    for l in 0 1; do
      echo "    mov eax, dword ptr ds:0xa47a64"
      echo "    test eax, eax"
      echo "    je sd$l"
      echo "    mov ebx, [eax+$((0x110 + 4 * l))]"
      echo "    test ebx, ebx"
      echo "    je sd$l"
      echo "    mov esi, [ebx+0x18]"
      echo "    mov ebp, [ebx+0x24]"
      echo "s$l:"
      echo "    cmp esi, [ebx+0x28]"
      echo "    je sd$l"
      echo "    push dword ptr [esi+0x10]"
      echo "    push dword ptr [esi+0xc]"
      echo "    push dword ptr [esi+0x4]"
      echo "    push dword ptr [esi]"
      echo "    push $l"
      echo "    push dword ptr [edi+0x3c]"
      echo "    push OFFSET scorchfmt"
      echo "    mov eax, 0x8c8550"
      echo "    call eax"
      echo "    add esp, 28"
      echo "    add esi, 0x14"
      echo "    mov eax, [ebp]"
      echo "    add eax, 0x78"
      echo "    cmp esi, eax"
      echo "    jne s$l"
      echo "    add ebp, 4"
      echo "    mov esi, [ebp]"
      echo "    jmp s$l"
      echo "sd$l:"
    done
  fi
  echo "    jmp done"
  echo "viewfmt:"
  echo "    .asciz \"Shot view %d: %08x %08x %08x\\n\""
  echo "scorchfmt:"
  echo "    .asciz \"Scorch %d: %d %08x %08x %08x %d\\n\""
  echo "partfmt:"
  echo "    .asciz \"Particles %d: %d of %d, min priority %d\\n\""
  if [ "${PARTICLES:-0}" = 2 ]; then
    echo "priofmt:"
    echo "    .asciz \"Prio %d:$(printf ' %%d%.0s' {1..13})\\n\""
    echo "runfmt:"
    echo "    .asciz \"Run %d: %d %s %d\\n\""
    echo "posfmt:"
    offs=(${PPOS_OFFS:-0x14 0x18 0x1c 0x40 0x150 0x154 0x158})
    echo "    .asciz \"Pos %d: %s$(printf ' %%08x%.0s' "${offs[@]}")\\n\""
    echo "noname:"
    echo "    .asciz \"?\""
  fi
  echo "done:"
  echo "    popad"
  echo "    mov eax, 0x8c8550"
  echo "    call eax"
  echo "    push 0x4ba786"
  echo "    ret"
} > "$WORK/cave.s"
as --32 "$WORK/cave.s" -o "$WORK/cave.o"
ld -m elf_i386 -Ttext=0x944120 -o "$WORK/cave.elf" "$WORK/cave.o"
objcopy -O binary -j .text "$WORK/cave.elf" "$WORK/cave.bin"
# SELECT_CLIENT=1: GameLogic::selectObject (0x4ba140) passes the recorded
# selections to TheInGameUI as a live game's click does, as if each
# MSG_CREATE_SELECTED_GROUP were sent with affectClient TRUE: a new group
# first deselects every drawable (deselectAllDrawables, vtable
# +0xd4), then selectDrawable (+0xcc) marks the object's drawable
# ([obj+0x70]). Hooked at 0x4ba1d6, `if (affectClient)`; bl holds
# createNewSelection, ebp the object, edi the player of the mask being
# walked. Only the local player's selections reach the client, as only
# that player's clicks made them (ThePlayerList at 0xa4d158, m_local at
# +0xc); the others' groups stay the logic's.
cat > "$WORK/select.s" <<'EOS'
.intel_syntax noprefix
.code32
.globl _start
_start:
    mov eax, dword ptr ds:0xa4d158
    cmp edi, [eax+0xc]
    jne 2f
    test bl, bl
    je 1f
    mov ecx, dword ptr ds:0xa4aac4
    mov edx, [ecx]
    call dword ptr [edx+0xd4]
1:
    mov eax, [ebp+0x70]
    test eax, eax
    je 2f
    mov ecx, dword ptr ds:0xa4aac4
    push eax
    mov edx, [ecx]
    call dword ptr [edx+0xcc]
2:
    push 0x4ba1f4
    ret
EOS
as --32 "$WORK/select.s" -o "$WORK/select.o"
ld -m elf_i386 -Ttext=0x944400 -o "$WORK/select.elf" "$WORK/select.o"
objcopy -O binary -j .text "$WORK/select.elf" "$WORK/select.bin"
PEXE=generalszh-shots.exe
python3 -I - "$GAME/$EXE" "$GAME/$PEXE" "$WORK/cave.bin" "${PLAYER_VIEW:-0}" \
  "$WORK/select.bin" "${SELECT_CLIENT:-0}" "${DYNAMIC_LOD:-0}" <<'PY'
import struct, sys
src, dst, cave = sys.argv[1], sys.argv[2], open(sys.argv[3], "rb").read()
exe = bytearray(open(src, "rb").read())
if sys.argv[7] != "1":
    # W3DDisplay::draw: `if (TheGlobalData->m_enableDynamicLOD (+0x5c) &&
    # TheGameLogic->getShowDynamicLOD())` picks the dynamic level from the
    # average frame rate, else setDynamicLODLevel(VERY_HIGH); the je to
    # the else becomes a jmp.
    at = 0x421A73 - 0x401000 + 0x1000
    if exe[at:at + 7] != bytes.fromhex("8a415c84c07420"):
        raise SystemExit("unexpected bytes at W3DDisplay::draw's dynamic LOD test")
    exe[at + 5] = 0xEB
if sys.argv[6] == "1":
    sel = open(sys.argv[5], "rb").read()
    at = 0x4BA1D6 - 0x401000 + 0x1000
    if exe[at:at + 8] != bytes.fromhex("8a44242084c07416"):
        raise SystemExit("unexpected bytes at selectObject's affectClient test")
    exe[at:at + 8] = b"\xe9" + struct.pack("<i", 0x944400 - (0x4BA1D6 + 5)) + b"\x90" * 3
    off = 0x944400 - 0x401000 + 0x1000
    if any(exe[off:off + len(sel)]):
        raise SystemExit("select cave space not empty")
    exe[off:off + len(sel)] = sel
if sys.argv[4] == "1":
    # startNewGame: `if (m_gameMode == GAME_REPLAY)` makes the
    # ReplayObserver the local player; the jne becomes a jmp to the
    # live game's `setControlBarSchemeByPlayer(local player)`.
    at = 0x4B9111 - 0x401000 + 0x1000
    if exe[at - 7:at + 2] != bytes.fromhex("83bd9c000000037548"):
        raise SystemExit("unexpected bytes at the GAME_REPLAY branch (not the rng build?)")
    exe[at] = 0xEB
# A minimized (iconic) window stops the oracle: Win32GameEngine::update
# then sleeps in `while (IsIconic(ApplicationHWnd)) Sleep(5)` until it is
# restored, and W3DDisplay::draw draws nothing while it is iconic. Both
# tests are skipped, so a window the desktop minimizes or hides keeps
# playing and drawing.
at = 0x402FC1 - 0x401000 + 0x1000
if exe[at - 5:at + 6] != bytes.fromhex("50ffd385c00f849b000000"):
    raise SystemExit("unexpected bytes at Win32GameEngine::update's IsIconic loop")
exe[at:at + 6] = b"\xe9" + struct.pack("<i", 0x403062 - (0x402FC1 + 5)) + b"\x90"
at = 0x421990 - 0x401000 + 0x1000
if exe[at - 8:at + 6] != bytes.fromhex("ff158453940085c00f8536060000"):
    raise SystemExit("unexpected bytes at W3DDisplay::draw's IsIconic test")
exe[at:at + 6] = b"\x90" * 6
# The CRC-mismatch pause, skipped.
sig = b"\x8b\x11\xff\x92\x00\x01\x00\x00\x85\xc0\x75\x13"
at = exe.find(sig)
if at < 0 or exe.find(sig, at + 1) >= 0:
    raise SystemExit("oracle exe does not have exactly one CRC-pause branch signature")
exe[at + len(sig) - 2] = 0xEB
assert exe[0x208:0x20D] == b".text"
struct.pack_into("<I", exe, 0x208 + 8, 0x544000)
cave_va = 0x944120
cave_off = cave_va - 0x401000 + 0x1000
if any(exe[cave_off:cave_off + len(cave)]) or len(cave) > 0x944FF0 - cave_va:
    raise SystemExit("cave space not empty (not the rng build?)")
exe[cave_off:cave_off + len(cave)] = cave
hook_va = 0x4ba781
hook_off = hook_va - 0x401000 + 0x1000
want = b"\xe8" + struct.pack("<i", 0x8C8550 - (hook_va + 5))
if bytes(exe[hook_off:hook_off + 5]) != want:
    raise SystemExit("unexpected bytes at the CRC log call (not the rng build?)")
exe[hook_off:hook_off + 5] = b"\xe9" + struct.pack("<i", cave_va - (hook_va + 5))
# The screenshot function and the logger, checked by their prologues.
def at_va(va):
    return va - 0x401000 + 0x1000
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
# Proton's DXVK d3d8/d3d9, copied next to the exe and loaded native.
for dll in d3d8 d3d9; do
  [ -f "$GAME/$dll.dll" ] || cp "$P/lib/wine/dxvk/i386-windows/$dll.dll" "$GAME/"
done
export WINEDLLOVERRIDES="d3d8,d3d9=n,b"
U="$WINEPREFIX/drive_c/users/steamuser/Documents/Command and Conquer Generals Zero Hour Data"
mkdir -p "$U/Replays/perframe" "$U/Screenshots"
# The detail the port draws: the High static LOD preset (GameLOD.ini).
# The prefix's options default to Low, which, for one, skips every draw
# module with MinLODRequired = MEDIUM (China's construction scaffolds).
# The DynamicLOD line is read only for the Custom preset; the exe patch
# above (DYNAMIC_LOD) is what keeps the dynamic level at VeryHigh.
LOD=${LOD:-High}
for f in Options.ini Options_Instance02.ini; do
  touch "$U/$f"
  sed -i -E '/^(Ideal)?StaticGameLOD|^DynamicLOD/d' "$U/$f"
  printf 'StaticGameLOD = %s\r\nIdealStaticGameLOD = %s\r\nDynamicLOD = no\r\n' "$LOD" "$LOD" >> "$U/$f"
done
rm -f "$U/Replays/perframe/"*.rep "$U/Screenshots/"sshot_*.png
cp "$WORK/replay.rep" "$U/Replays/perframe/perframe.rep"
cd "$GAME"
rm -f DebugLogFile_Instance0*.txt
LAST=$(printf '%s\n' "${FRAMES[@]}" | sort -n | tail -1)
# The time allowed grows with the frames to play: a CRC every frame
# (EVERY=1) costs far more than one every 100.
if [ $EVERY = 1 ]; then
  LIMIT=${OXIDE_HOUR_ORACLE_TIMEOUT:-$((600 + LAST / 2))}
else
  LIMIT=${OXIDE_HOUR_ORACLE_TIMEOUT:-$((600 + LAST / 8))}
fi
STALL=${OXIDE_HOUR_ORACLE_STALL:-180}
rm -f "$WORK/stalled"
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
  until tr -d '\r' 2>/dev/null < DebugLogFile_Instance02.txt |
    grep "Appended Playback CRC on frame $((LAST + EVERY)):" > /dev/null; do
    if [ $t -ge "$LIMIT" ]; then
      echo "timeout after ${t}s" > "$WORK/stalled"
      break
    fi
    sleep 2
    t=$((t + 2))
    # A paused or stopped oracle uses no CPU: kill it once its CPU time
    # has not moved for STALL seconds.
    cpu=$(exe_cpu)
    if [ "$cpu" -ge 0 ] && [ "$cpu" = "$last_cpu" ]; then
      still=$((still + 2))
      if [ $still -ge "$STALL" ]; then
        echo "stalled: no CPU time for ${still}s at ${t}s" > "$WORK/stalled"
        break
      fi
    else
      still=0
    fi
    last_cpu=$cpu
  done
  sleep 5
  wineserver -k
) &
WATCH=$!
"$ROOT/tools/headless_display.sh" "${XRES}x$YRES" \
  wine "$PEXE" -win -xres "$XRES" -yres "$YRES" -noaudio -nomusic -novideo \
  -replay 'perframe/*.rep' > "$WORK/oracle-stdout.txt" 2>&1 || true
kill "$WATCH" 2>/dev/null || true
wineserver -k 2>/dev/null || true
cp DebugLogFile_Instance02.txt "$WORK/" 2>/dev/null || true
if [ -f "$WORK/stalled" ]; then
  echo "error: oracle $(cat "$WORK/stalled"); its log is $WORK/DebugLogFile_Instance02.txt" >&2
fi
# The shots in frame order: their names are their capture times.
mapfile -t SHOTS < <(ls "$U/Screenshots/" | grep '^sshot_.*\.png$' | sort)
mapfile -t SORTED < <(printf '%s\n' "${FRAMES[@]}" | sort -n -u)
if [ ${#SHOTS[@]} -ne ${#SORTED[@]} ]; then
  echo "error: ${#SHOTS[@]} screenshots for ${#SORTED[@]} frames" >&2
fi
for i in "${!SHOTS[@]}"; do
  [ "$i" -lt ${#SORTED[@]} ] || break
  mv "$U/Screenshots/${SHOTS[$i]}" "$OUT/retail-${SORTED[$i]}.png"
  # The view's pivot at the shot, as compare_retail.sh's AT (X,Y,Z).
  tr -d '\r' < "$WORK/DebugLogFile_Instance02.txt" 2>/dev/null |
    python3 -I -c '
import struct, sys
want = "Shot view %s:" % sys.argv[1]
found = [line for line in sys.stdin if line.startswith(want)]
if found:
    x, y, z = (struct.unpack("<f", struct.pack("<I", int(v, 16)))[0] for v in found[0].split()[3:6])
    print("%.4f,%.4f,%.4f" % (x, y, z))
' "${SORTED[$i]}" > "$OUT/retail-${SORTED[$i]}.look"
  [ -s "$OUT/retail-${SORTED[$i]}.look" ] || rm -f "$OUT/retail-${SORTED[$i]}.look"
done
if [ "${PARTICLES:-0}" = 1 ]; then
  tr -d '\r' < "$WORK/DebugLogFile_Instance02.txt" 2>/dev/null |
    grep '^Particles ' > "$OUT/particles.txt" || true
elif [ "${PARTICLES:-0}" = 2 ]; then
  tr -d '\r' < "$WORK/DebugLogFile_Instance02.txt" 2>/dev/null |
    grep -E '^(Prio|Run|Pos) ' > "$OUT/particles.txt" || true
fi
if [ "${SCORCHES:-0}" = 1 ]; then
  tr -d '\r' < "$WORK/DebugLogFile_Instance02.txt" 2>/dev/null |
    grep '^Scorch ' > "$OUT/scorches.txt" || true
fi
ls "$OUT"/retail-*.png 2>/dev/null
