//! `play`: a live 1v1 skirmish in the 3D window, the human as player 1
//! against one computer player. The logic runs on a worker thread through
//! `headless::run_skirmish` at 30 frames a second. The window only reads
//! the logic's state and sends the same `GameMessage`s a replay records:
//! they go into the next frame's command list and are dispatched by
//! `processCommandList`, as network commands are.
//!
//! Mouse and keys follow `CommandXlat`/`SelectionXlat` for the basic
//! cases: a left click selects one of your units or buildings
//! (`MSG_CREATE_SELECTED_GROUP`, shift adds), a drag box-selects your units,
//! a click on nothing deselects (`MSG_DESTROY_SELECTED_GROUP`). The keys
//! are `CommandMap.ini`'s, on the way down (`MetaEventTranslator`): S
//! stops (`MSG_DO_STOP`), E selects matching units
//! (`selectUnitsMatchingCurrentSelection`), X all units
//! (`MSG_META_SELECT_ALL`), H looks at the command center, ctrl+H selects
//! the hero, ctrl+arrows the next or previous unit or worker, F1..F8 and
//! ctrl+F1..F8 view and save camera bookmarks, Alt and a digit views a
//! team, Space looks at the last radar event, and the keypad turns, zooms
//! and resets the camera; Pause or P pauses. A key up with
//! no modifiers presses the bar button its `&` letter marks
//! (`HotKeyTranslator`), as A for the attack move button (then a left
//! click, `MSG_DO_ATTACKMOVETO`); a hovered button shows its tooltip.
//! A right click is the context command
//! (`context.rs`, `evaluateContextCommand`): move, attack, enter, dock,
//! repair, get repaired, resume construction, capture, hack or a rally
//! point, as the selection can; ctrl forces an attack and Alt adds
//! waypoints (`CommandMap.ini`'s `BEGIN_WAYPOINTS`). A bar button that
//! needs a target waits for a left click on one.
//!
//! The command bar (`controlbar.rs`) shows the selected object's buttons:
//! a dozer's structures enter placement (`placement.rs`) and a factory's
//! units and upgrades are queued (`MSG_QUEUE_UNIT_CREATE`,
//! `MSG_QUEUE_UPGRADE`); a right click on a queued item cancels it, and a
//! right click on the ground with a factory selected sets its rally point.
//!
//! The radar (`radar.rs`) sits at the bottom left: a left click there moves
//! the camera, a right click orders the selection there. Ctrl and a digit
//! make a team of the selection (`MSG_CREATE_TEAMn`), the digit selects it
//! (`MSG_SELECT_TEAMn`) and shift and the digit adds it (`MSG_ADD_TEAMn`);
//! a double click selects every unit of that type on screen and ctrl+A
//! all of the human's units. Once `VictoryConditions` decides the game the
//! logic stops and `endgame.rs` shows the outcome.
//!
//! # How the pieces fit
//!
//! Two threads share one [`Shared`]: the logic thread
//! ([`logic_thread::run_logic`]) owns the game and the window thread owns
//! [`App`], the `winit` application.
//!
//! - Each logic frame the logic thread applies the window's orders and
//!   clicks, steps the game and builds a [`snapshot::Snapshot`] of what
//!   to draw, which [`snapshot::publish`] leaves in `Shared::status` before
//!   waking the window.
//! - The window ([`events`]) takes the newest snapshot on each wake-up and
//!   redraws ([`draw`]): the world through the renderer, then the HUD
//!   ([`overlays`]). Mouse and keys ([`controls`], [`selection`],
//!   [`camera`]) become `GameMessage`s in `Shared::orders` for the next
//!   logic frame, exactly as a replay records them.
//! - [`screens`] moves between the shell, the menus, a game and the score
//!   screen; [`scripts`] drives all of it headlessly for tests and
//!   screenshots; [`launch::play`] starts both threads.
//!
//! Smaller pieces: [`map`] (the map data built once a game), [`tips`]
//! (object tooltips), [`players`] (names, score and diplomacy rows),
//! [`tooltips`] (command bar tooltips) and [`rally_line`] (a building's
//! rally line). Test and audit helpers: [`game`] (`--game-test`'s
//! scripted skirmish), [`world_steps`] (a game script's test fixtures),
//! [`draw_checks`] (render-vs-logic checks), [`ui_dump`] (the interface
//! as text for comparing LAN clients) and the `*_check` test modules.

use crate::anim2d;
use crate::context::{self, Click, Hint, Pending, MSG_DO_ATTACKMOVETO};
use crate::controlbar::{self, Action, Bar, Hit, ImageLoader, Layout};
use crate::cursor;
use crate::diplomacy;
use crate::endgame::{self, Outcome};
use crate::generals;
use crate::hud::{Hud, HudFrame, HudOverlay, HudTexture};
use crate::icons;
use crate::input::{self, DoubleClick};
use crate::models::{Model, ModelInstance, ModelLibrary, Rows, TextureData};
use crate::mouse_tip;
use crate::observer;
use crate::picking::{box_select, ray_box, ray_sphere, HeightGrid, Ray, Vec3, View};
use crate::placement::{self, Answer, Placement, Query};
use crate::play_audio::{PlayAudio, ShellAudio, VoiceQueue};
use crate::power;
use crate::radar::{self, Blip, RadarShroud};
use crate::render3d::{look_at, mul, perspective, BoxInstance, ObjectLights, Renderer};
use crate::responses::{Voice, VoiceEcho, VoicePlayer};
use crate::score;
use crate::script_ui;
use crate::select_rules::{self, Relation};
use crate::terrain3d::{build_mesh, Atlas, Mesh, Tiles};
use crate::watch3d::{
    play_camera_defaults, play_lights, play_standing_water, play_water, PlayDrawn, PlayScene,
};
use iron_dunes_data::game_text::GameText;
use iron_dunes_data::thing::{GEOMETRY_BOX, GEOMETRY_NAMES, KIND_OF_NAMES, WEAPON_SET_NAMES};
use iron_dunes_data::weapon::WEAPON_BONUS_NAMES;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::command_list::{GameMessage, MSG_DO_STOP};
use iron_dunes_logic::dispatch::economy::{
    MSG_CANCEL_UNIT_CREATE, MSG_CANCEL_UPGRADE, MSG_DOZER_CANCEL_CONSTRUCT, MSG_DOZER_CONSTRUCT,
    MSG_QUEUE_UNIT_CREATE, MSG_QUEUE_UPGRADE, MSG_SELF_DESTRUCT, MSG_SELL,
};
use iron_dunes_logic::dispatch::selection::{
    MSG_CREATE_SELECTED_GROUP, MSG_CREATE_SELECTED_GROUP_NO_SOUND, MSG_DESTROY_SELECTED_GROUP,
    MSG_REMOVE_FROM_SELECTED_GROUP,
};
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_logic::object::{
    NewObjectContext, Object, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_logic::player::Relationship;
use iron_dunes_logic::script_engine::ViewHook;
use iron_dunes_logic::weapon::WeaponStatus;
use iron_dunes_tools::headless::{
    run_campaign_game, run_skirmish_game, run_skirmish_with, CampaignGame, GameSetup, InstallPaths,
    LiveFrame, ScenarioOptions, Seat, SkirmishGame, SkirmishOptions,
};
use iron_dunes_viewer::{Image, MAP_XY_FACTOR};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::CustomCursor;
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

mod camera;
mod controls;
mod draw;
pub(crate) mod draw_checks;
mod events;
mod game;
mod launch;
mod logic_thread;
mod map;
mod overlays;
mod players;
mod rally_line;
mod screens;
mod scripts;
mod selection;
mod snapshot;
mod tips;
mod tooltips;
mod ui_dump;
mod world_steps;

#[cfg(test)]
mod jet_condition_check;
#[cfg(test)]
mod observer_check;
#[cfg(test)]
mod power_plant_check;
#[cfg(test)]
mod render_check;
#[cfg(test)]
mod superweapon_fx_check;

use camera::*;
use controls::*;
use events::*;
use logic_thread::*;
use map::*;
use overlays::*;
use players::*;
use scripts::*;
use selection::*;
use snapshot::*;
use tips::*;

pub use launch::play;
pub(crate) use players::machine_name;
pub use scripts::{parse_game_script, parse_shell_script, GameStep, ShellStep};
pub(crate) use snapshot::{icon_conditions, IconKinds};
pub(crate) use tips::tip_identity;

/// `ui-dump` ([`ui_dump::run`]).
pub(crate) fn ui_dump_run(
    replay: &Path,
    slot: Option<usize>,
    out: &Path,
    every: u32,
) -> io::Result<String> {
    ui_dump::run(replay, slot, out, every)
}

const HFOV_DEGREES: f32 = 50.0;

/// The setup screen's view: nothing in the world is drawn.
const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// `GameData.ini`'s `KeyboardCameraRotateSpeed`.
const KEYBOARD_CAMERA_ROTATE_SPEED: f32 = 0.1;

/// Logic frames run on after the game is decided: `doVictory` and
/// `doDefeat` start the end-game timer at `FRAMES_TO_SHOW_WIN_LOSE_MESSAGE`
/// (`ScriptEngine.cpp:133`), and when it runs out `clearGameData` pushes
/// the score screen.
const END_GRACE: u32 = 120;

pub struct PlayArgs {
    pub map: Option<String>,
    pub faction: String,
    pub ai_faction: String,
    /// The setup's computer players by default, from slot 1 on (for a
    /// scripted busy game).
    pub opponents: usize,
    /// `skirmishDifficulty`: 0 easy, 1 normal, 2 hard.
    pub difficulty: i32,
    pub seed: u32,
    pub speed: f32,
    /// Run the scripted check, waiting this many frames after the move
    /// order.
    pub autotest: Option<u32>,
    /// Play a whole scripted game through the window, up to this many
    /// frames (`play_game.rs`).
    pub game_test: Option<u32>,
    pub screenshot: Option<PathBuf>,
    /// Test only: at this frame the computer player resigns, sending
    /// `MSG_SELF_DESTRUCT(false)` as retail's quit does, through the normal
    /// command list; the window then checks for VICTORY, saves --screenshot
    /// and exits.
    pub debug_kill_enemy: Option<u32>,
    /// Play the game's sounds live (on unless `--no-audio`).
    pub audio: bool,
    /// Record the sounds to a WAV (`--audio-wav`).
    pub audio_wav: Option<PathBuf>,
    /// Play the music playlist (on unless `--no-music`).
    pub music: bool,
    /// `--generals-shot`: open the general's window, click the first rank 1
    /// science that can be bought, save --screenshot at this frame and
    /// quit.
    pub generals_shot: Option<u32>,
    /// Show the setup screen first (`play` alone, or `--setup`); its
    /// choice replaces the map, the sides and the difficulty.
    pub setup: bool,
    /// `--shell-script <file>`: the shell driven by a script's mouse
    /// moves, clicks and screenshots, one step a shell redraw
    /// (tools/retail_shell_screenshots.sh's script, whose passes are
    /// retail's main loop passes).
    pub shell_script: Vec<(u32, ShellStep)>,
    /// `--game-script <file>`: a game (a `--replay`'s) driven as a person
    /// would: each step a logic frame and a count of redraws after it,
    /// so menus that pause the game still get their clicks and pictures
    /// (tools/retail_shell_screenshots.sh's script with PLAYER_VIEW=1
    /// drives retail the same way).
    pub game_script: Vec<GameStep>,
    /// `--record <file.mp4>`: the window's frames piped to ffmpeg, one a
    /// logic frame (the logic waits for each), as `--audio-wav` records
    /// one logic frame of sound per frame.
    pub record: Option<PathBuf>,
    /// `--record-frames a-b,c-d`: the logic frames to record (all when
    /// empty).
    pub record_frames: Vec<(u32, u32)>,
    /// The command line's colours and starting cash (the defaults).
    pub game_setup: GameSetup,
    /// The shell's game, from its `GameInfo`, in place of the command
    /// line's sides.
    pub skirmish: Option<Box<SkirmishGame>>,
    /// A single player mission (`--campaign`, or the shell's campaign and
    /// challenge menus) in place of a skirmish.
    pub campaign: Option<CampaignGame>,
    /// Logic frames a second: the shell's game speed, else 30.
    pub fps: u32,
    /// A LAN game (the shell's lobby start), played over the game network.
    pub lan: Option<Box<iron_dunes_net::lan::api::LanGameStart>>,
    /// A loaded save: its logic blocks load into the game at its first
    /// frame (an older save's journal runs to the saved frame instead),
    /// then the game goes on.
    pub resume: Option<Box<iron_dunes_tools::save_game::SaveGame>>,
    /// `--replay <file.rep>`: the game is the recording's (its `GameInfo`,
    /// started as playback starts it, its commands queued on their
    /// frames), seen as its local player sees a live game, for comparing
    /// the HUD with retail's (`tools/retail_screenshots.sh` with
    /// `PLAYER_VIEW=1`).
    pub replay: Option<PathBuf>,
    /// `--replay-selects`: the local player's recorded selections select
    /// on screen as well, as the clicks that sent them did in the live
    /// game; playback alone changes only the logic's groups
    /// (`GameLogic::selectObject`'s `affectClient` is FALSE).
    pub replay_selects: bool,
    /// Whether --map, --faction, --ai-faction, --difficulty or --opponents
    /// was given: the shell then starts from them, else from retail's
    /// defaults (`Setup::with_retail_defaults`).
    pub setup_flags: bool,
    /// `--replay-observer`: the replay is seen as retail plays one back,
    /// by `ReplayObserver` (`GameLogic::startNewGame`'s `GAME_REPLAY`): the
    /// map revealed, the radar on and the observer's control bar.
    pub replay_observer: bool,
    /// `--observe-player`: the community build's player observer
    /// (`m_enablePlayerObserver`, off in retail): an observer's look-at
    /// player is also the player whose view the game shows.
    pub observe_player: bool,
    /// `--screenshot-after <frame>`: save --screenshot once the frame is
    /// drawn (the logic waits for it), then quit.
    pub shot_after: Option<u32>,
    /// `--size WxH`: the window's size in physical pixels.
    pub size: Option<[u32; 2]>,
    /// `--no-interpolate`: draw each logic frame's exact pose until the
    /// next, as retail does, instead of blending between them.
    pub no_interpolate: bool,
}

impl PlayArgs {
    /// Whether `--record` takes logic frame `frame`.
    fn records(&self, frame: u32) -> bool {
        self.record.is_some()
            && (self.record_frames.is_empty()
                || self
                    .record_frames
                    .iter()
                    .any(|&(a, b)| (a..=b).contains(&frame)))
    }
}

struct Control {
    paused: bool,
    quit: bool,
    /// The score screen was left for the shell: the finished game ends.
    leave: bool,
    /// The quit menu's exit (`exitQuitMenu`): the game ends on its score
    /// screen.
    exit: bool,
    /// The quit menu's restart (`restartMissionMenu`): the game ends and
    /// the same one starts again.
    restart: bool,
    speed: f32,
}

#[derive(Default)]
struct Status {
    map: Option<PlayMap>,
    latest: Option<Snapshot>,
    new_models: Vec<(u32, Model)>,
    new_textures: Vec<(u32, TextureData)>,
    new_hud_textures: Vec<(u32, HudTexture)>,
    finished: Option<String>,
    /// The logic has run its `END_GRACE` frames after the result and
    /// stopped. The window may have skipped frames, so it waits for this
    /// rather than counting them.
    grace_done: bool,
    /// The last logic frame the window recorded (`--record`).
    recorded: Option<u32>,
    /// The start's `LoadScreen::init` and `updateLoadProgress` calls in
    /// retail's order, for the load screen, taken by the window.
    load: LoadQueue,
}

struct Shared {
    control: Mutex<Control>,
    status: Mutex<Status>,
    /// Messages for the next frame's command list, oldest first.
    orders: Mutex<Vec<GameMessage>>,
    /// Not in retail: whether this game offers the secret unit's summon
    /// (`iron_dunes_tools::kaiju::kaiju_armed`), set as the game starts.
    kaiju_armed: Mutex<bool>,
    /// The local player's academy records the client makes
    /// (`recordDragSelection`), for the logic thread to add to its stats.
    academy_client: Mutex<AcademyClient>,
    /// The human's player index, once the game is set up.
    human: Mutex<Option<usize>>,
    /// The player observer's player: the one whose view the snapshot
    /// shows in place of the local player's.
    observed: Mutex<Option<usize>>,
    /// The placement site to test.
    placement: Mutex<Option<Query>>,
    /// Unit responses for the logic thread's audio.
    voices: VoiceQueue,
    /// World clicks for the logic thread to evaluate, oldest first.
    clicks: Mutex<Vec<Click>>,
    /// The cursor over the world, for the hint.
    hover: Mutex<Option<Click>>,
    /// `InGameUI::m_mousedOverDrawableID`, for its tooltip.
    mouseover: Mutex<Option<ObjectId>>,
    /// The command waiting for a target and the world point its radius
    /// cursor follows (`InGameUI::handleRadiusCursor`).
    radius_aim: Mutex<Option<(Pending, [f32; 2])>>,
    /// The setup screen's choice, which the logic thread waits for.
    setup: Mutex<Option<crate::setup::Choice>>,
    /// The game playing as `TheSkirmishGameInfo` is once it started: its
    /// random sides, colours and start spots resolved, for a restart.
    restart_game: Mutex<Option<SkirmishGame>>,
    /// The single player mission playing.
    campaign: Mutex<Option<CampaignGame>>,
    /// The score screen's `ButtonContinue`: the mission
    /// `startNextCampaignGame` starts once this game has ended.
    next_campaign: Mutex<Option<CampaignGame>>,
    /// The window's camera, with the last scripted pose it took.
    view_pose: Mutex<Option<(u64, script_ui::ViewPose)>>,
    /// The tactical view's axis-aligned region as the window last drew
    /// it (`W3DView::getAxisAlignedViewRegion`), for the client effects
    /// only: which drawables are drawn and so make their state particle
    /// systems. The logic never reads it.
    view_region: Mutex<Option<[f32; 4]>>,
    /// The shell's sounds, for the logic thread's shell audio.
    shell_sounds: Mutex<Vec<crate::setup::ShellSound>>,
    /// While the game can be saved, the save menu's default description.
    save_description: Mutex<Option<String>>,
    /// The game is a replay or a LAN game (`isInReplayGame()`,
    /// `isInMultiplayerGame()`): its quit menu is `QuitNoSave.wnd`.
    no_save_quit: Mutex<bool>,
    /// The game plays a replay back (`RECORDERMODETYPE_PLAYBACK`).
    replay_playback: Mutex<bool>,
    /// The save menu's save, for the logic thread to make: the file and
    /// the description.
    save_request: Mutex<Option<(PathBuf, String)>>,
    /// A loaded save's game, for the logic thread to start and resume.
    load_request: Mutex<
        Option<(
            crate::save_play::GameStart,
            Box<iron_dunes_tools::save_game::SaveGame>,
        )>,
    >,
    /// `IRON_DUNES_DEBUG_SAVELOAD`'s CRCs of the frames after the save.
    debug_crcs: Mutex<Vec<(u32, u32)>>,
    /// The replay menu's replay, for the logic thread to play back.
    replay_request: Mutex<Option<PathBuf>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct App {
    /// The quit menu, the options and the message boxes.
    menus: crate::menus::Menus,
    /// The game was quit from the quit menu for its score screen.
    exited: bool,
    /// `IRON_DUNES_DEBUG_MENUS` under `--debug-kill-enemy`: the scripted
    /// walk through the menus, the shell's step then the game's.
    menu_script: Option<(u8, u8)>,
    /// `IRON_DUNES_DEBUG_CAMPAIGN=<campaign>[:<general>]` under the shell
    /// and `--debug-kill-enemy`: the scripted walk from the main menu into
    /// the campaign (or the challenge's general) at `--difficulty`, each
    /// screen saved.
    campaign_walk: Option<(String, i32, usize)>,
    /// The setup screen, until the map is up.
    setup: Option<crate::setup::Setup>,
    /// The shell while a game is up, back once it is left.
    parked_setup: Option<crate::setup::Setup>,
    /// A scripted run's walk through the shell: the screens saved so far
    /// (the main menu, the skirmish setup, the map list), then started.
    setup_shot: u8,
    /// `--shell-script`'s steps still to come, the shell redraws so far
    /// and the picture the next shell redraw saves.
    shell_script: Vec<(u32, ShellStep)>,
    shell_pass: u32,
    /// The shell pass a scripted start was clicked on, and whether this
    /// pass's redraw takes the load screen's next update.
    load_start_pass: Option<u32>,
    load_take: bool,
    /// `--game-script`'s steps still to come, and the redraws since the
    /// next one's frame was reached.
    game_script: Vec<GameStep>,
    game_redraws: u32,
    shell_capture: Option<PathBuf>,
    /// `ScoreScreenShow`'s frame and its clock, while the score screen is
    /// up.
    score_reveal: Option<(i32, Option<(Instant, f32)>)>,
    /// `--debug-kill-enemy` under the shell has come back for a second
    /// game, as a player leaving the score screen does.
    replayed: bool,
    shared: Arc<Shared>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    hud: Option<Arc<Hud>>,
    camera: Option<Camera>,
    /// The map's snow or rain, and the frame's particles with it added.
    snow: Option<crate::snow::Snow>,
    snow_sprites: Vec<crate::particles::Sprite>,
    defaults: [f32; 5],
    grid: HeightGrid,
    latest: Option<Snapshot>,
    cursor: [f32; 2],
    drag: Option<[f32; 2]>,
    shift: bool,
    attack_armed: bool,
    placement: Option<Placement>,
    /// The bar as last drawn.
    layout: Layout,
    /// Each factory's next production id, as this client counts them.
    production_ids: HashMap<ObjectId, u32>,
    held: HashSet<String>,
    last_redraw: Instant,
    /// The draw-rate blend of the posed models between logic frames.
    interp: crate::interpolate::Interpolator,
    /// The placement ghost's bones, after the frame's in the palette.
    ghost_bones: Vec<Rows>,
    /// The last draw uploaded a blended palette.
    blended_last: bool,
    title: Option<String>,
    error: Option<io::Error>,
    autotest: Option<Autotest>,
    /// Why the logic stopped before the game had a result.
    stopped: Option<String>,
    /// The stop report written for [`App::stopped`], if any.
    stop_report: Option<PathBuf>,
    /// `InGameUI`'s message lines, newest first.
    messages: Vec<UiMessage>,
    /// The game's strings (`data\Generals.str`, else `Generals.csf`).
    text: Option<GameText>,
    /// Players whose defeat was told.
    defeat_told: HashSet<usize>,
    /// The cursors' images (`Mouse.ini`, `Data\Cursors`), and the window's
    /// cursors made from them by direction and frame.
    cursor_art: HashMap<String, Vec<cursor::Animated>>,
    /// `Mouse.ini`'s tooltip style and the tooltip's delay and sweep.
    tip_style: mouse_tip::Style,
    tip_timer: mouse_tip::Timer,
    /// Each drawable's `Anim2D` icons.
    icons: anim2d::Icons,
    /// The mouse moved since the last HUD frame (`m_stillTime`).
    mouse_moved_since_draw: bool,
    /// The HUD push button held down (`WIN_STATE_SELECTED`).
    hud_pushed: Option<HudPush>,
    cursors: HashMap<String, Vec<Vec<CustomCursor>>>,
    cursor_shown: Option<(String, usize, usize)>,
    /// The pending target mode's cursors (`CursorName`, `InvalidCursorName`).
    gui_cursors: Option<(String, String)>,
    /// The screen scroll this redraw, for the scroll cursor.
    scrolling: Option<[f32; 2]>,
    /// The scripted whole game (`--game-test`).
    game: Option<game::GameTest>,
    screenshot: Option<PathBuf>,
    /// A screenshot to take at the next redraw.
    capture: Option<PathBuf>,
    ctrl: bool,
    /// Whether the cursor is in the window, for the edge scroll.
    cursor_inside: bool,
    /// A replay played to take a screenshot (`--replay` with
    /// `--screenshot-after`): no one is at the mouse, so the pointer does
    /// not edge-scroll the view. A headless display (gamescope) parks
    /// the pointer at the window's corner, which would scroll the view
    /// off the map at a rate set by the redraws' real time.
    capture_run: bool,
    double_click: DoubleClick,
    /// Not in retail: the clicks toward the secret unit's summon.
    summon_clicks: crate::input::SummonClicks,
    started: Instant,
    /// The playable area in world units, for the radar.
    extent: [f32; 2],
    /// The radar panel as last drawn.
    radar_panel: Option<[f32; 4]>,
    /// `CONTROL_BAR_STAGE_LOW`: the scheme (its `Chrome`, by address)
    /// the bar was put down in. Showing the bar again or another scheme
    /// puts it back up (`ShowControlBar` and `ControlBarScheme::init`
    /// `switchControlBarStage(CONTROL_BAR_STAGE_DEFAULT)`).
    bar_low: Option<usize>,
    /// The radar shroud last sent to the HUD.
    radar_shroud: Option<RadarShroud>,
    /// The audio engine's voices, when there is one.
    voices: Option<Box<dyn VoicePlayer>>,
    /// `--debug-kill-enemy`: wait for the outcome, save it and quit.
    end_check: bool,
    /// The camera's target before the autotest's radar click.
    autotest_camera: Option<[f32; 2]>,
    /// The outcome the window has shown.
    ended: Option<Outcome>,
    end_captured: bool,
    /// A command button waiting for its target, and its label.
    gui_command: Option<(Pending, String)>,
    /// Alt held: waypoint mode.
    alt: bool,
    /// The context clicks evaluated so far, for the autotest.
    context_log: Vec<context::Event>,
    /// The general's window and shortcut bar (`generals.rs`).
    generals: generals::Ui,
    /// The build tooltip's wait (`showBuildTooltipLayout`), on a
    /// millisecond clock standing for `timeGetTime`.
    tooltip_wait: controlbar::TooltipWait,
    tooltip_clock: Instant,
    /// What the bar showed last frame, standing for `markUIDirty`.
    tooltip_ui: u64,
    /// The logic's own `markUIDirty` calls seen so far (any player's
    /// finished structure).
    ui_marks: u32,
    /// The game's `TheTransitionHandler` (from the control bar's load),
    /// for `ControlBarArrow`, and its 30-a-second clock.
    transitions: Option<crate::transitions::Handler>,
    transition_clock: Option<(Instant, f32)>,
    /// The player list (`diplomacy.rs`).
    diplomacy: diplomacy::Ui,
    /// The observer's control bar (`observer.rs`).
    observer: observer::Ui,
    /// The radar's events this client draws (`Radar::m_event`).
    radar_events: Vec<radar::Event>,
    /// `--generals-shot`: the frame, and whether the click went and the
    /// picture was asked for.
    generals_shot: Option<(u32, bool, bool)>,
    /// `--screenshot-after`: the frame, and whether the picture was asked
    /// for.
    frame_shot: Option<(u32, bool)>,
    /// `--size`.
    size: Option<[u32; 2]>,
    /// `LookAtTranslator::m_viewLocation`: the camera bookmarks of
    /// `SAVE_VIEW1`..`SAVE_VIEW8`.
    views: [Option<Camera>; 8],
    /// `--record`, and the frames it takes.
    recorder: Option<crate::watch3d::Recorder>,
    record_frames: Vec<(u32, u32)>,
    /// `Campaign.ini` and the challenge generals, for the score screen's
    /// next mission.
    campaigns: crate::campaign::Campaigns,
    /// What the map's scripts set in the client, the last client update
    /// it has run and the last scripted camera pose taken.
    script_ui: script_ui::ScriptUi,
    script_tick: u64,
    pose_serial: u64,
    /// The view's shakes, a client update at a time.
    shake: crate::view_fx::ViewShake,
    /// The view filter's draw, and the motion blur follow's count.
    screen_filter: (crate::screen_filter::ScreenFilter, bool),
    pan_blur: PanBlur,
}

impl App {
    /// The bar is in `CONTROL_BAR_STAGE_LOW`: shown, and put down in the
    /// scheme it shows.
    fn bar_is_low(&self) -> bool {
        let chrome = self.latest.as_ref().and_then(|l| l.chrome.as_ref());
        !self.script_ui.control_bar_hidden()
            && chrome.is_some_and(|c| self.bar_low == Some(Arc::as_ptr(c) as usize))
    }

    /// `ControlBar::toggleControlBarStage`, which `switchControlBarStage`
    /// refuses during replay playback: the bar goes down to
    /// `CONTROL_BAR_STAGE_LOW`, `ControlBarParent` at 90% of the screen's
    /// height and the tactical view the whole screen, or back up.
    fn toggle_bar_stage(&mut self) {
        if *lock(&self.shared.replay_playback) {
            return;
        }
        let chrome = self.latest.as_ref().and_then(|l| l.chrome.clone());
        let Some(chrome) = chrome.filter(|_| !self.script_ui.control_bar_hidden()) else {
            return;
        };
        self.bar_low = if self.bar_is_low() {
            None
        } else {
            Some(Arc::as_ptr(&chrome) as usize)
        };
        let [sw, sh] = self.screen_size();
        chrome.set_master_dy(bar_master_dy(&chrome, self.bar_is_low(), sw, sh));
    }

    /// The screen (the window), which the HUD covers.
    fn screen_size(&self) -> [f32; 2] {
        let (w, h) = self.renderer.as_ref().map_or((1, 1), |r| r.size());
        [w as f32, h.max(1) as f32]
    }

    /// `InGameUI::message` of a label: the label's string from the CSF, `%s` and
    /// `%ls` filled in turn, as the newest line; the colours alternate
    /// (`MessageColor1`, `MessageColor2`).
    fn say(&mut self, label: &str, args: &[&str]) {
        let mut text = match &self.text {
            Some(t) => String::from_utf16_lossy(&t.fetch(label.as_bytes()).0),
            None => label.to_owned(),
        };
        for a in args {
            let at = [text.find("%ls"), text.find("%s"), text.find("%d")]
                .into_iter()
                .flatten()
                .min();
            if let Some(at) = at {
                let len = if text[at..].starts_with("%ls") { 3 } else { 2 };
                text.replace_range(at..at + len, a);
            }
        }
        self.say_text(text);
    }

    /// `InGameUI::message` of text already made: the newest line.
    fn say_text(&mut self, text: String) {
        let (one, two) = ([1.0, 1.0, 1.0], [180.0 / 255.0, 180.0 / 255.0, 1.0]);
        let colour = match self.messages.first() {
            Some(m) if m.colour == one => two,
            _ => one,
        };
        let frame = self.latest.as_ref().map_or(0, |l| l.frame);
        eprintln!("message: {text} (frame {frame})");
        self.messages.insert(
            0,
            UiMessage {
                text,
                colour,
                frame,
            },
        );
        self.messages.truncate(MAX_UI_MESSAGES);
    }

    /// `InGameUI::createCommandHint` and `updateCursor`, through
    /// `Win32Mouse::setCursor`.
    fn update_cursor(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let over_hud = self.hud_hit(self.cursor).is_some();
        let on_radar = self.radar_point(self.cursor).is_some();
        let has_selection = self.latest.as_ref().is_some_and(|l| !l.selected.is_empty());
        let over_own = self
            .pick(self.cursor)
            .is_some_and(|o| o.own && o.selectable);
        let over_selectable = self
            .pick_selectable(self.cursor)
            .is_some_and(|o| o.can_select);
        let attack = ("AttackMove".to_owned(), "GenericInvalid".to_owned());
        let command = if self.gui_command.is_some() {
            self.gui_cursors.clone()
        } else if self.attack_armed {
            Some(attack)
        } else {
            None
        };
        let hint = self.latest.as_ref().map_or(Hint::Nothing, |l| l.hint);
        let (mut name, scroll) = if on_radar {
            // `LeftHUDInput`: the move cursor with a selection and a radar.
            let name = if !has_selection || !self.has_radar() {
                "arrow"
            } else if self.attack_armed {
                "attackmove"
            } else {
                "move"
            };
            (name.to_owned(), None)
        } else {
            cursor::for_hint(
                hint,
                &cursor::Situation {
                    under_window: over_hud,
                    over_own,
                    over_selectable,
                    has_selection,
                    command: command.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
                    placing: self.placement.is_some(),
                    scroll: self.scrolling,
                },
            )
        };
        // `getCursorIndex`: a name Mouse.ini does not define is the cross.
        if !self.cursors.contains_key(&name) {
            name = if self.cursors.contains_key("target") && command.is_some() {
                "target".into()
            } else {
                "arrow".into()
            };
        }
        let Some(dirs) = self.cursors.get(&name) else {
            return;
        };
        let dir = scroll.map_or(0, |s| cursor::direction(s, dirs.len()));
        let ms = self.started.elapsed().as_millis() as u64;
        let frame = self
            .cursor_art
            .get(&name)
            .and_then(|a| a.get(dir))
            .map_or(0, |a| a.frame_at(ms));
        let key = (name, dir, frame);
        if self.cursor_shown.as_ref() != Some(&key) {
            if let Some(c) = dirs.get(dir).and_then(|f| f.get(frame)) {
                window.set_cursor(c.clone());
            }
            self.cursor_shown = Some(key);
        }
    }

    /// `Player::hasRadar` for the human.
    fn has_radar(&self) -> bool {
        // `isRadarForced` or the human's radar.
        self.latest
            .as_ref()
            .is_some_and(|l| l.has_radar || l.radar_forced)
    }

    /// Alt+Enter: switch between borderless fullscreen and a window, and
    /// keep the choice for the next start ([`crate::display_mode`]).
    /// Scripted and fixed-size runs stay as they are.
    fn toggle_fullscreen(&mut self) {
        if self.scripted() || self.size.is_some() {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let full = window.fullscreen().is_none();
        window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
        confine_cursor(window, full);
        crate::display_mode::remember(!full);
        window.request_redraw();
    }

    /// An interface sound (`AudioEventRTS` with no position).
    fn ui_sound(&mut self, event: &'static str) {
        if let Some(voices) = self.voices.as_mut() {
            voices.play_ui(event);
        }
    }
}

#[cfg(test)]
mod tactical_view_tests {
    use super::{low_master_y, project, tactical_height, told_defeats, Camera};
    use crate::hud::HudFrame;

    fn camera() -> Camera {
        Camera {
            target: [500.0, 400.0],
            height: 310.0,
            yaw: 0.0,
            pitch: 37.5f32.to_radians(),
            ground: 20.0,
            fx_pitch: 1.0,
            shake: [0.0; 2],
            shaker: [0.0; 3],
        }
    }

    #[test]
    fn the_control_bar_leaves_the_tactical_view_the_top_80_percent() {
        // `(Int)(768 * 0.80f)`.
        assert_eq!(tactical_height(768.0, true), 614.0);
        assert_eq!(tactical_height(600.0, true), 480.0);
        assert_eq!(tactical_height(768.0, false), 768.0);
    }

    #[test]
    fn a_defeat_by_frame_1_is_never_told() {
        let mut untold = None;
        // The first look, before any defeat.
        assert!(told_defeats(&mut untold, &[], 0).is_empty());
        // Defeated in frame 0's or 1's update: silent for good.
        assert!(told_defeats(&mut untold, &[1], 1).is_empty());
        assert!(told_defeats(&mut untold, &[1], 2).is_empty());
        assert!(told_defeats(&mut untold, &[1], 50).is_empty());
        // Defeated in frame 2's update and later: told.
        assert_eq!(told_defeats(&mut untold, &[1, 3], 3), vec![3]);
        // A defeat there at the first look (a loaded game) was told before.
        let mut loaded = None;
        assert!(told_defeats(&mut loaded, &[4], 900).is_empty());
        assert_eq!(told_defeats(&mut loaded, &[4, 5], 901), vec![5]);
    }

    #[test]
    fn the_low_bar_tops_at_90_percent_truncated() {
        // `768 - .1 * 768` is 691.2.
        assert_eq!(low_master_y(768.0), 691);
        assert_eq!(low_master_y(600.0), 540);
        assert_eq!(low_master_y(1080.0), 972);
        assert_eq!(low_master_y(1050.0), 945);
    }

    #[test]
    fn hud_quads_shift_by_pixels() {
        let mut frame = HudFrame::new(100.0, 200.0, false);
        frame.rect(0.0, 0.0, 10.0, 10.0, [1.0; 4]);
        let mark = frame.mark();
        frame.rect(0.0, 0.0, 10.0, 10.0, [1.0; 4]);
        let before = frame.vertex_ys();
        frame.shift_since(mark, 50.0);
        let after = frame.vertex_ys();
        // The first quad stays; the second moves a quarter of the screen.
        assert_eq!(before[..6], after[..6]);
        for (b, a) in before[6..].iter().zip(&after[6..]) {
            assert!((b - a - 0.5).abs() < 1e-6);
        }
    }

    /// The renderer's matrix, the HUD's projection and picking agree: a
    /// world point lands on the same screen pixel through each, inside
    /// the view's rows, and the pick ray through that pixel passes it.
    #[test]
    fn drawing_projection_and_picking_share_the_tactical_view() {
        let (w, h) = (1024.0, 768.0);
        let camera = camera();
        let view = camera.view(w, tactical_height(h, true));
        let vp = camera.view_proj(&view, h);
        for p in [
            [500.0, 400.0, 20.0],
            [420.0, 520.0, 20.0],
            [650.0, 330.0, 60.0],
        ] {
            let ndc = project(&vp, p).expect("on screen");
            let px = [(ndc[0] + 1.0) / 2.0 * w, (1.0 - ndc[1]) / 2.0 * h];
            let by_view = view.project(p).expect("in the view");
            assert!(
                (px[0] - by_view[0]).abs() < 0.05 && (px[1] - by_view[1]).abs() < 0.05,
                "{px:?} {by_view:?}"
            );
            assert!(px[1] < 614.0, "{px:?}");
            let ray = view.ray(px[0], px[1]);
            let d = [0, 1, 2].map(|i| p[i] - ray.origin[i]);
            let along: f32 = (0..3).map(|i| d[i] * ray.dir[i]).sum();
            let off: f32 = (0..3)
                .map(|i| (d[i] - ray.dir[i] * along).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(off < 0.05, "{off}");
        }
        // The look-at point sits at the middle of the view's rows, not
        // the screen's.
        let ndc = project(&vp, [500.0, 400.0, 20.0]).expect("on screen");
        assert!(((1.0 - ndc[1]) / 2.0 * h - 307.0).abs() < 0.05, "{ndc:?}");
    }
}
