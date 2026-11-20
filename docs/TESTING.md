# Playtesting Iron Dunes

A checklist for people trying a build, alone or together. Everything the
automated checks cover (replay CRCs, screenshots, LAN soaks) has passed on
the build you are given; what is left is what only people notice.

## Before you start

1. **Own the game.** Install Command & Conquer: Generals — Zero Hour and
   patch it to 1.04 (the Steam release already is). Iron Dunes only reads
   it and never writes into it.
2. **Get the build.** Everyone in a game needs the *same* build. Check with
   `iron-dunes-linux --version` (or `iron-dunes.exe --version`): the
   version strings must be equal, and the files must match the
   `SHA256SUMS` you were given. The asset-free builds (`-nopack`) are the
   only ones that may be passed on. After copying a build (a full one is
   about 3 GB), compare its size or `SHA256SUMS` line with the original,
   and eject a USB stick and wait before unplugging it: a copy cut short
   says its game content is incomplete instead of starting.
3. **Start it.** Run the program with no arguments (double-click it, or run
   it from a terminal to see its messages). It finds Zero Hour in the Steam
   libraries, the retail installer's registry key or default folder, or a
   Wine or Lutris prefix. If it does not, the window says where it looked;
   set `IRON_DUNES_INSTALL` to the folder that holds `INIZH.big` and start
   it again. A console line `install: warning: ... not retail Zero Hour
   1.04's` means the game data is not 1.04's: patch it first.
   It starts fullscreen over the taskbar; Alt+Enter switches to a window
   and back (the choice is remembered), and `-win` on the command line
   starts it windowed.

## What to try

- **Skirmish:** Solo Play > Skirmish. Play each faction and a few
  generals, small and 8-player maps, Easy to Hard computers.
- **A long game:** at least one game past 45 minutes, with superweapons.
- **Menus:** options (volumes, scroll speed), save and load in a game,
  restart, exit to the score screen and start another game without
  quitting the program.
- **Campaign and Generals' Challenge:** a mission or two of each.
- **Replays:** Load > Load Replay plays a saved game back.
- **LAN:** two to eight players on one network. Setup, firewall ports and
  Direct Connect are in the README's
  [Playing with a friend](../README.md#playing-with-a-friend). Try a
  player's program being closed mid-game and started again within two
  minutes: "Rejoin last game" in the lobby puts it back in the game. F11
  in a game shows the network panel (pings, stalls, resends).
- **ShockWave:** the mod button on the main menu, or `--profile shockwave`.

## A mixed game with retail Zero Hour

Iron Dunes plays LAN games with the retail game (1.04, as Steam ships it).
This is tested automatically against a build with retail's simulation, but
not yet against the retail exe itself, which needs Steam running. To try it:

1. Machine A runs retail Zero Hour, machine B Iron Dunes, on one network,
   with UDP 8086 and 8088 open on both (as for an Iron Dunes game).
2. **Iron Dunes hosts:** B creates a game in Network's LAN lobby. A should
   see it, join, and pick a side; B's console prints the join. Both accept
   and B starts. B's console says `lan: starting with the Retail profile,
   capabilities 0x0`.
3. Play at least ten minutes, both players building and fighting, then one
   player quits (Menu > Quit or surrender). Neither side should show a
   mismatch, "DESYNC DETECTED" or a disconnect screen while both play.
4. **Retail hosts:** the same with A creating the game and B joining.
5. Report as below with both players' replays: retail's are in
   `Documents\Command and Conquer Generals Zero Hour Data\Replays`
   (`LastReplay.rep`). A retail "Game has detected a mismatch" join failure
   from an Iron Dunes host is a bug.

## What to report

For each problem: what you did, what you expected, what happened, and
roughly when in the game. Screenshots help, especially of anything drawn
wrongly. Say which build (`--version`), which system (Linux or Windows,
graphics card) and, for LAN games, how many players and whether on Wi-Fi.

Always send:

- **Crash reports.** A crash writes `crash-<time>-<pid>.txt` (the build,
  the error and where it happened) and prints its path. They are in
  `crashes/` in the configuration directory:
  - Linux: `~/.config/iron-dunes/crashes/` (or `$XDG_CONFIG_HOME/iron-dunes`)
  - Windows: `%APPDATA%\iron-dunes\crashes\`

  A game whose logic stops on something the port has not ported freezes
  with a red "THE GAME HAS STOPPED" banner. In a LAN game every player stops
  at the same frame. The game writes a stop report, `stop-<time>-<pid>.txt`,
  to the same
  folder, naming the error and the frame. Send it with the game's replay,
  copied before the next game replaces `LastReplay.rep`. Esc closes the
  game.
- **The replay** of a game that went wrong: `Replays/` in the same
  directory (`LastReplay.rep` is the latest game). A desync message
  ("DESYNC DETECTED AT FRAME N") is worth a report with every player's
  replay.
- **The console output**, when you ran it from a terminal (redirect it:
  `iron-dunes-linux 2> log.txt`).

`IRON_DUNES_TEST_CRASH=1` makes the program crash on purpose, to check
that reports are written where you expect.

## Where things are kept

Options (`Options.ini`), saved games (`Save/`), replays (`Replays/`) and
crash reports (`crashes/`) all live in the configuration directory above;
`IRON_DUNES_CONFIG_DIR` moves it. Deleting it resets Iron Dunes; your game
installation is never touched.
