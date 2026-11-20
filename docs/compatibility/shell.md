# Shell, control bar and the program

Menus, load and score screens, the control bar, preferences files, fullscreen,
crash and stop reports.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 471

Shell window transitions follow retail's integer arithmetic.
WindowTransitions WINFADE (2), WINSCALEUP (3), MAINMENUSCALEUP (4),
MAINMENUMEDIUMSCALEUP (10) and MAINMENUSMALLSCALEDOWN (11) are
ported (fade alpha 25*ds; scale-up from the centre with inc =
size/6; the grow-marker move and grow), with the main-menu hover
emblems, the campaign click's
setGroup/remove/winHide/reverse/setGroup order and
MainMenuDefaultMenuLogoFade after a doPop back to the main menu.
Departure (a model, not observable): retail's winHide from a
transition stays on the window; the port re-applies hides every
frame from the handler, so the lasting styles keep the latest
stamped hide per window, including direct hide_window calls, and
reset_windows (MainMenuInit) drops them back to the script's
hiding. populateMapListbox puts the name of a multi-column list in
the last column (column 0 is the star).

### Note 472

Skirmish.ini stores the skirmish setup beside Options.ini.
SkirmishPreferences is read when the menu opens (play's non-flag
path only) and written by Back and Start: UserName, Color,
PlayerTemplate, Map, StartingCash, SuperweaponRestrict, SlotList
and FPS, keeping other keys. Departure: Map is written as the
port's MapCache path rather than retail's absolute lower-case path;
both read back case-insensitively as a path the cache has. Tests
never touch the file.

### Note 473

Options combo, score screen and load screens follow retail.
The options detail combo has EA 1.04's four entries (High, Medium,
Low, Custom); the community-built screenshot oracle's fifth entry,
Very High with a scroll bar, is not followed. The GameLOD presets
and advanced options apply and persist to Options.ini as
OptionsMenu::saveOptions writes them, but the renderer does not yet
change its draw detail with them, and Custom falls back to the High
preset for anything not set. The score screen's parent is W3DNoDraw
and its push buttons use entries 0, 6 and 5; the ScoreScreenShow
transition group (TEXTONFRAME, SCORESCALEUP, COUNTUP) is not
ported, so the columns appear settled at once. Load screens follow
GameLogic::getLoadScreen: skirmish and LAN get
MultiPlayerLoadScreen, shell replays get ShellGameLoadScreen (title
and legal text for 3 s on the first load). Departures: no load
progress is reported, so the bars stay at 0; a random side shows
the observer, where retail has it resolved before the screen; the
map preview fills the window instead of keeping the map's aspect.

### Note 475

The bare program plays; crashes leave a report.
Port-only client behaviour. Run with no arguments, the program
starts the game (it used to print its usage; --help and --version
still work). Install discovery checks Steam, then the Windows
registry, then the retail EA Games folders, and on Linux the
drive_c Program Files folders of WINEPREFIX, ~/.wine and Lutris
prefixes, and with none found the window lists the places it
looked. A stock install whose INI CRC checkpoints are not 1.04's
gets a warning; the check is skipped with a mod. A panic hook
writes <config dir>/crashes/crash-<secs>-<pid>.txt with the
version, platform, command line, IRON_DUNES_* settings, location,
message and backtrace. None of this touches the simulation.
docs/TESTING.md is the tester checklist.

### Note 478

Load screen progress is reported by stage; it waits for the game.
GameLogic::startNewGame reports LOAD_PROGRESS stages through
oxide_hour_tools::load_progress, a thread-local listener only the
client sets. START..PATHFINDER (0-21), the network-buildings loop
(81..90) and the client's PRELOAD/CAMERA/CAMERA2/END (91-93, 100)
are covered. Retail also adds 1 to the object loop for every 500 ms
of wall time, up to 80; the port does not, so the bar jumps from 21
to 81. A campaign's SinglePlayerLoadScreen gets no progress, and
LAN peers' progress is not sent, so their bars stay at 0. Retail
builds the MultiPlayerLoadScreen after populateRandomSideAndColor
and populateRandomStartPosition; the port's logic runs on its own
thread, so the shell stays drawn until the thread reports the
resolved GameInfo, then builds the screen with the apparent sides
and colours. Under retail's observer apparent-colour quirk, the
port shows no colour.

### Note 479

The map list: user maps, and preview icons per window.
The list dedupes on (player count, display name) and the last file
key wins. User maps are scanned from the .map files; the user
data's MapCache.ini is not read. KINDOF_TECH_BUILDING and
KINDOF_SUPPLY_SOURCE_ON_PREVIEW objects come from the loaded
ThingFactory, as MapFileHandling's getThingTemplate does.
TheSupplyAndTechImageLocations is one global in retail, filled by
whichever positionStartSpots ran last; the port gives each preview
window its own map's positions.

### Note 480

Load, score and transition screens in the shell.
Load screen: retail runs LoadScreen::init, then
LOAD_PROGRESS_START, then the loads. The port's headless start
reports PARTICLE and LOAD_MAP before Resolved, so the viewer's
LoadQueue keeps those events and replays them after Resolved and
START. In a shell script each pass draws one load update; after a
click at P the shell shows through P+6, P+7 is black, and the start
is held until the queue drains. Outside scripts every queued update
applies on each draw. The port reports fewer updates than retail's
20.
Score screen: ScoreScreenShow (WindowTransitions.ini: TEXTONFRAME
headers, SCORESCALEUP cameos, COUNTUP values) steps once per draw
in a script and 30 a second otherwise. It also runs on challenge
and campaign screens; retail's use there is unchecked.
Transitions: TYPETEXT, SCREENFADE and FULLFADE follow
GameWindowTransitionsStyles.cpp. drawTypeText is approximated: the
partial text sits where the whole label would, with no word wrap.
The first main menu fades in from black; MainMenuFade and
CONTROLBARARROW are not ported. Difficulty typing runs about 7
frames ahead of retail.

### Note 481

SkirmishStats.ini is written at the options screen.
SkirmishStats.ini sits beside Options.ini in UserPreferences format
with SkirmishBattleHonors' keys (Wins, Losses, WinStreak,
BestWinStreak, Honors bits, `<map>_<2|3|4>` endurance, LastHouse,
LoyalGames; campaign and challenge keys are read only). Retail
records in the score screen's populatePlayerInfo; the port records
when an options-screen skirmish first shows an outcome. Not set:
the SCUD/PPC/Nuke, Apocalypse, BattleTank and AirWing honors (the
client has no ScoreKeeper per-template or per-kind counts) and the
sandbox and still-active-player skip. The map list's endurance
stars are not drawn: a text list box has no image cells.

### Note 489

Unbuildable build buttons are hidden by the viewer.
Retail's getCommandAvailability returns COMMAND_HIDDEN for
UNIT_BUILD and DOZER_CONSTRUCT when getBuildable is No, or
Only_By_AI for a non-computer player (ControlBarCommand.cpp:1144,
1200), so the USA barracks does not show AmericaInfantryBiohazardTech.
The logic's client_action::command_availability makes this test
(the template with its script buildable override), so the viewer
hides the button exactly as retail does. Retail tests it inside its
switch, after the gates that restrict an object that is disabled,
moving with MUST_BE_STOPPED, NEED_UPGRADE, NOT_QUEUEABLE or
single-use; the port tests it first, so the button is hidden in
those cases too.

### Note 490

A command button without a ButtonImage draws only its border.
Retail keeps the previous enabled image there, which may be a stale
image from the last context. The port shows no image. Client only.

### Note 492

A replay push-button tooltip follows a stand-in for markUIDirty.
Retail's commandButtonTooltip returns early for a push button in a
replay (isInReplayGame), but ControlBar::update runs
repopulateBuildTooltipLayout when the UI is dirty, and that ends in
hide(FALSE) without a replay test, so the popup can still appear.
The port has no markUIDirty; it repopulates when the selection, the
rank or purchase points, or the selected bar's buttons, group or
upgrade cameos change. Retail's other triggers (destroying a local
special-power object, a beacon, a selected object's rally point or
promotion, ShowControlBar) are not tracked. Client only.

### Note 493

The replay diplomacy shot lacks the Communicator tooltip.
Retail shows it there, from the repopulate path of note 492; the
port marks nothing dirty in that window, so it shows no popup. The
retail trigger is unidentified. Client only.

### Note 499

Shell text draws bold fonts in the bold face and centres a static text's block.
- A font with `BOLD: 1` (a WND `FONT` or its header template's `Bold`) is
  drawn in the system's bold Arial face (fontconfig's `Arial:bold`, which is
  Liberation Sans Bold on Linux; `arialbd.ttf` on Windows), as
  `FontCharsClass::Create_GDI_Font` asks GDI for `FW_BOLD`. This applies to WND
  text and the credits. Before, WND text ignored bold and the credits struck
  the regular face twice a pixel apart. The double stroke is kept only where
  no bold face is installed. The superweapon timers still use the double
  stroke, because this lane covered the shell only.
- `drawStaticTextText`: a centred static text centres its block by the widest
  line (`getSize`), and its lines start at the block's left. Only a window
  with `WRAP_CENTERED` (`setWordWrapCentered`) centres each line. A wrapped
  static text's lines are one font height apart (`Render2DSentence`'s
  `Cursor.Y += char_height`, GDI's `tmHeight`), and the block is centred in
  whole pixels (`size.y / 2 - textHeight / 2`). Before, the port centred
  each line and spaced the lines 10/7 of the capital height apart.
- Harness: `tools/retail_shell_screenshots.sh` and `tools/compare_shell.sh`
  take `SKIRMISH_INI`, so both runs start from the same skirmish
  preferences. The old 0.758 load-screen score compared a different map and
  a randomly drawn general (retail's profile kept a user map from an
  earlier run, and Random is seeded from the wall clock).
- Scores (SSIM, same preferences for both builds): skirmish load screen
  0.964 -> 0.994. Credits r120-r240 0.995/0.969/0.957/0.943/0.926/0.900 ->
  0.997/0.974/0.962/0.947/0.928/0.905. Survey A: load 0.984 -> 0.991,
  loadreplay 0.980 -> 0.984, credits 0.936 -> 0.940; the other 12 screens are
  unchanged.

### Note 500

A disguised enemy's portrait and tooltip show its disguise, and a garrison's tooltip its apparent controller.
- `ControlBar::setPortraitByObject`: a selected object whose drawable's
  stealth look is `STEALTHLOOK_DISGUISED_ENEMY` shows its drawable's
  template's `SelectPortrait` and upgrade cameos. A disguised one
  (`isDisguised`) takes its player upgrades from the disguise's player
  (`getNthPlayer(getDisguisedPlayerIndex())`, none for an index of no
  player). A disguise whose template is `SHOW_PORTRAIT_WHEN_CONTROLLED`
  (a bomb truck as a civilian car) shows no portrait. The observer's
  portrait never swaps, because observers are allies of everyone. Before,
  the port always showed the real unit.
- `InGameUI::createMouseoverHint`: the tooltip's player is a garrison's
  `getApparentControllingPlayer(localPlayer)`, else the controller. A
  disguised `DISGUISER` whose player is not allied with the local player's
  default team, seen by an active local player, is named as its disguise
  (`ThingTemplate:<real name>` stays the fallback label). It shows the
  disguise's player name and colour, and no tooltip when that index has no
  player. A replay's observer is never active, so it sees the truth. The
  colour is otherwise the controller's indicator colour, or a garrison's
  apparent controller's colour. Before, the port named and coloured every
  object by its real template and controller.
- Stealth looks (`calcStealthedStatusForPlayer`, `Drawable::setStealthLook`)
  read `isDisguised` (`m_disguiseAsTemplate != NULL`), not `m_disguised`.
  These differ during the first half of each transition: the template is
  set when a disguise starts and cleared when a reveal starts, while
  `m_disguised` flips at the halfway points.
- Not ported: `Object::m_indicatorColor` (a custom indicator colour). The
  port has no such field, so the tooltip always uses the player's colour.
- Checks: `controlbar::disguise_tests` (enemy, ally, owner, observer),
  viewer release tests 374/374, workspace clippy, fmt, stock
  `context-test` (30 steps passed). There is no retail screenshot comparison,
  because getting a hover tooltip over a disguised truck in the oracle needs
  desktop input.

### Note 517

An incomplete packaged program stops with an explicit message instead of
falling back to an installation. Port-only behaviour (the packaging is the
port's own). Patch: forkPKG1.patch (abb42bd4).

- A user copied the c130 Windows package to a PC on a USB stick and the copy
  was cut short. The program itself ran, but with the pack's tail gone no pack
  was found, install discovery found the installed Zero Hour, and the game
  silently ran the stock profile instead of the pack's ShockWave.
- `vfs::executable_image_end` finds where a PE or 64-bit ELF program's own
  bytes end; `vfs::find_truncated_pack` reports a program with no valid tail
  whose image is followed (past up to 4 KiB of zero padding) by `IDPK`: where
  the pack starts, the file's length and, when the header survived, the least
  length a whole copy has.
- With no pack found and no profile, mod directory or `IRON_DUNES_INSTALL`
  named, the viewer prints and shows "THIS PROGRAM'S GAME CONTENT IS
  INCOMPLETE" with the sizes, and does not search for an installation.
  `-nopack` programs are unchanged. docs/TESTING.md says to compare size or
  SHA256SUMS and eject USB sticks.
- Tests: `a_program_whose_pack_was_cut_short_is_found_with_its_whole_length`,
  `a_cut_short_copy_of_a_packaged_program_is_found`,
  `a_cut_short_program_says_it_is_incomplete_with_its_sizes`.

### Note 519

A full airfield greys its plane build buttons, and low power no longer says
"insufficient funds" (client only; found in the first real Windows playtest).
Patch: forkCL70.patch (76d7a824).

- `ControlBar::getCommandAvailability` greys a `UNIT_BUILD` button for
  `CANMAKE_PARKING_PLACES_FULL`, from `ProductionUpdate::canQueueCreateUnit`.
  The port checked queue, prerequisites and money but not parking, so the
  button looked live and did nothing. `production::parking_places_full` now
  holds that gate, shared by `queue_create_unit` and the availability check.
  Not modelled: `canMakeUnit`'s early OK for a special-power construction
  button.
- `Eva::message_should_play` applied the low-power test to messages 0 and 1,
  so any low-power player heard "insufficient funds" (it outranks low power).
  Retail's `s_shouldPlayFuncs` (Eva.cpp) and the 1.04 table at 0x54ddb8 have
  `shouldPlayLowPower` at index 0 only. Remaining lead: the port never flags
  INSUFFICIENTFUNDS itself on a refused build.
- Tests: `a_full_airfield_greys_its_jet_build_button`,
  `low_power_never_says_insufficient_funds`.

### Note 522

The general's promotion buttons and the special-power shortcut buttons show
a tooltip with name, description and cost, as retail (client only). Patch:
forkCL74.patch (2551bb6c).

- `ControlBar::setControlCommand` gives every command button with a
  TextLabel or a science `commandButtonTooltip` `showBuildTooltipLayout`.
  The port gave neither the purchase window's science buttons nor the
  shortcut buttons a tooltip, in stock and ShockWave alike.
- A science button shows `ScienceStore::getNameAndDescription` (the first
  level the player lacks, else the last) and `TOOLTIP:ScienceCost` when the
  purchase cost is above 0. A shortcut button shows the purchase button's
  ConflictingLabel and DescriptLabel. Each waits for its window's
  TOOLTIPDELAY and is skipped in a replay.
- Tests: `a_science_tooltip_shows_the_first_level_not_had`,
  `a_shortcut_tooltip_takes_its_purchase_buttons_text`, and the install test
  `each_promotion_button_names_and_describes_its_science`.

### Note 524

A fire-weapon command button tests NEED_TARGET_POS before its object
options, as `GUICommandTranslator::doFireWeaponCommand` (client only).
Patch: forkCL76.patch (d0a0f114).

- A button without CONTEXTMODE_COMMAND (ShockWave's Sentry Drone scanner:
  FIRE_WEAPON with NEED_TARGET_ENEMY_OBJECT, NEED_TARGET_NEUTRAL_OBJECT and
  NEED_TARGET_POS) is handled there, not in CommandXlat's context path. It
  sends MSG_DO_WEAPON_AT_LOCATION at the terrain point (naming the valid
  object under the cursor, or INVALID_ID); only otherwise
  MSG_DO_WEAPON_AT_OBJECT on a valid object. The port called the context
  path's object-first order, so a ground click did nothing.
- About 40 ShockWave buttons had this option mix (Tomahawk, SCUD, cannons,
  Scorpion rockets, Rail Gun, airstrikes and others). Stock has none.
  `CONTEXTMODE_COMMAND` buttons keep the object-first order.
- Tests: `a_position_or_object_fire_button_fires_at_bare_ground` and the
  install test `a_sentry_drones_scanner_fires_at_the_ground_clicked`.

### Note 526

The game starts in borderless fullscreen, as retail's fullscreen default;
`-win` or `--windowed` asks for a window, and Alt+Enter toggles and is
remembered (port-only display behaviour, client only). Patch:
forkCL78.patch (27a04e29).

- Retail runs fullscreen unless started with `-win`, in exclusive mode at the
  Options resolution with no run-time toggle. The port uses winit borderless
  fullscreen on the current monitor, rendering at its size. The choice is
  the first that applies of: `-win`/`--windowed` (exported as
  IRON_DUNES_WINDOWED), IRON_DUNES_WINDOWED, the `Windowed = Yes|No` line of
  the port's `IronDunes.ini`. While fullscreen and focused the mouse is
  confined to the window, as retail clips the cursor.
- Scripted and fixed-size runs (`--size`, `--shell-script`, `--game-script`,
  autotests) always use a window. No logic change.
- Tests: 3 in `display_mode.rs` (precedence, flag stripping, ini rewrite).

### Note 528

The skirmish score screen's Tactical Analysis box shows the academy's advice.
Patch: forkCL73.patch (9906663f).

- `AcademyStats` (EA AcademyStats.cpp/.h) is ported in
  `crates/logic/src/academy.rs` as `Player::academy`. Its `crc()` is empty and
  `Player::xfer` does not save it, so CRCs and saves are unchanged.
- Each stat is recorded at the retail call sites, and the original's quirks
  are kept because they decide which tips can come up: the supply centre
  always costs 1000 for tip 2; `update` runs every frame; income is never
  hooked because tip 30 ("NoIncome") is always available through the unsigned
  `m_lastIncomeFrame - now`; tip 31 never comes up (only the neutral player's
  mines are counted); tips 21 and 32 are never ruled out.
- `calculateAcademyAdvice` gives the local player one tip, from tier 1, then 2,
  then 3, drawing `GameClientRandomValue` from the viewer's own clock-seeded
  generator (retail's client generator is not deterministic either). The tip
  is drawn once, as the score screen comes up, in `ListboxWarschoolAdvice`
  (word-wrapped, white, clipped, `W3DGadgetListBoxDraw`).
- It shows only in a skirmish (or internet) game with the local player listed,
  as `populatePlayerInfo` does. LAN keeps the list empty and replays and
  campaigns keep it hidden, as retail. User-reported: the box was empty.
- Tests: `academy::tests` (selection, fall-through to tier 2, record
  arithmetic, unsigned random ranges) and `score::tests`.

### Note 534

No "not ported" stop is reachable in a normal skirmish or LAN game, and a
stop is now visible (forkAUDIT1; the stop report is port-only, retail would
crash or misbehave).

- Audit: all 2,103 stock and 2,858 ShockWave object blocks parse with no
  NotPorted module data; every player-facing template (1,189 stock, 1,277
  ShockWave) placed and fought in a headless skirmish gives 0 stops; every
  special power fired (150 stock, 162 ShockWave templates) gives 0 stops
  except the Spectre Gunship without a target, which retail cannot do either;
  every script action and condition in the 150 stock and 193 ShockWave
  multiplayer maps and the skirmish and multiplayer script files is ported.
  The remaining stop sites are data guards, retail's own null dereferences
  or rare player combinations.
- A logic error in a game being played now writes
  `crashes/stop-<time>-<pid>.txt` (version, build, platform, command line,
  `IRON_DUNES_*` settings, frame, error and the replay's location) and shows
  a red "THE GAME HAS STOPPED" banner with the reason, the report path and a
  request to send it with the replay. Esc closes the program, since the quit
  menu cannot end a game whose logic is gone. A panic keeps its crash report.
  Before, the picture froze and only the window title (invisible in
  fullscreen) said why.
- Tests:
  `crash::tests::a_stop_report_names_the_build_the_frame_the_error_and_the_replay`
  and `play::stop_banner_tests::a_stop_message_is_cut_to_the_banner_width`.
