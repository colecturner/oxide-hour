#!/usr/bin/env python3
"""mkmission.py SRC_EXE OUT_EXE

Patch a debug oracle build (generalszh-rng.exe, generalszh-or16*.exe, ...)
so `-replay <map>` starts that map as a `GAME_SINGLE_PLAYER` game, as the
debug-only `-file` does: parseReplay's argument goes to
TheWritableGlobalData->m_initialFile instead of m_simulateReplays, and
GameEngine::init then appends MSG_NEW_GAME(GAME_SINGLE_PLAYER,
DIFFICULTY_NORMAL, 0) and calls InitRandom(0) (community
GameEngine.cpp:693-714).

The builds share parseReplay's code at different addresses, so the hook is
found by its bytes:

    lea ecx, [esp+0x20]; call AsciiString::AsciiString(const char*)
    mov edx, ds:TheWritableGlobalData      <- hook (6 bytes)
    xor ebx, ebx; mov [esp+0x14], ebx
    mov eax, [edx+0x820]                   (m_simulateReplays.end)

The cave, in .text's file-alignment slack, does
`TheWritableGlobalData->m_initialFile = arg` and jumps to the handler's
tail, which clears the intro, sizzle and shell map with bl (zero).
"""
import struct
import sys

src, out = sys.argv[1:3]
d = bytearray(open(src, "rb").read())
pe = struct.unpack_from("<I", d, 0x3C)[0]
opt = struct.unpack_from("<H", d, pe + 20)[0]
text_hdr = pe + 24 + opt
assert d[text_hdr:text_hdr + 5] == b".text"
vsize, va, rsize, raw = struct.unpack_from("<IIII", d, text_hdr + 8)
base = struct.unpack_from("<I", d, pe + 52)[0]


def f(v):
    return v - base - va + raw


def v(off):
    return off - raw + base + va


TAIL = bytes.fromhex("33db895c24148b8220080000")
hooks = []
start = 0
while True:
    i = d.find(b"\x8b\x15", start, raw + rsize)
    if i < 0:
        break
    if d[i + 6:i + 6 + len(TAIL)] == TAIL and d[i - 9:i - 5] == bytes.fromhex("8d4c2420"):
        hooks.append(i)
    start = i + 1
assert len(hooks) == 1, hooks
hook_off = hooks[0]
HOOK = v(hook_off)
global_data = struct.unpack_from("<I", d, hook_off + 2)[0]
ctor = HOOK + struct.unpack_from("<i", d, hook_off - 4)[0]
# AsciiString::operator=(const AsciiString&) follows the const char* ctor.
opeq = ctor + 0x70
assert d[f(opeq):f(opeq) + 3] == b"\x6a\xff\x68", hex(opeq)
assert d[f(opeq) + 21:f(opeq) + 27] == bytes.fromhex("83ec10538b1d"), hex(opeq)
RET = HOOK + 0x5B  # the handler's tail, after the m_simulateReplays push_back

cave = (
    b"\x8b\x15" + struct.pack("<I", global_data)  # mov edx, [TheWritableGlobalData]
    + b"\x8d\x8a\x0c\x08\x00\x00"  # lea ecx, [edx+0x80c] (m_initialFile)
    + b"\x8d\x44\x24\x1c"  # lea eax, [esp+0x1c] (the argument's AsciiString)
    + b"\x50"  # push eax
    + b"\xb8" + struct.pack("<I", opeq)  # mov eax, operator=
    + b"\xff\xd0"  # call eax
    + b"\x31\xdb"  # xor ebx, ebx
    + b"\x68" + struct.pack("<I", RET)  # push tail
    + b"\xc3"  # ret
)
# After the last code byte, which may be another patch's cave (or16-vel).
end = raw + rsize
while d[end - 1] == 0:
    end -= 1
CAVE = (v(end) + 16 + 15) & ~15
assert CAVE + len(cave) <= base + va + rsize
assert d[f(CAVE):f(CAVE) + len(cave)] == bytes(len(cave))
# Map the slack after .text's code.
struct.pack_into("<I", d, text_hdr + 8, rsize)
d[f(CAVE):f(CAVE) + len(cave)] = cave
d[hook_off:hook_off + 6] = b"\xe9" + struct.pack("<i", CAVE - (HOOK + 5)) + b"\x90"
open(out, "wb").write(d)
print(f"patched {out}: hook {HOOK:#x} cave {CAVE:#x} globals {global_data:#x} "
      f"operator= {opeq:#x} tail {RET:#x}")
