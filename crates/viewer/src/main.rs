//! `oxide-hour-viewer`: the game client. With no arguments (or `play`) it
//! opens the game at its main menu; its other modes play a retail replay
//! headless and draw it from above, piping the frames to `ffmpeg` (or
//! writing PPM files), watch a replay live in a window (`watch`, `watch3d`),
//! or run the headless checks (`context-test`, `draw-check`, `ui-dump`,
//! the asset and build sweeps).
//!
//! # Map of the modules
//!
//! The game (`play`) runs on two threads: the window thread draws and
//! takes input, the logic thread runs the simulation and hands the window
//! a snapshot each frame (see [`play`]'s own docs).
//!
//! - **Start-up:** `install_discovery` (finding the Zero Hour install),
//!   `mod_choice` (stock or ShockWave), `display_mode`, `profile_args`,
//!   `crash` (crash and stop reports).
//! - **Shell:** [`setup`] (main menu, skirmish setup, map list, campaigns
//!   and the Generals' Challenge, load screens; `setup::lan_shell` for the
//!   LAN lobby and game options), `campaign` (`TheCampaignManager`),
//!   `menus` (options, exit), `save_menu`, `replay_menu`, `credits`,
//!   `transitions` and `wnd` (retail's `.wnd` layouts).
//! - **The game:** [`play`] (the logic thread, snapshots, input, camera,
//!   overlays and screens) and `save_play` (saving and loading a game).
//! - **In-game UI:** [`controlbar`] in its frame (`chrome`), `generals`
//!   (generals' powers), `hud`, `radar`, `diplomacy`, `observer` (the
//!   observer's control bar), `score` and `endgame`, `script_ui`,
//!   `mouse_tip`, `cursor`, `placement` and `context` (what a click
//!   means), `select_rules` and `picking`.
//! - **World drawing:** [`watch3d`] (the drawn objects and
//!   [`watch3d::PlayScene`], shared by `play` and the `watch3d` mode),
//!   [`models`] (W3D models), `animate`, [`effects`], `particles` and
//!   `w3d_particles`, `terrain3d`, `roads`, `trees`, `shadow`, `decals`,
//!   `fog` (what the local player sees), `snow`, `water_tracks` and
//!   [`render3d`] (the wgpu renderer).
//! - **Sound:** `audio`, `play_audio`, `responses` (unit voices).
//! - **Checks:** `context_test`, `asset_sweep`, `model_sweep`,
//!   `build_sweep`.

mod anim2d;
mod animate;
mod asset_sweep;
mod audio;
mod build_sweep;
mod campaign;
mod chrome;
mod client_profile;
mod context;
mod context_test;
mod controlbar;
mod crash;
mod credits;
mod cursor;
mod debris;
mod decals;
mod diplomacy;
mod display_mode;
mod effects;
mod endgame;
mod fog;
mod font;
mod generals;
mod hud;
mod icons;
mod input;
mod install_discovery;
mod interpolate;
mod menus;
mod mod_choice;
mod model_sweep;
mod models;
mod mouse_tip;
mod observer;
mod particles;
mod picking;
mod placement;
mod play;
mod play_audio;
mod power;
mod profile_args;
mod radar;
mod radius_cursor;
mod render3d;
mod replay_menu;
mod responses;
mod roads;
mod save_menu;
mod save_play;
mod scene;
mod score;
mod screen_filter;
mod script_ui;
mod select_rules;
mod setup;
mod shadow;
mod skirmish_stats;
mod snow;
mod stealth_look;
mod streak_line;
mod superweapons;
mod terrain3d;
mod transitions;
mod trees;
mod ui_marks;
mod view_fx;
mod visuals;
mod w3d_particles;
mod watch;
mod watch3d;
mod water_tracks;
mod wnd;
mod world_text;

use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::replay::{run_replay_observed, ReplayOptions};
use oxide_hour_viewer::Image;
use scene::Canvas;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The release this program is: `tools/package.sh` sets
/// `OXIDE_HOUR_VERSION` for a packaged build, otherwise the workspace version.
const VERSION: &str = match option_env!("OXIDE_HOUR_VERSION") {
    Some(version) => version,
    // The 1.0.0 name, for build scripts that still set it.
    None => match option_env!("IRON_DUNES_VERSION") {
        Some(version) => version,
        None => env!("CARGO_PKG_VERSION"),
    },
};

const USAGE: &str = "\
Usage:
  oxide-hour-viewer             with no command, the game (as `play`).
  oxide-hour-viewer --version   prints the release; --help prints this.

  A crash writes a report (the release, the build, the panic and its
  backtrace) to crashes/ in the configuration directory
  ($XDG_CONFIG_HOME/oxide-hour or ~/.config/oxide-hour; on Windows
  %APPDATA%\\oxide-hour; OXIDE_HOUR_CONFIG_DIR overrides it) and says where;
  OXIDE_HOUR_TEST_CRASH=1 crashes on purpose to check it.

  With no OXIDE_HOUR_INSTALL, a program holding no content pack (or run with
  --profile stock) looks for Zero Hour in the Steam libraries and, on
  Windows, the retail installer's registry key; OXIDE_HOUR_NO_DISCOVERY=1
  turns the search off.

  Every mode takes --profile <stock|mod|shockwave|shockwave+classic> and
  --mod-dir <dir> (or OXIDE_HOUR_PROFILE and OXIDE_HOUR_MOD_DIR): the mod's
  archives (.big or .gib) are read in place in retail load order. A mod
  directory alone is ShockWave when it holds Shockwave_Lnchr.dat.

  oxide-hour-viewer replay <replay.rep> [--out <video.mp4>] [--ppm-dir <dir>]
      [--from <frame>] [--until <frame>] [--every <n>] [--speed <x>] [--scale <px per cell>]

Plays the replay headless (OXIDE_HOUR_INSTALL names the game,
OXIDE_HOUR_REPLAY_CORPUS the user-map root) and draws every <n>th logic
frame (default 2) from above: the shaded terrain, water in blue, and each
live object in its player's colour (structures as outlined squares, units
as discs, projectiles as dots). --out pipes the frames to ffmpeg as an
H.264 video playing at --speed times real time (default 1); --ppm-dir
writes one PPM per drawn frame instead. --scale is image pixels per map
cell (default 3). The run goes on past CRC mismatches.

  oxide-hour-viewer watch <replay.rep> [--from <frame>] [--scale <px per cell>]
      [--speed <x>] [--screenshot-after <frame> --screenshot <file.png|.ppm>]

Plays the replay in a window at 30 logic frames a second (frames before
--from run unpaced and undrawn; --scale defaults to 4). Space pauses, `.`
steps one frame while paused, + and - change the speed (0.25x to 16x),
the arrows or WASD pan, the mouse wheel zooms, Home resets the view and Esc
quits. --screenshot writes the window's picture once a frame at or after
--screenshot-after is shown, then quits.

  oxide-hour-viewer watch3d <replay.rep> [--from <frame>] [--speed <x>]
      [--height <camera height>] [--at <x>,<y>[,<z>]] [--until <frame>]
      [--player <n>] [--record <file.mp4> --until <frame>]
      [--screenshot-after <frame> --screenshot <file.png|.ppm>]
      [--retail-view] [--oracle-clock] [--size <W>x<H>]

Plays the replay in 3D (wgpu): the map's textured terrain under the game's
camera pitch, water, and every live object's animated W3D model (a box in
its player's colour where none loads), with the particle systems of weapon
fire, detonations, deaths and damage, under player <n>'s shroud (the first
human player's by default). --at points the camera at a world
position, --until stops after a frame, and --record pipes every frame from
--from to --until to ffmpeg (on the PATH) at 30 frames a second. WASD or
the arrows pan, Q and E turn, the mouse wheel zooms, Home resets the
camera; Space, `.`, + and - and Esc as for watch. --audio plays the
game's sounds (weapon fire and loops, deaths, detonations, ambients)
through PipeWire's pw-cat or pacat; --audio-wav <file.wav> also records
the mix, written on exit; --music adds the in-game music playlist.
--retail-view starts the camera where a retail replay does (the
recorder's start position at the default pitch and zoom) and draws no
shroud, as the replay observer sees it; with it, --at's <z> is the pivot
height the screenshot oracle's view logged (its lookAt re-pivots on the
ground there; retail keeps the start's); --oracle-clock steps animations
by the oracle's 33.3 ms sync time, not retail's 33; --size fixes the window's size
in pixels. tools/compare_retail.sh compares such screenshots with
retail's.

  oxide-hour-viewer audio-render <replay.rep> --until <frame> [--from <frame>]
      [--at <x>,<y> | --headless] [--out <file.wav>] [--live] [--music]

Plays the replay headless and mixes the sounds of frames --from..=--until
to a 44.1 kHz stereo WAV (default target/viewer/audio.wav), heard from a
microphone over --at (default: where retail's replay camera starts, over
the recorder's start; without one, following the latest sound out of
earshot), and prints each second's peak and RMS level. --headless keeps the
listener at the world origin, as retail's -headless oracle (whose view never
moves it) hears the game. --live also plays it.

  oxide-hour-viewer play [--map <name>] [--faction <F>] [--ai-faction <F>]
      [--difficulty easy|normal|hard] [--opponents <1-7>] [--seed <n>] [--speed <x>]
      [--autotest <frames>] [--game-test <frames>] [--screenshot <file.png>]
      [--debug-kill-enemy <frame>] [--generals-shot <frame>]
      [--no-audio] [--no-music] [--audio-wav <file.wav>]
      [--record <file.mp4> [--record-frames <a-b,c-d...>]]
      [--lan-name <name>] [--lan-ip <A.B.C.D>] [--lan-loopback] [--lan-retail]
      [--replay <file.rep> [--replay-selects] [--replay-observer]]
      [--observe-player] [--screenshot-after <frame>]
      [--size <W>x<H>] [--shell-script <file> --screenshot <file.png>]
      [--game-script <file> --screenshot <file.png>] [--no-interpolate]
      [-win | --windowed | --fullscreen]
  oxide-hour-viewer play --campaign <USA|GLA|China|CHALLENGE_n>[:<mission>]
      [--general <n>] [--difficulty easy|normal|hard] [options as above]
  oxide-hour-viewer play --list-maps

A live 1v1 skirmish in 3D: you are player 1 against one computer player
on a stock map (default Tournament Desert; --map takes any part of a
name, e.g. \"Tournament Desert\", \"Tournament Island\", \"Twilight Flame\",
\"BarrenBadlands\" or \"Golden Oasis\"; --list-maps prints them all).
Factions are FactionAmerica (default), FactionChina or FactionGLA (and
the generals' factions); difficulty defaults to hard. Left click selects
your unit or building (shift adds, a double click selects every unit of
that type on screen, ctrl+A all your units), a drag box-selects units,
right click is the context command (move, attack, enter, dock, repair,
get repaired, resume construction, capture...; ctrl forces an attack, Alt
adds waypoints). The keys are retail's CommandMap.ini: S stops, E selects
the units matching the selection (on screen, else across the map), X all
your combat units, H looks at your command centre, ctrl+H selects your
hero, ctrl+arrows the next or previous unit (left, right) or worker (up,
down); ctrl and a digit make a team of the selection, the digit selects
it, shift and the digit adds it and Alt and the digit looks at it;
ctrl+F1..F8 bookmark the camera and F1..F8 return to it. A command bar
button's underlined letter (the & in its name) presses it when released,
as A for attack move. The arrows or the mouse at the window's border pan,
keypad 4 and 6 turn, 8 and 2 and the wheel zoom, keypad 5 or Home resets
the camera, Space looks at the latest radar event, Pause or P pauses and
Esc quits. Holding the cursor on a button shows its name, cost, build
time, description and missing prerequisites; buttons click as retail's do. The radar at the bottom left shows the
map and the objects (only yours without a radar building): a left click
there moves the camera, a right click orders the selection there.
The command bar shows the selection's buttons: a structure button places
the building (press to anchor, drag or wheel to turn, release to build,
right click cancels), unit and upgrade buttons queue at the factory, a
right click on a queued item cancels it, a button that needs a target
(guard, attack move, rally point, special powers) waits for a left click
on one, and the cursor names what a right click would do. The game stops at VICTORY
or DEFEAT. The game's sounds play (weapon fire, deaths, your units'
responses, \"construction complete\" and \"unit ready\" voices) through
pw-cat or pacat unless --no-audio, with the game's music playlist unless
--no-music; --audio-wav also records them, one logic frame of sound a
frame. --record pipes the window's frames to ffmpeg (an MP4), one a logic
frame, the logic waiting for each; --record-frames takes only those
ranges of logic frames, which cut the --audio-wav recording the same way.
--autotest clicks your starting dozer, orders a move beside it, waits
<frames> frames, then builds a power or supply structure with it and a
unit at the command centre, makes and recalls team 1 and clicks the radar,
checking each step (exit 0 or 1); --screenshot saves the picture at the
end, plus -ghost, -hud and -radar pictures on the way.
--debug-kill-enemy (a test) has the computer resign at <frame> through
its own MSG_SELF_DESTRUCT, waits for VICTORY, saves --screenshot and
exits 0 on a victory; in a mission it is the debug build's DEMO_WIN,
which runs the scripts' VICTORY.
--replay plays a recording's game (its map, sides and seed, started as
playback starts it, its commands on their frames) as its local player
sees a live game, HUD and all; --screenshot-after saves --screenshot once
that frame is drawn and quits, and --size fixes the window's size in
pixels. tools/compare_retail.sh --play compares such screenshots with
retail's (tools/retail_screenshots.sh with PLAYER_VIEW=1). --replay-selects
puts the local player's recorded selections on screen too, as the clicks
that made them did (retail_screenshots.sh's SELECT_CLIENT=1).
The game starts in borderless fullscreen on its monitor, as retail does,
unless -win (or --windowed, or OXIDE_HOUR_WINDOWED=1) asks for a window;
Alt+Enter switches between the two and the choice is kept in OxideHour.ini
for the next start. Scripted and --size runs always use a window.
The window redraws at the display's rate and blends the posed models
between the last two logic frames (at most one frame behind the newest);
--no-interpolate, or OXIDE_HOUR_INTERPOLATE=0, draws each logic frame's
exact pose as retail does. Scripted and screenshot runs draw exact poses
unless OXIDE_HOUR_INTERPOLATE=1.
--replay-observer sees the replay as retail plays one back, as its
ReplayObserver: the map revealed, the radar on and the observer's control
bar, whose player buttons show a player's counts and money. A game whose
local player is an observer (or has been defeated) gets that bar too.
--observe-player (the community build's player observer, off in retail)
also shows the game as the looked-at player sees it.
--shell-script opens the shell and walks it as a script says, one line
a shell redraw: `PASS move X Y`, `PASS click X Y`, `PASS down X Y` and
`PASS up X Y` (the left button held down and let go, a push button
showing pushed between), `PASS shot NAME` (saving --screenshot with
-NAME added) and `PASS quit`, the script
tools/retail_shell_screenshots.sh runs in retail;
tools/compare_retail.sh --shell compares the two.
--game-script drives a --replay's game as a person would, a line a step:
`FRAME[+N] move X Y`, `FRAME[+N] click X Y`, `FRAME[+N] down X Y`,
`FRAME[+N] up X Y`, `FRAME[+N] shot NAME`, `FRAME[+N] look X Y` (the
camera to world point X, Y) and `FRAME[+N] quit`, each
run N redraws after logic FRAME is drawn (the
redraws go on while a menu pauses the game), for the in-game screens
tools/retail_shell_screenshots.sh shoots with REPLAY and PLAYER_VIEW=1.
In a skirmish it also takes world steps, test fixtures that change the
game (a replay played with them desyncs): `FRAME place LABEL TEMPLATE X Y
[HEIGHT] [enemy]`, `FRAME fire LABEL POWER X Y`, `FRAME move LABEL X Y`,
`FRAME kill LABEL` and `FRAME bases` (the command centers, on stderr).
OXIDE_HOUR_FX_TRACE=1 prints each FX list the client plays.
--campaign plays a single player mission of Campaign.ini (the first,
or the 0-based <mission>) with its map's scripts; a Generals' Challenge
campaign (CHALLENGE_0..) plays as --general <n> (0-based in
ChallengeMode.ini, default the campaign's own general). The score
screen's continue starts the next mission, or retries a lost one.

  oxide-hour-viewer context-test [--map <name>] [--seed <n>]

Headless: plays USA against an easy computer through scripted clicks and
command bar buttons, checking each context command (dock, enter, exit,
evacuate, force attack, repair, get repaired, resume construction,
waypoints, guard, attack move, rally point, capture, garrison, selecting
an enemy and a mixed drag box) and the
bar's disabled states; prints a line per step and exits 1 on a failure.

  oxide-hour-viewer asset-sweep [OUT]

Headless: for every object template of the profile, every condition and
transition state of its draw modules, lists what does not resolve: models,
HLod sub-objects, material passes, textures, animations, public bones,
ParticleSysBone bones and HideSubObject/ShowSubObject names; and every
particle system and FX list an INI file names that none defines. It also
decodes every texture and terrain texture and every audio event's files,
checks particle, mapped image, road and map references (each map's
objects and terrain), and lists the W3D chunks and texture mappers the
port's drawing drops. Each
line is kind, class (retail: retail fails alike; case: retail fails, the
port's case-blind particle lookup does not; port: a port bug), where,
owner and name, tab separated, to OUT or standard output; counts by kind
and class go to standard error.

  oxide-hour-viewer build-sweep

Headless: lists, for every playable faction of the profile, what its build
menus would show that does not resolve: object, button and upgrade names
and descriptions with no string, cameos and button images with no image,
and the built objects' models and textures.

  oxide-hour-viewer draw-check <replay.rep> [--player <slot>] [--until <frame>]

Headless: plays the replay as the player of --player's slot (default the
recording's local one) and checks each frame what the client draws, picks
and puts on the radar against the logic: no enemy shown in the fog or
shroud (ghosts of seen structures aside) or while stealthed, nothing
deleted drawn, the dying in their death states. Prints each object's
first violation of each rule (frame, object, template, rule) and a
summary, and exits 1 on any violation.

  oxide-hour-viewer ui-dump <replay.rep> --out <file> [--player <slot>] [--every <n>]

Headless: plays the replay as the player of --player's slot (default the
recording's local one) as a live client sees it, and writes the interface
state every n frames (default 30): selection, command bar, money, radar,
shroud, superweapon timers, player lists and the draw checks' violations.
`play` writes the same with OXIDE_HOUR_UI_DUMP=<file>
(OXIDE_HOUR_UI_DUMP_EVERY=<n>); tools/lan_ui_compare.sh compares a LAN
game's clients with each other and with this.";

struct Args {
    replay: PathBuf,
    out: Option<PathBuf>,
    ppm_dir: Option<PathBuf>,
    from: u32,
    until: Option<u32>,
    every: u32,
    speed: f32,
    scale: f32,
}

/// The command line.
enum Mode {
    Replay(Args),
    Watch(watch::WatchArgs),
    Watch3d(watch3d::Watch3dArgs),
    Play(Box<play::PlayArgs>),
    ListMaps,
    AudioRender(audio::render::AudioRenderArgs),
    ContextTest(context_test::ContextTestArgs),
    DrawCheck(PathBuf, Option<usize>, Option<u32>),
    UiDump(PathBuf, Option<usize>, PathBuf, u32),
    BuildSweep,
    AssetSweep(Option<PathBuf>),
}

fn parse_context_test(args: &[String]) -> Result<context_test::ContextTestArgs, String> {
    let mut parsed = context_test::ContextTestArgs { map: None, seed: 0 };
    let mut i = 1;
    while i < args.len() {
        let value = args.get(i + 1).ok_or(USAGE)?;
        match args[i].as_str() {
            "--map" => parsed.map = Some(value.clone()),
            "--seed" => parsed.seed = number(args, i)? as u32,
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    Ok(parsed)
}

fn parse_args() -> Result<Mode, String> {
    let (args, flagged) = profile_args::strip(std::env::args().skip(1).collect())?;
    // `-win`/`--windowed`/`--fullscreen`, before or after the mode.
    let mut args = display_mode::strip(args);
    // No command, as when the program is started from a file manager or
    // Explorer: the game, from its setup screen.
    if args.is_empty() {
        args.push("play".to_owned());
    }
    install_discovery::apply_at_startup();
    // The remembered mod choice is for the interactive game, never for
    // replay checks.
    if args.first().is_some_and(|a| a == "play") {
        mod_choice::apply_at_startup(flagged);
        install_discovery::warn_on_wrong_version();
    }
    match args.first().map(String::as_str) {
        Some("replay") if args.len() >= 2 => parse_replay(&args).map(Mode::Replay),
        Some("watch") if args.len() >= 2 => parse_watch(&args).map(Mode::Watch),
        Some("watch3d") if args.len() >= 2 => parse_watch3d(&args).map(Mode::Watch3d),
        Some("play") if args.get(1).is_some_and(|a| a == "--list-maps") => Ok(Mode::ListMaps),
        Some("play") => parse_play(&args).map(|a| Mode::Play(Box::new(a))),
        Some("audio-render") if args.len() >= 2 => parse_audio_render(&args).map(Mode::AudioRender),
        Some("context-test") => parse_context_test(&args).map(Mode::ContextTest),
        Some("build-sweep") if args.len() == 1 => Ok(Mode::BuildSweep),
        Some("asset-sweep") if args.len() <= 2 => {
            Ok(Mode::AssetSweep(args.get(1).map(PathBuf::from)))
        }
        Some("draw-check") if args.len() >= 2 => parse_draw_check(&args)
            .map(|(replay, player, until)| Mode::DrawCheck(replay, player, until)),
        Some("ui-dump") if args.len() >= 2 => parse_ui_dump(&args)
            .map(|(replay, player, out, every)| Mode::UiDump(replay, player, out, every)),
        _ => Err(USAGE.into()),
    }
}

fn parse_play(args: &[String]) -> Result<play::PlayArgs, String> {
    let mut parsed = play::PlayArgs {
        map: None,
        faction: "FactionAmerica".into(),
        ai_faction: "FactionAmerica".into(),
        opponents: 1,
        difficulty: 2,
        seed: 0,
        speed: 1.0,
        autotest: None,
        screenshot: None,
        game_test: None,
        debug_kill_enemy: None,
        audio: true,
        audio_wav: None,
        music: true,
        generals_shot: None,
        setup: args.len() == 1,
        shell_script: Vec::new(),
        game_script: Vec::new(),
        record: None,
        record_frames: Vec::new(),
        game_setup: oxide_hour_tools::headless::GameSetup::default(),
        skirmish: None,
        campaign: None,
        fps: 30,
        lan: None,
        resume: None,
        replay: None,
        replay_selects: false,
        setup_flags: false,
        replay_observer: false,
        observe_player: false,
        shot_after: None,
        size: None,
        no_interpolate: false,
    };
    let mut campaign: Option<(String, usize)> = None;
    let mut general = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--setup" {
            parsed.setup = true;
            i += 1;
            continue;
        }
        if args[i] == "--no-audio" {
            parsed.audio = false;
            i += 1;
            continue;
        }
        // The LAN lobby's name and address; they open the shell.
        if let Some(taken) = setup::lan_shell::parse_arg(args, i)? {
            parsed.setup = true;
            i += taken;
            continue;
        }
        if args[i] == "--no-music" {
            parsed.music = false;
            i += 1;
            continue;
        }
        if args[i] == "--no-interpolate" {
            parsed.no_interpolate = true;
            i += 1;
            continue;
        }
        if args[i] == "--replay-selects" {
            parsed.replay_selects = true;
            i += 1;
            continue;
        }
        if args[i] == "--replay-observer" {
            parsed.replay_observer = true;
            i += 1;
            continue;
        }
        if args[i] == "--observe-player" {
            parsed.observe_player = true;
            i += 1;
            continue;
        }
        let value = args.get(i + 1).ok_or(USAGE)?;
        parsed.setup_flags |= matches!(
            args[i].as_str(),
            "--map" | "--faction" | "--ai-faction" | "--opponents" | "--difficulty"
        );
        match args[i].as_str() {
            "--map" => parsed.map = Some(value.clone()),
            "--faction" => parsed.faction = value.clone(),
            "--ai-faction" => parsed.ai_faction = value.clone(),
            "--opponents" => parsed.opponents = (number(args, i)? as usize).clamp(1, 7),
            "--difficulty" => {
                parsed.difficulty = match value.as_str() {
                    "easy" => 0,
                    "normal" => 1,
                    "hard" => 2,
                    _ => return Err("--difficulty is easy, normal or hard".into()),
                }
            }
            "--seed" => parsed.seed = number(args, i)? as u32,
            "--speed" => parsed.speed = watch::clamp_speed(number(args, i)? as f32),
            "--autotest" => parsed.autotest = Some((number(args, i)? as u32).max(1)),
            "--game-test" => parsed.game_test = Some((number(args, i)? as u32).max(1)),
            "--screenshot" => parsed.screenshot = Some(PathBuf::from(value)),
            "--debug-kill-enemy" => parsed.debug_kill_enemy = Some(number(args, i)? as u32),
            "--audio-wav" => parsed.audio_wav = Some(PathBuf::from(value)),
            "--generals-shot" => parsed.generals_shot = Some(number(args, i)? as u32),
            "--record" => parsed.record = Some(PathBuf::from(value)),
            "--record-frames" => parsed.record_frames = frame_ranges(value)?,
            "--campaign" => {
                let (name, mission) = match value.split_once(':') {
                    Some((name, mission)) => (
                        name,
                        mission
                            .parse()
                            .map_err(|_| "--campaign <name>:<mission number>")?,
                    ),
                    None => (value.as_str(), 0),
                };
                campaign = Some((name.to_owned(), mission));
            }
            "--general" => general = Some(number(args, i)? as usize),
            "--replay" => {
                parsed.replay = Some(PathBuf::from(value));
                parsed.setup = false;
            }
            "--screenshot-after" => parsed.shot_after = Some(number(args, i)? as u32),
            "--size" => parsed.size = Some(window_size(value)?),
            "--shell-script" => {
                let text = std::fs::read_to_string(value)
                    .map_err(|e| format!("--shell-script {value}: {e}"))?;
                parsed.shell_script = play::parse_shell_script(&text)?;
            }
            "--game-script" => {
                let text = std::fs::read_to_string(value)
                    .map_err(|e| format!("--game-script {value}: {e}"))?;
                parsed.game_script = play::parse_game_script(&text)?;
            }
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    if let Some((name, mission)) = campaign {
        parsed.campaign = Some(oxide_hour_tools::headless::CampaignGame {
            campaign: name.into_bytes(),
            mission,
            difficulty: parsed.difficulty,
            rank_points: 0,
            general,
        });
        parsed.setup = false;
    }
    if parsed.speed <= 0.0 {
        return Err("--speed must be positive".into());
    }
    if !parsed.record_frames.is_empty() && parsed.record.is_none() {
        return Err("--record-frames needs --record".into());
    }
    if parsed.shot_after.is_some() && parsed.screenshot.is_none() {
        return Err("--screenshot-after needs --screenshot".into());
    }
    if parsed.autotest.is_some() && parsed.debug_kill_enemy.is_some() {
        return Err("--autotest and --debug-kill-enemy are separate checks".into());
    }
    // The script walks the shell, or with `--replay` the score screen the
    // recording ends on.
    if !parsed.shell_script.is_empty() && parsed.replay.is_none() {
        parsed.setup = true;
    }
    Ok(parsed)
}

/// `--size WxH`: a window size in pixels.
fn window_size(value: &str) -> Result<[u32; 2], String> {
    let wh: Vec<u32> = value
        .split('x')
        .map(str::parse::<u32>)
        .collect::<Result<_, _>>()
        .map_err(|e| format!("--size: {e}"))?;
    let [w, h] = wh[..] else {
        return Err("--size takes WxH".into());
    };
    Ok([w, h])
}

/// `a-b,c-d`: inclusive ranges of logic frames.
fn frame_ranges(text: &str) -> Result<Vec<(u32, u32)>, String> {
    text.split(',')
        .map(|range| {
            let (a, b) = range
                .split_once('-')
                .ok_or_else(|| format!("{range}: a frame range is <first>-<last>"))?;
            let parse = |n: &str| n.trim().parse::<u32>().map_err(|e| format!("{range}: {e}"));
            let (a, b) = (parse(a)?, parse(b)?);
            if a > b {
                return Err(format!("{range}: the first frame is after the last"));
            }
            Ok((a, b))
        })
        .collect()
}

/// Stock 1v1 maps `play --list-maps` marks.
const RECOMMENDED_1V1: &[&str] = &[
    "Tournament Desert",
    "Tournament Island",
    "Twilight Flame",
    "BarrenBadlands",
    "Golden Oasis",
];

/// `play --list-maps`: every stock map, the recommended 1v1 maps marked.
fn list_maps() -> io::Result<()> {
    let paths = InstallPaths::from_env()?;
    let maps = oxide_hour_tools::headless::stock_maps(&paths)?;
    let mut out = io::stdout().lock();
    for name in &maps {
        let lower = name.to_ascii_lowercase();
        let recommended = RECOMMENDED_1V1
            .iter()
            .any(|r| lower.contains(&r.to_ascii_lowercase()));
        writeln!(out, "{} {name}", if recommended { "*" } else { " " })?;
    }
    writeln!(
        out,
        "{} maps; * marks a recommended 1v1 map. Pass any part of a name to --map.",
        maps.len()
    )?;
    Ok(())
}

fn number(args: &[String], i: usize) -> Result<f64, String> {
    let value = args.get(i + 1).ok_or(USAGE)?;
    value
        .parse::<f64>()
        .map_err(|e| format!("{}: {e}", args[i]))
}

fn parse_watch(args: &[String]) -> Result<watch::WatchArgs, String> {
    let mut parsed = watch::WatchArgs {
        replay: PathBuf::from(&args[1]),
        from: 0,
        scale: 4.0,
        speed: 1.0,
        screenshot_after: None,
        screenshot: None,
    };
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => parsed.from = number(args, i)? as u32,
            "--scale" => parsed.scale = number(args, i)? as f32,
            "--speed" => parsed.speed = number(args, i)? as f32,
            "--screenshot-after" => parsed.screenshot_after = Some(number(args, i)? as u32),
            "--screenshot" => {
                parsed.screenshot = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?));
            }
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    if parsed.speed <= 0.0 || parsed.scale <= 0.0 {
        return Err("--speed and --scale must be positive".into());
    }
    if parsed.screenshot.is_some() != parsed.screenshot_after.is_some() {
        return Err("--screenshot and --screenshot-after go together".into());
    }
    parsed.speed = watch::clamp_speed(parsed.speed);
    Ok(parsed)
}

fn parse_watch3d(args: &[String]) -> Result<watch3d::Watch3dArgs, String> {
    // `--height` is the camera's starting height; the rest is watch's.
    let mut rest = Vec::with_capacity(args.len());
    let mut height = None;
    let (mut at, mut record, mut until, mut player) = (None, None, None, None);
    let mut pivot = None;
    let (mut audio, mut audio_wav) = (false, None);
    let (mut retail_view, mut size) = (false, None);
    let mut oracle_clock = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--height" => height = Some(number(args, i)? as f32),
            "--retail-view" => {
                retail_view = true;
                i += 1;
                continue;
            }
            "--oracle-clock" => {
                oracle_clock = true;
                i += 1;
                continue;
            }
            "--size" => size = Some(window_size(args.get(i + 1).ok_or(USAGE)?)?),
            "--audio" | "--music" => {
                audio = true;
                if args[i] == "--music" {
                    audio::request_music();
                }
                i += 1;
                continue;
            }
            "--audio-wav" => audio_wav = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?)),
            "--player" => player = Some(number(args, i)? as usize),
            "--until" => until = Some(number(args, i)? as u32),
            "--record" => record = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?)),
            "--at" => {
                let value = args.get(i + 1).ok_or(USAGE)?;
                let xy: Vec<f32> = value
                    .split(',')
                    .map(str::parse::<f32>)
                    .collect::<Result<_, _>>()
                    .map_err(|e| format!("--at: {e}"))?;
                match xy[..] {
                    [x, y] => at = Some([x, y]),
                    [x, y, z] => {
                        at = Some([x, y]);
                        pivot = Some(z);
                    }
                    _ => return Err("--at takes X,Y or X,Y,Z".into()),
                }
            }
            _ => {
                rest.push(args[i].clone());
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    let w = parse_watch(&rest)?;
    if record.is_some() && until.is_none() {
        return Err("--record needs --until".into());
    }
    Ok(watch3d::Watch3dArgs {
        replay: w.replay,
        from: w.from,
        speed: w.speed,
        height: height.filter(|h| *h > 0.0),
        screenshot_after: w.screenshot_after,
        screenshot: w.screenshot,
        at,
        pivot,
        record,
        until,
        player,
        audio: audio || audio_wav.is_some(),
        audio_wav,
        retail_view,
        size,
        oracle_clock,
    })
}

fn parse_audio_render(args: &[String]) -> Result<audio::render::AudioRenderArgs, String> {
    let mut parsed = audio::render::AudioRenderArgs {
        replay: PathBuf::from(&args[1]),
        from: 0,
        until: u32::MAX,
        at: None,
        out: PathBuf::from("target/viewer/audio.wav"),
        live: false,
        music: false,
        headless: false,
    };
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => parsed.from = number(args, i)? as u32,
            "--until" => parsed.until = number(args, i)? as u32,
            "--out" => parsed.out = PathBuf::from(args.get(i + 1).ok_or(USAGE)?),
            "--at" => {
                let value = args.get(i + 1).ok_or(USAGE)?;
                let xy: Vec<f32> = value
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .map_err(|e| format!("--at: {e}"))?;
                let [x, y] = xy[..] else {
                    return Err("--at takes <x>,<y>".into());
                };
                parsed.at = Some([x, y]);
            }
            "--live" | "--music" | "--headless" => {
                match args[i].as_str() {
                    "--live" => parsed.live = true,
                    "--music" => parsed.music = true,
                    _ => parsed.headless = true,
                }
                i += 1;
                continue;
            }
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    if parsed.until == u32::MAX || parsed.until < parsed.from {
        return Err("audio-render needs --until at or after --from".into());
    }
    Ok(parsed)
}

/// `draw-check <replay> [--player <slot>] [--until <frame>]`.
fn parse_draw_check(args: &[String]) -> Result<(PathBuf, Option<usize>, Option<u32>), String> {
    let (mut player, mut until) = (None, None);
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--player" => player = Some(number(args, i)? as usize),
            "--until" => until = Some(number(args, i)? as u32),
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    Ok((PathBuf::from(&args[1]), player, until))
}

/// `ui-dump <replay> --out <file> [--player <slot>] [--every <n>]`.
fn parse_ui_dump(args: &[String]) -> Result<(PathBuf, Option<usize>, PathBuf, u32), String> {
    let (mut player, mut out, mut every) = (None, None, 30);
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--player" => player = Some(number(args, i)? as usize),
            "--every" => every = (number(args, i)? as u32).max(1),
            "--out" => out = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?)),
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    let out = out.ok_or("ui-dump needs --out")?;
    Ok((PathBuf::from(&args[1]), player, out, every))
}

/// Runs the draw checks; any violation is an error.
fn draw_check(replay: &Path, player: Option<usize>, until: Option<u32>) -> io::Result<()> {
    let (violations, summary) = play::draw_checks::run(replay, player, until)?;
    println!("{summary}");
    if violations > 0 {
        return Err(io::Error::other(format!(
            "{violations} draw-check violations"
        )));
    }
    Ok(())
}

fn parse_replay(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        replay: PathBuf::from(&args[1]),
        out: None,
        ppm_dir: None,
        from: 0,
        until: None,
        every: 2,
        speed: 1.0,
        scale: 3.0,
    };
    let mut i = 2;
    while i < args.len() {
        let value = args.get(i + 1).ok_or(USAGE)?;
        match args[i].as_str() {
            "--out" => parsed.out = Some(PathBuf::from(value)),
            "--ppm-dir" => parsed.ppm_dir = Some(PathBuf::from(value)),
            "--from" => parsed.from = number(args, i)? as u32,
            "--until" => parsed.until = Some(number(args, i)? as u32),
            "--every" => parsed.every = (number(args, i)? as u32).max(1),
            "--speed" => parsed.speed = number(args, i)? as f32,
            "--scale" => parsed.scale = number(args, i)? as f32,
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    if parsed.out.is_none() && parsed.ppm_dir.is_none() {
        return Err("give --out <video.mp4> or --ppm-dir <dir>".into());
    }
    if parsed.speed <= 0.0 || parsed.scale <= 0.0 {
        return Err("--speed and --scale must be positive".into());
    }
    Ok(parsed)
}

/// Where the drawn frames go.
enum Sink {
    Ffmpeg(Child),
    Ppm(PathBuf, u32),
}

impl Sink {
    fn open(args: &Args, width: usize, height: usize) -> io::Result<Self> {
        if let Some(dir) = &args.ppm_dir {
            std::fs::create_dir_all(dir)?;
            return Ok(Sink::Ppm(dir.clone(), 0));
        }
        let out = args.out.as_ref().expect("an output");
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let fps = 30.0 / args.every as f32 * args.speed;
        let child = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
            ])
            .args(["-s", &format!("{width}x{height}")])
            .args(["-r", &format!("{fps}")])
            .args([
                "-i", "-", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20",
            ])
            .arg(out)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("starting ffmpeg: {e}")))?;
        Ok(Sink::Ffmpeg(child))
    }

    fn write(&mut self, image: &Image, frame: u32) -> io::Result<()> {
        match self {
            Sink::Ffmpeg(child) => child
                .stdin
                .as_mut()
                .expect("ffmpeg's stdin")
                .write_all(&image.pixels),
            Sink::Ppm(dir, count) => {
                *count += 1;
                std::fs::write(dir.join(format!("frame_{frame:06}.ppm")), image.to_ppm())
            }
        }
    }

    fn finish(self) -> io::Result<()> {
        if let Sink::Ffmpeg(mut child) = self {
            drop(child.stdin.take());
            let status = child.wait()?;
            if !status.success() {
                return Err(io::Error::other(format!("ffmpeg failed: {status}")));
            }
        }
        Ok(())
    }
}

fn run(args: &Args) -> io::Result<()> {
    let paths = InstallPaths::from_env()?;
    let user_data_root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let options = ReplayOptions {
        frames: args.until.map(|until| until.saturating_add(1)),
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut canvas: Option<Canvas> = None;
    let mut sink: Option<Sink> = None;
    let mut drawn = 0u32;
    let total = args.until.unwrap_or(0);
    let summary = run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, map| {
        // The state after logic frame `frame` (the counter has moved on).
        let frame = ctx.frame.saturating_sub(1);
        if frame < args.from || !(frame - args.from).is_multiple_of(args.every) {
            return Ok(true);
        }
        let canvas = canvas.get_or_insert_with(|| Canvas::new(map, ctx, args.scale));
        if sink.is_none() {
            sink = Some(Sink::open(args, canvas.view.width(), canvas.view.height())?);
        }
        let progress = if total > 0 {
            frame as f32 / total as f32
        } else {
            0.0
        };
        let image = canvas.draw(list, ctx, frame, progress);
        sink.as_mut().expect("a sink").write(&image, frame)?;
        drawn += 1;
        Ok(true)
    })?;
    if let Some(sink) = sink {
        sink.finish()?;
    }
    eprintln!(
        "map {}; {} frames run, {} drawn{}",
        summary.map_name,
        summary.frames_run,
        drawn,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(frame, e)| format!(
                "; stopped at {frame}: {e}"
            ))
    );
    Ok(())
}

fn main() -> std::process::ExitCode {
    crash::install(VERSION);
    let first = std::env::args().nth(1);
    if first
        .as_deref()
        .is_some_and(|a| a == "--version" || a == "-V")
    {
        println!("oxide-hour {VERSION}");
        return std::process::ExitCode::SUCCESS;
    }
    if first
        .as_deref()
        .is_some_and(|a| matches!(a, "--help" | "-h" | "help"))
    {
        println!("{USAGE}");
        return std::process::ExitCode::SUCCESS;
    }
    // The first start after the rename copies the Oxide Hour settings,
    // saves and replays to the Oxide Hour folder.
    if let Some(line) = oxide_hour_tools::user_data::migrate_from_iron_dunes() {
        eprintln!("{line}");
    }
    // A panic on this thread has written its report already (the hook);
    // the console is then kept open as for any failure.
    let code = std::panic::catch_unwind(run_main).unwrap_or(Err(101));
    match code {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(code) => {
            crash::pause_if_own_console();
            std::process::ExitCode::from(code)
        }
    }
}

/// The program's run: `Err` holds the exit status of a failure.
fn run_main() -> Result<(), u8> {
    // A check of the crash report, for testers and the release checks.
    if oxide_hour_core::env::var_os("OXIDE_HOUR_TEST_CRASH").is_some_and(|v| v == "1") {
        panic!("OXIDE_HOUR_TEST_CRASH=1: a deliberate crash to check the crash report");
    }
    let result = match parse_args() {
        Ok(Mode::Replay(args)) => run(&args),
        Ok(Mode::Watch(args)) => watch::watch(args),
        Ok(Mode::Watch3d(args)) => watch3d::watch3d(args),
        Ok(Mode::Play(args)) => play::play(*args),
        Ok(Mode::ListMaps) => list_maps(),
        Ok(Mode::AudioRender(args)) => audio::render::audio_render(args),
        Ok(Mode::ContextTest(args)) => context_test::context_test(args),
        Ok(Mode::DrawCheck(replay, player, until)) => draw_check(&replay, player, until),
        Ok(Mode::UiDump(replay, player, out, every)) => {
            play::ui_dump_run(&replay, player, &out, every).map(|line| println!("{line}"))
        }
        Ok(Mode::BuildSweep) => build_sweep::run().map(|report| print!("{report}")),
        Ok(Mode::AssetSweep(out)) => asset_sweep::run(out.as_deref()),
        Err(message) => {
            eprintln!("{message}");
            return Err(2);
        }
    };
    result.map_err(|error| {
        eprintln!("error: {error}");
        1
    })
}
