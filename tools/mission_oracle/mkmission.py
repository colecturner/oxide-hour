#!/usr/bin/env python3
"""mkmission.py SRC_EXE OUT_EXE [DIFFICULTY [GENERAL MISSION]]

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

DIFFICULTY (0 easy, 1 normal, 2 hard; default 1) replaces the
DIFFICULTY_NORMAL that GameEngine::init appends to that MSG_NEW_GAME, so
the game starts as the shell's campaign start does at that difficulty:
GameLogic::prepareNewGame hands it to TheScriptEngine->setGlobalDifficulty
(GameLogicDispatch.cpp:309-319). The append is found by its bytes:

    push 0x1c; mov edx, [ecx]; call [edx+0x28]   (appendMessage(MSG_NEW_GAME))
    mov esi, eax
    push 0; mov ecx, esi; call appendIntegerArgument   (GAME_SINGLE_PLAYER)
    push 1; mov ecx, esi; call appendIntegerArgument   <- the difficulty
    push 0; mov ecx, esi; call appendIntegerArgument   (rank points)
    push 0; call InitRandom

GENERAL and MISSION (stock generalszh-rng.exe only) make the start a
General's Challenge one, as ChallengeMenu's play button does before the
same MSG_NEW_GAME (ChallengeMenu.cpp:331-340, 180-197, 661-694): the
challenge game info is made as ChallengeMenuInit makes it (its code is
copied, calls relocated), setGeneralCampaign(GENERAL) makes that general's
challenge campaign current and its slot 0 the general's, the campaign
advances MISSION missions (gotoNextMission), setGameDifficulty takes
DIFFICULTY, and the challenge game info's map is getCurrentMap(). Mission
MISSION's map must be the map started. ChallengeLoadScreen::init then
takes its no-video-buffer path (LoadScreen.cpp:956-967), since opening
the mission's Bink movie crashes a -headless run; the load screen is
client-only.
"""
import re
import struct
import sys

src, out = sys.argv[1:3]
difficulty = int(sys.argv[3]) if len(sys.argv) > 3 else 1
assert difficulty in (0, 1, 2), difficulty
challenge = (int(sys.argv[4]), int(sys.argv[5])) if len(sys.argv) > 5 else None
d = bytearray(open(src, "rb").read())
NEW_GAME = re.compile(
    rb"\x6a\x1c\x8b\x11\xff\x52\x28\x8b\xf0"
    rb"\x6a\x00\x8b\xce\xe8....\x6a\x01\x8b\xce\xe8...."
    rb"\x6a\x00\x8b\xce\xe8....\x6a\x00\xe8",
    re.S,
)
appends = [m.start() for m in NEW_GAME.finditer(d)]
assert len(appends) == 1, appends
# The difficulty's push imm8: 9 bytes of appendMessage, then 9 of the
# first argument, then the push opcode.
d[appends[0] + 9 + 9 + 1] = difficulty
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

if challenge is not None:
    general, mission = challenge
    assert 0 <= general < 12 and 0 <= mission < 16, challenge

    def one(pattern):
        found = list(re.finditer(pattern, d, re.S))
        assert len(found) == 1, (pattern, len(found))
        return found[0]

    def rel(m, group):
        return v(m.end(group)) + struct.unpack("<i", m.group(group))[0]

    def word(m, group):
        return struct.unpack("<I", m.group(group))[0]

    # The play button: setGeneralCampaign(lastButtonIndex), then
    # m_pendingFile = getCurrentMap(), then setMap(getCurrentMap()).
    play = one(rb"\x8b\x0d....\x51\xe8(....)\x8b\x0d(....)\x83\xc4\x04"
               rb"\x8d\x54\x24\x0c\x52\xe8(....)")
    set_general_campaign, campaign_manager, get_current_map = (
        rel(play, 1), word(play, 2), rel(play, 3))
    set_map_site = one(rb"\x8b\x0d(....)\x8b\xd4\x89\x64\x24\x14\x52\xe8(....)"
                       rb"\x8b\x0d(....)\xe8(....)")
    assert word(set_map_site, 1) == campaign_manager
    assert rel(set_map_site, 2) == get_current_map
    challenge_game_info, set_map = word(set_map_site, 3), rel(set_map_site, 4)
    # CampaignManager::setCampaign's tail: m_currentCampaign (+8) =
    # camp, m_currentMission (+0xc) = camp->getNextMission(NULL).
    tail = one(rb"\x53\x89\x4d\x08\xe8(....)\x89\x45\x0c")
    get_next_mission = rel(tail, 1)
    # ChallengeMenuInit's `if (!TheChallengeGameInfo) TheChallengeGameInfo
    # = NEW SkirmishGameInfo;` and init, clearSlotList, reset, enterGame,
    # from after its SEH frame (ecx = TheChallengeGameInfo) to after
    # enterGame. Its stack writes land in the frame the cave reserves.
    block = one(rb"\x83\xec\x08\x53\x33\xdb\x3b\xcb\x56\x0f\x85")
    assert d[block.start() - 0x0e:block.start() - 0x0c] == b"\x8b\x0d"
    assert struct.unpack_from("<I", d, block.start() - 0x0c)[0] == challenge_game_info
    BLOCK_LEN = 0xC5
    CALLS = (0x14, 0x2E, 0x40, 0x5F, 0x7B, 0x9F, 0xAA, 0xC0)
    code = bytearray(d[block.start():block.start() + BLOCK_LEN])
    targets = []
    for o in CALLS:
        assert code[o] == 0xE8, hex(o)
        targets.append(v(block.start()) + o + 5 + struct.unpack_from("<i", code, o + 1)[0])
    assert code[0xBA:0xBC] == b"\x8b\x0d"
    msg_stream_site = appends[0] - 6
    assert d[msg_stream_site:msg_stream_site + 2] == b"\x8b\x0d"
    MSG_HOOK = v(msg_stream_site)

    def call(target):
        return b"\xb8" + struct.pack("<I", target) + b"\xff\xd0"  # mov eax; call eax

    head = (
        b"\x60"  # pushad
        + b"\x83\xec\x0c"  # sub esp, 12 (the SEH frame's three words)
        + b"\x8b\x0d" + struct.pack("<I", challenge_game_info)
    )
    CAVE2 = (CAVE + len(cave) + 15) & ~15
    block_va = CAVE2 + len(head)
    for o, target in zip(CALLS, targets):
        struct.pack_into("<i", code, o + 1, target - (block_va + o + 5))
    body = (
        b"\x5e\x5b\x83\xc4\x08"  # pop esi; pop ebx; add esp, 8
        + b"\x83\xc4\x0c"  # add esp, 12
        + b"\x6a" + bytes([general]) + call(set_general_campaign)
        + b"\x83\xc4\x04"  # add esp, 4
    )
    for _ in range(mission):
        body += (
            b"\x8b\x35" + struct.pack("<I", campaign_manager)  # mov esi, [TheCampaignManager]
            + b"\xff\x76\x0c"  # push [esi+0xc] (m_currentMission)
            + b"\x8b\x4e\x08"  # mov ecx, [esi+8] (m_currentCampaign)
            + call(get_next_mission)
            + b"\x89\x46\x0c"  # mov [esi+0xc], eax
        )
    body += (
        b"\xa1" + struct.pack("<I", campaign_manager)  # mov eax, [TheCampaignManager]
        + b"\xc7\x40\x18" + struct.pack("<I", difficulty)  # m_difficulty
        + b"\x51\x8b\xd4\x52"  # push ecx; mov edx, esp; push edx
        + b"\x8b\x0d" + struct.pack("<I", campaign_manager)
        + call(get_current_map)
        + b"\x8b\x0d" + struct.pack("<I", challenge_game_info)
        + call(set_map)  # takes the AsciiString by value, ret 4
        + b"\x61"  # popad
        + bytes(d[msg_stream_site:msg_stream_site + 6])  # mov ecx, [TheMessageStream]
        + b"\x68" + struct.pack("<I", MSG_HOOK + 6) + b"\xc3"  # push resume; ret
    )
    cave2 = head + bytes(code) + body
    assert CAVE2 + len(cave2) <= base + va + rsize
    assert d[f(CAVE2):f(CAVE2) + len(cave2)] == bytes(len(cave2))
    d[f(CAVE2):f(CAVE2) + len(cave2)] = cave2
    d[msg_stream_site:msg_stream_site + 6] = (
        b"\xe9" + struct.pack("<i", CAVE2 - (MSG_HOOK + 5)) + b"\x90")
    # A challenge game loads behind ChallengeLoadScreen, whose init opens
    # the mission's Bink movie; that crashes in a -headless run before
    # frame 1. Its init gets the path it takes when the display makes no
    # video buffer (LoadScreen.cpp:956-967): no movie, portraits or taunt,
    # all client-side (the taunt picks with CRT rand()). The jump replaces
    # the movie label's load before TheVideoPlayer->open, so no argument
    # is pushed yet, and lands on the failure path's deletes and return.
    wnd = d.find(b"Menus/ChallengeLoadScreen.wnd\0")
    assert wnd > 0
    for nm_off in range(pe + 24 + opt, pe + 24 + opt + 40 * struct.unpack_from("<H", d, pe + 6)[0], 40):
        s_vs, s_va, s_rs, s_raw = struct.unpack_from("<IIII", d, nm_off + 8)
        if s_raw <= wnd < s_raw + s_rs:
            wnd_va = base + s_va + wnd - s_raw
    push_wnd = d.find(b"\x68" + struct.pack("<I", wnd_va), raw, raw + rsize)
    assert push_wnd > 0 and d.find(b"\x68" + struct.pack("<I", wnd_va), push_wnd + 1, raw + rsize) < 0
    movie = re.compile(
        rb"\x8b\x0d....\xe8....\x51\x83\xc0\x10\x8b\xcc\x89\x64\x24\x24\x50\xe8...."
        rb"\x8b\x0d....\x8b\x11\xff\x52\x24\x89\x46\x10"
        rb"\x8b\x0d....\x8b\x01\xff\x50\x68\x89\x46\x0c\x85\xc0\x0f\x84(....)",
        re.S,
    )
    sites = list(movie.finditer(d, push_wnd, push_wnd + 0x200))
    assert len(sites) == 1, sites
    no_video = v(sites[0].end(1)) + struct.unpack("<i", sites[0].group(1))[0]
    MOVIE = v(sites[0].start())
    d[f(MOVIE):f(MOVIE) + 5] = b"\xe9" + struct.pack("<i", no_video - (MOVIE + 5))
    print(f"challenge: general {general} mission {mission} cave {CAVE2:#x} "
          f"setGeneralCampaign {set_general_campaign:#x} setMap {set_map:#x} "
          f"load-screen movie {MOVIE:#x} -> {no_video:#x}")
open(out, "wb").write(d)
print(f"patched {out}: hook {HOOK:#x} cave {CAVE:#x} globals {global_data:#x} "
      f"operator= {opeq:#x} tail {RET:#x} difficulty {difficulty}")
