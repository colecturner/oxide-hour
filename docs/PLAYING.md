# Playing Oxide Hour

How to start the game, its command-line options, its controls, ShockWave and
LAN play. [TESTING.md](TESTING.md) is the shorter checklist for playtesters,
and [RELEASE_NOTES.md](RELEASE_NOTES.md) lists the known issues.

## Starting the game

Run the program with no arguments (or double-click it): that is `play`, the
full game with its main menu. It finds a Zero Hour 1.04 installation by
itself (Steam libraries, the retail registry key or installer folder, Wine
and Lutris prefixes); set `OXIDE_HOUR_INSTALL` to the folder holding
`INIZH.big`, and `OXIDE_HOUR_BASE_INSTALL` to the base Generals folder
(`ZH_Generals` inside it), if it does not. A crash writes a report to
`crashes/` in the configuration directory and prints its path.

The game starts fullscreen (borderless, over the taskbar), as retail does.
Alt+Enter switches between fullscreen and a window, and the game remembers
the choice. Start it with `-win` (retail's flag, or `--windowed`) for a
window.

## Playing a skirmish

Solo Play > Skirmish opens the setup screen, where the map, the sides and the
difficulty are chosen. It starts from the last skirmish's setup (kept in
`Skirmish.ini`) or retail's defaults (Random armies, an Easy computer, the
other slots open and the first multiplayer map). Giving `--map`, `--faction`,
`--ai-faction`, `--difficulty` or `--opponents` fills the setup from those
options instead. `play --list-maps` prints every stock map and marks the
recommended 1v1 ones.

```sh
cargo run --release -p oxide-hour-viewer -- play --map "Tournament Desert" \
  --faction FactionChina --difficulty normal
```

Options: `--map` (any part of a map name; the default is Tournament
Desert), `--faction` and `--ai-faction` (`FactionAmerica`, the default,
`FactionChina`, `FactionGLA` or one of the generals' factions),
`--difficulty easy|normal|hard` (default hard), `--seed N` and `--speed X`.
`--no-audio`, `--no-music` and `--audio-wav FILE` control sound.
`--record FILE.mp4` pipes the window's frames to `ffmpeg`, one per logic
frame; `--record-frames a-b,c-d` keeps only those ranges of logic
frames. The game stops at VICTORY or DEFEAT.

`play --campaign <USA|GLA|China|CHALLENGE_n>[:<mission>]` plays a
single-player mission of `Campaign.ini` (the first, or the 0-based
`<mission>`) with its map's scripts. A General's Challenge campaign
(`CHALLENGE_0`...) plays as `--general <n>` (0-based in `ChallengeMode.ini`,
default the campaign's own general). The score screen's continue starts the
next mission, or retries a lost one.

Controls follow retail's `CommandMap.ini`. A left click selects a unit or
building (Shift adds, a double click selects every unit of that type on
screen, Ctrl+A selects all your units) and a drag box-selects. A right click
gives the context command: move, attack, enter, dock, repair, get repaired,
resume construction, capture and so on. Ctrl forces an attack and Alt adds
waypoints. A then a left click attack-moves and S stops. E selects the units
matching the selection (on screen, else across the map), X all your combat
units, H looks at your command centre, Ctrl+H selects your hero, and
Ctrl+Left or Right picks the previous or next unit (Up or Down, a worker).
Ctrl and a digit make a team of the selection, the digit selects it, Shift
and the digit adds it and Alt and the digit looks at it; Ctrl+F1 to F8
bookmark the camera and F1 to F8 return to it. A command bar button's
underlined letter presses it when released. The arrows, or the mouse at the
window's border, pan; keypad 4 and 6 turn (Q and E no longer do), keypad 8
and 2 and the wheel zoom, keypad 5 or Home resets the camera, Space jumps to
the last alert, P or Pause pauses and Esc quits. Holding the cursor on a
button shows its name, cost, build time, description and missing
prerequisites.

The radar at the bottom left shows the map and the objects (only yours
without a radar building): a left click moves the camera and a right click
orders the selection there. The command bar shows the selection's buttons. A
structure button places the building (press to anchor, drag or wheel to turn,
release to build, right click cancels); unit and upgrade buttons queue at the
factory, and a right click on a queued item cancels it. A button that needs
a target, such as guard, attack move, a rally point or a special power, waits
for a left click on one, and the cursor names what a right click would do.

Sound (weapon fire, deaths, unit responses, EVA voices and the game's music
playlist) is mixed by the viewer and played through `pw-cat` or `pacat`,
whichever is installed; without either, nothing is heard. The sounds of a
replay can be mixed and played the same way with `watch3d --audio` and
`audio-render`. With `OXIDE_HOUR_AUDIO_EVENTS` set, `audio-render` prints
each sound it asks for (`AU frame event owner at X Y`) to stderr. That
output can be compared with a retail build hooked at `addAudioEvent`.
The logic's own `addAudioEvent` sites reach the client as client-only events
that make no random draws, so CRCs are unchanged. Against retail's
`addAudioEvent` log, 1.04 replay 18-13-02 (frames 9800-10400) matches for
turret loops, impacts, debris, garrisons, veterancy, powers, battle plans,
jets, placement and the Spectre, and ShockWave a7 (frames 3000-14900) is
within 20 requests in total over frames 3000-14983 (defector ticks, detector
pings, stealth, ejecting pilots, parachutes, production voices, special
abilities, promotions, helicopter crashes and disable and radar feedback).
The retail oracle runs `-headless`, so its listener stays at the world
origin; `audio-render --headless` hears from there to compare, and the
default listener is retail's replay start camera. The client also topples
trees under crushers, plays a bunker buster's CrashThroughBunkerFX, and
draws rally and waypoint nodes with retail's SCMNode and RallyPointMarker
models.

The logic runs at retail's 30 frames a second while the window redraws at
the display's refresh rate, and between logic frames every model's bones
are blended from the previous frame's pose to the newest (rotation by
quaternion, objects that teleport or just appeared snap), so units, turrets
and animations move smoothly at 60 or 144 Hz. The picture is at most one
logic frame behind the newest; orders reach the logic as before, and the
simulation, its CRCs and the LAN lockstep never see the blend. When the
next frame is late (a LAN stall, a pause) the picture holds the newest
pose. `--no-interpolate` (or `OXIDE_HOUR_INTERPOLATE=0`) draws each logic
frame's exact pose as retail does; scripted and screenshot runs draw exact
poses unless `OXIDE_HOUR_INTERPOLATE=1`.

Save and load: the quit menu's Save and Load, and the main menu's LOAD >
Load Game list (`SaveLoad.wnd`, load only), use retail's save-game block
layout (the `GameLogic`, `Players`, `TeamFactory`, `ScriptEngine`,
`SidesList` and partition blocks, with the port's own state in extra
blocks). A loaded game continues with the same frame CRCs as the game it was
saved from; the same snapshot is what a desynced LAN peer is resynchronised
from.

## Playing ShockWave

Oxide Hour can run the ShockWave 1.2 data mod for Zero Hour 1.04, read in
place: it never copies, renames or writes anything in either installation.
You need your own installed copy of ShockWave 1.2, which is not included.
Point the viewer at its directory:

```sh
oxide-hour-viewer --mod-dir PATH/TO/ShockWave play
```

A directory holding `Shockwave_Lnchr.dat` is recognised as ShockWave, and
`--profile shockwave+classic` adds the Classic Cameos archives. Every viewer
mode and tool takes the same options (or `OXIDE_HOUR_MOD_DIR` and
`OXIDE_HOUR_PROFILE`); without them the stock game loads exactly as before.

`OXIDE_HOUR_MOD_DIR=.../ShockWave` (or `--mod-dir`) lays the mod's
`.big`/`.gib` archives over the game in retail load order.
`OXIDE_HOUR_PROFILE` (`--profile`) picks `stock`, `mod`, `shockwave` or
`shockwave+classic`.

Where ShockWave is at hand (`OXIDE_HOUR_MOD_DIR` on a ShockWave directory next
to `OXIDE_HOUR_INSTALL`, or a pack with both views) the main menu's Options
screen shows a `Mod: Stock` or `Mod: ShockWave` button (the keyboard options
slot); clicking it flips the pick, and accepting the options saves it as
`Mod = ...` in `OxideHour.ini` beside `Options.ini` and restarts the viewer
with it (Back drops the pick). `play` applies the saved choice at startup unless
`--profile`, `--mod-dir`, `OXIDE_HOUR_PROFILE` or `OXIDE_HOUR_PACK` name a
profile.

## LAN play

The `oxide-hour-net` crate ports retail's LAN stack: the 0xFADE-obfuscated UDP
packets, the lobby, lockstep with run-ahead and the logic CRC exchange. The
viewer's Multiplayer > Network > LAN lobby menus drive it. Each player runs the
viewer on the same network. The lobby listens on UDP 8086, so allow it through
the firewall. [Playing with a friend](#playing-with-a-friend) walks through a
game on a home network.

**Who can join.** The host refuses an Oxide Hour joiner whose build or INI
checksum differs. The build checksum covers the network code as well as the
simulation, so two different Oxide Hour builds never meet in a game. A retail
1.04 joiner, whose checksums are retail's own, is let in, as a retail host
would. Mixed games with the retail executable are tested headless in both
directions by `tools/lan_retail_mixed.sh`; [TESTING.md](TESTING.md) describes a
two-machine game with it.

**Network profiles.** When every player runs Oxide Hour the game uses the
Enhanced network profile; otherwise it uses retail's. No flag is needed: each
Oxide Hour viewer advertises what it supports in spare bytes of its lobby
messages, which retail never reads. The host starts the game with what every
player shares, so one player who advertises nothing (a retail game) makes the
whole game retail's. Enhanced never changes the game's commands or
simulation, only the network timing and recovery:

- The run-ahead comes from measured round trips rather than the worst
  latency. On a LAN a command takes about 130 ms with two players instead of
  230 ms, about 165-200 ms with three or four, and 300 ms with eight.
- Only the peer that is ahead slows down, and the game starts faster.
- A player whose viewer died can rejoin. The rejoiner loads a surviving
  peer's snapshot, checked by CRC, with a fallback to replaying the game; the
  others wait about 3 s. Snapshots go compressed (4-7 MB sent as
  0.3-0.55 MB). In long games a rejoin stalls the others about 6-9 s over a
  VPN and 17-21 s on a lossy 256 kbit/s link; early in a game 3.6-4.2 s.
- No false desync is reported when a player leaves or quits on a CRC frame,
  and the packet router passes a quit on, so nobody waits forever for a
  quitter they cannot reach.
- An opt-in mesh for three or four players (`lan-soak --mesh`) sends each
  command straight to every other player instead of through the packet
  router. Over a VPN a command takes about 400 ms instead of 500 ms, but a
  lossy link stalls more, so it is off by default.

**Desyncs.** A logic CRC mismatch shows "DESYNC DETECTED AT FRAME N" on both
peers. Under retail's profile the game keeps running, as in retail. Under the
Enhanced profile the peers resynchronise: the game pauses behind a
"Resyncing..." banner while the host's logic snapshot is sent to the others
and loaded, then carries on. It gives up only after three failures in a row.

```sh
oxide-hour-viewer play --lan-name Alice            # one machine
oxide-hour-viewer play --lan-name Bob              # the other
```

`--lan-ip ADDR` picks the interface when it is not detected, and
`--lan-loopback` lets two viewers on one machine find each other, for
example `--lan-loopback --lan-ip 127.0.0.1 --lan-name A` and
`--lan-loopback --lan-ip 127.0.0.2 --lan-name B`. Without a display,
`oxide-hour-tools lan-selftest` runs two bot peers over loopback and checks
that their CRC histories match; it is also the `lan_two_peer` test.

## Playing with a friend

Two players on one home network, each on Linux or Windows, in any mix.

1. **Get the same build.** Both players need the same Oxide Hour build: the
   host refuses a joiner whose simulation source differs. Build it once and
   copy the executables to the other machine, or build the same commit on
   both.
   - Linux: `cargo build --release -p oxide-hour-viewer -p oxide-hour-tools`
     gives `target/release/oxide-hour-viewer` and `oxide-hour-tools`.
   - Windows: cross-build from Linux as in
     [Building for Windows](DEVELOPING.md#building-for-windows) and copy
     `oxide-hour-viewer.exe` and `oxide-hour-tools.exe` from
     `target/windows/x86_64-pc-windows-gnu/release/`.
2. **Use the same game data.** Each player needs their own Zero Hour 1.04
   installation, with the same mod (or none) on both. The viewer reads it
   in place and never writes to it. Point `OXIDE_HOUR_INSTALL` at it and
   `OXIDE_HOUR_BASE_INSTALL` at the base Generals directory (`ZH_Generals`
   inside a combined install), as in [Watching a replay](DEVELOPING.md#watching-a-replay):

   ```sh
   export OXIDE_HOUR_INSTALL=".../Command & Conquer Generals - Zero Hour"   # Linux
   export OXIDE_HOUR_BASE_INSTALL="$OXIDE_HOUR_INSTALL/ZH_Generals"
   ```

   ```bat
   rem Windows (cmd)
   set OXIDE_HOUR_INSTALL=C:\Games\Command and Conquer Generals Zero Hour
   set OXIDE_HOUR_BASE_INSTALL=%OXIDE_HOUR_INSTALL%\ZH_Generals
   ```

   A joiner the host refuses sees the reason in the lobby, for example
   "Build mismatch: the host runs a different Oxide Hour build (its
   simulation source differs). Play with the same build." or "Content
   mismatch: the host's game data differs from yours (INI files,
   multiplayer scripts or mod archives). Use the same install and mod."
3. **Open the firewall** on both machines for incoming UDP 8086 (the lobby)
   and UDP 8088 (the game).
   - Windows: the first time the viewer opens the lobby, Windows Defender
     Firewall may ask whether to allow it. Allow it on Private networks, and
     make sure the home network is set to Private. If it never asked, run this
     in an administrator prompt: `netsh advfirewall firewall add rule
     name="Oxide Hour LAN" dir=in action=allow protocol=UDP
     localport=8086,8088`
   - Linux with firewalld:
     `sudo firewall-cmd --add-port=8086/udp --add-port=8088/udp` (add
     `--permanent` to keep it). With ufw:
     `sudo ufw allow 8086/udp && sudo ufw allow 8088/udp`.
4. **Start the viewer** on both machines with `oxide-hour-viewer play`
   (`oxide-hour-viewer.exe play` on Windows), then choose Multiplayer and
   Network to open the LAN lobby. Type your name in the lobby's name box,
   or pass `--lan-name NAME`. If the lobby shows the wrong address (it
   prints "Your LAN address" when it opens), pass `--lan-ip A.B.C.D`.
5. **Host and join.** One player presses Host and picks the map, the
   starting cash, the superweapon limit and the other slots (open, closed or
   a computer, with faction, colour and team). The other selects the game in
   the list and joins. The joiner accepts, and the host presses Start.
6. **If you cannot see each other's games**, broadcasts are probably
   blocked: Wi-Fi client isolation, a guest network or the firewall. After
   10 s with nobody seen, the lobby lists the ports to open and how. Use
   Direct Connect (the lobby's Direct Connect button) instead: the host
   presses Host there, and the joiner types the host's address (shown as
   "Your LAN address" in the host's lobby, or under Local IP on the Direct
   Connect screen) and presses Join.
7. **Check the network** with `/doctor` typed into the lobby chat. Or, with
   the viewer closed, run `oxide-hour-tools lan-doctor` (`--listen 10`
   listens longer for the other player's lobby). It lists the machine's
   addresses, checks that UDP 8086 and 8088 are free and that broadcasts
   leave the machine, and prints the firewall command for this system.

The viewer remembers the name, the last Direct Connect addresses, your
faction and colour, and the host's map, cash, superweapon limit and computer
players in `Network.ini`, beside `Options.ini`. That is `~/.config/oxide-hour`
on Linux and `%APPDATA%\oxide-hour` on Windows; `OXIDE_HOUR_CONFIG_DIR`
overrides the location. Command-line flags win over saved values. Up to
1.0.0 the folder was `iron-dunes`; the first start of a later build copies it
to `oxide-hour` and leaves the old one as it was.

In the lobby, `/profile retail` makes this viewer offer only retail's
network profile (no rejoin), and `/profile enhanced` switches back. Both
are saved; `--lan-retail` forces retail for one run.

In a game, F11 shows a network panel near the top right: each player's ping,
the run-ahead and frame rate, stalls, resends and traffic. If your viewer
crashes, start it again within two minutes and press "Rejoin last game" in
the lobby (Enhanced profile only). Your viewer loads a surviving player's
snapshot of the game (checked by CRC; if the check fails it replays the
game from the start instead), and the other players wait about 3 s.

**Replays and desyncs.** Every LAN game is recorded in the `Replays`
directory under the same configuration directory: `LastReplay.rep`, plus a
`LAN_<date>_<time>_<map>.rep` copy that the next game does not overwrite.
The lobby names the file after each game. If the game desyncs ("DESYNC
DETECTED AT FRAME N"), each viewer also writes
`<same name>_desync_slot<N>.txt` beside the replay, and the lobby names that
file too. To report a desync, send both players' desync reports and both
replays (the `LAN_*.rep` copies, or `LastReplay.rep` before you play again),
and the output of:

```sh
oxide-hour-tools desync-diff host_desync_slot0.txt joiner_desync_slot1.txt
```

It names the first object and field whose state differs between the two
machines.
