# Release notes

## 1.1.0

Version: `1.1.0+e901ba10` (tag `v1.1.0`). Only the `-nopack` programs may be
passed on. A 1.1.0 player cannot join a 1.0.0 LAN game: every player needs
this build.

```
4d044e6b25ed951f9ef9ade8ee3bb676ac40f937442e7377778bffaabe7cf380  oxide-hour-1.1.0+e901ba10-linux-nopack
52c2e626db54092a1e0440883e697998264300cacb24e9cbca3ece40512ff4f6  oxide-hour-1.1.0+e901ba10-windows-nopack.exe
```

Release checks, all passed, on programs built from scratch: `--version` on
Linux and under Wine; `context-test` 60 checks on both Linux builds; crash
reports on Linux and under Wine; a corpus replay to its end on Linux and under
Wine with the same final frame; a Linux-against-Windows (Wine) LAN game of
5,000 frames with every CRC agreeing; an old `iron-dunes` settings folder
copied on first start. The source passed the full gate and the 200-replay
sweep, and every screenshot of the menus and a game matched 1.0.0's pixel for
pixel after the cleanup.

The code was reorganised for readers (large files split into documented
modules, test programs grouped); nothing a player sees changed apart from the
items below.

- **Iron Dunes is now Oxide Hour.** The programs are `oxide-hour-*`, and the
  settings are `OXIDE_HOUR_*` (the old `IRON_DUNES_*` names still work). On
  the first start, the settings, saves and replays in the old `iron-dunes`
  folder are copied to `oxide-hour`; the old folder is left as it was.
  LAN games still need every player on the same build.
- **Saves.** After loading a save, the score screen's Tactical Analysis tip
  counted the game that was running before the load. A load now starts the
  counts afresh, as in retail
  ([note 535](compatibility/saves.md#note-535)).

## 1.0.0

The first build for playing with friends: a Rust port of Command & Conquer:
Generals — Zero Hour 1.04 that plays skirmish, campaign, General's
Challenge and LAN games of up to eight players, stock and ShockWave. It
needs an owned Zero Hour 1.04 installation and never writes into it.
[TESTING.md](TESTING.md) covers installing, what to try and what to report.

Version: `1.0.0+29708ccd` (tag `v1.0.0`). Only the `-nopack` programs, which
hold no game files, may be passed on. The others pack the game's assets and
are for their builder's own machines.

```
d01e3e8f9ae203395921e18200c330770dd60a8978247b860e459726f37ce097  iron-dunes-1.0.0+29708ccd-linux-nopack
29543a45057735a4accdb65344002539e9a9c0ec437b565fe2f8e8c9fea70685  iron-dunes-1.0.0+29708ccd-windows-nopack.exe
```

Release checks (RELEASING.md steps 5 and soak checks), all passed:

- `--version` on Linux, and under Wine on Windows.
- `context-test`: 60 checks passed.
- Crash reports are written on Linux and under Wine.
- Under Wine, a corpus replay matches all 78 of its CRC checks.
- 120,000-frame 8-player observer soaks:
  - stock: RSS flat at about 580 MB;
  - ShockWave: RSS 601 MB rising to 699 MB, slowing to about 1 MB per 30 s
    by the end; GPU memory flat at about 2.3 GB.
- A chain of three skirmishes, each saved, loaded and quit to the score
  screen.

### What the evidence says

- **Game logic matches retail.** All ten 1.04 corpus replays reproduce
  every recorded CRC to their end. So do 107 crafted stock replays and 94
  ShockWave replays, which are compared frame by frame with the retail
  executable.
- **The campaign and General's Challenge run.** Every one of these
  missions, stock and ShockWave, plays to its scripted end. So do 62
  skirmish setups.
- **LAN holds up.** Eight 20-minute 8-player soaks (ShockWave and stock,
  CPU players, a slow peer, 5 s and 12 s freezes) ran with no desync, stall
  or disconnect. A slow PC lowers everyone's frame rate, as in retail. A
  peer that stops answering brings up the disconnect screen after about 5 s;
  it is voted out at once or dropped after 60 s, as in retail.

### Changes since the first playtest

- **Busy 8-player games.** The skirmish AI's path searches and group moves
  are much cheaper. On a busy 8-player Twilight Flame replay the worst logic
  frame fell from 170 ms to 31 ms, with no frame over 33 ms left. The LAN
  frame rate now adapts to the slowest PC instead of stalling.
- **Textures.** A second game in one session no longer mixes up textures
  (square shadows, the guard blob, white explosions). The Microwave Tank's
  white squares are gone. Shadow decals sample only their top mip, as in
  retail, and a missing texture is retail's faint magenta.
- **Particle Cannon.** No more lines across the map. Add-ons on Overlords,
  Emperors, Helixes and the Sentinel's upper cannon are drawn.
- **Control bar.**
  - Ground-target powers work: the Sentry Drone scan and about 40 ShockWave
    strikes.
  - Promotion powers have names and descriptions.
  - Airfields grey out at four planes.
  - Low power no longer plays "insufficient funds".
- **Score screen.** Tactical Analysis gives a tip after a skirmish game. It
  stays empty after a LAN game, as in retail.
- **Fullscreen.** The game starts fullscreen. Alt+Enter toggles windowed
  mode and the choice is remembered. `-win` starts windowed.
- **Tectonyx.** The port-only secret unit has its own model, commands,
  cameos, sounds and animations, and stays selectable while burrowed.

### Known issues

- **Busy 8-player games are not yet confirmed.** They are much better in
  headless tests but have not been checked in a real game with people.
  Please report the map, the player count and the replay.
- **Black square tree shadows on NVIDIA under Windows (Iron Dragon).** Two
  likely causes are fixed, but there is no NVIDIA card to test on. A
  screenshot helps.
- **Smaller visual gaps.**
  - No heat-haze shimmer. The Microwave Tank's haze is simply not drawn.
  - Shoreline waves are fainter than retail.
  - Some effects (such as a derrick flame) are missing.
- **Some uncommon behaviours are not ported.** An audit found none reachable
  in normal skirmish or LAN play. If a game does reach one, it stops on every
  player's screen at once with a red "THE GAME HAS STOPPED" banner and writes
  a stop report (`stop-*.txt` in the crashes folder). Please send it and the
  replay.
- **Tectonyx needs every player on this build.** It can be summoned only in
  a skirmish or a LAN game where every player runs Iron Dunes.
