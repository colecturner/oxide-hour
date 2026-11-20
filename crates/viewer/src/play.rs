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

#[path = "draw_checks.rs"]
pub(crate) mod draw_checks;
#[path = "play_game.rs"]
mod game;
#[path = "rally_line.rs"]
mod rally_line;
#[path = "ui_dump.rs"]
mod ui_dump;
#[path = "world_steps.rs"]
mod world_steps;

/// `ui-dump` ([`ui_dump::run`]).
pub(crate) fn ui_dump_run(
    replay: &Path,
    slot: Option<usize>,
    out: &Path,
    every: u32,
) -> io::Result<String> {
    ui_dump::run(replay, slot, out, every)
}
#[cfg(test)]
#[path = "jet_condition_check.rs"]
mod jet_condition_check;
#[cfg(test)]
#[path = "observer_check.rs"]
mod observer_check;
#[cfg(test)]
#[path = "power_plant_check.rs"]
mod power_plant_check;
#[cfg(test)]
#[path = "play_render_check.rs"]
mod render_check;
#[cfg(test)]
#[path = "superweapon_fx_check.rs"]
mod superweapon_fx_check;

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

/// What the window needs once.
struct PlayMap {
    mesh: Mesh,
    atlas: Atlas,
    water: Vec<[f32; 3]>,
    /// The water's textured corners, texture and shoreline alpha limit.
    standing_water: crate::watch3d::StandingWater,
    lights: ObjectLights,
    /// Pitch, yaw (degrees), minimum and maximum camera height and
    /// `CameraHeight`.
    camera: [f32; 5],
    /// The human's command centre, or the map's middle.
    start: [f32; 2],
    ground: f32,
    grid: HeightGrid,
    /// The playable area in world units.
    extent: [f32; 2],
    radar: HudTexture,
    shake: crate::view_fx::ShakeSettings,
    /// The map's roads, a decal per road type in drawing order.
    roads: Vec<crate::render3d::Decal>,
    /// The map's snow or rain, if it has any.
    snow: Option<crate::snow::Snow>,
}

/// One object as picking, the rings and the health bars see it.
#[derive(Debug, Clone)]
struct PickObject {
    id: ObjectId,
    template: usize,
    position: Vec3,
    /// The bounding sphere.
    center: Vec3,
    radius: f32,
    height: f32,
    /// A structure's footprint (half extents and angle): a click picks it
    /// by this box, not by the sphere, which would also take every unit
    /// standing beside it.
    footprint: Option<([f32; 2], f32)>,
    own: bool,
    enemy: bool,
    selectable: bool,
    /// How the human stands to it (`isLocallyControlled`, else the
    /// relationship to its team).
    relation: Relation,
    /// `PICK_TYPE_SELECTABLE`'s kinds: `KINDOF_SELECTABLE` or
    /// `KINDOF_ALWAYS_SELECTABLE`.
    pick_selectable: bool,
    /// `Object::isSelectable`.
    is_selectable: bool,
    /// `CanSelectDrawable(draw, FALSE)` less its GUI test.
    can_select: bool,
    structure: bool,
    dozer: bool,
    command_center: bool,
    /// `KINDOF_CAN_ATTACK`.
    can_attack: bool,
    /// What `MSG_META_SELECT_ALL` leaves out: `KINDOF_DOZER`,
    /// `KINDOF_HARVESTER` and `KINDOF_IGNORES_SELECT_ALL`.
    select_all_excluded: bool,
    /// The template the object's is reskinned from, or its own: what
    /// `ThingTemplate::isEquivalentTo` matches for E.
    kin: usize,
    under_construction: bool,
    /// `getConstructionPercent` while it is being built.
    construction: Option<f32>,
    /// Health over maximum health.
    health: f32,
    /// Not fogged or shrouded for the human, so the radar shows it.
    on_radar: bool,
    /// `getHealthBoxDimensions`' width, `None` for `KINDOF_IGNORED_IN_GUI`.
    health_box: Option<f32>,
    /// `getHealthBoxPosition`.
    health_box_at: Vec3,
    /// `GeometryInfo::getCenterPosition`.
    geometry_center: Vec3,
    /// Both the health and the maximum health are above zero.
    has_health: bool,
    /// The body's `BODY_*` damage state.
    damage_state: u8,
    /// Under construction, or disabled other than `DISABLED_HELD`: a blue
    /// health bar.
    bar_blue: bool,
    /// `KINDOF_FORCEATTACKABLE`: no health bar.
    force_attackable: bool,
    /// `OBJECT_STATUS_SOLD`.
    sold: bool,
    /// The experience tracker's level.
    veterancy: usize,
    /// `getAmmoPipShowingInfo`: the clip size and the rounds left.
    ammo: Option<(i32, i32)>,
    /// What the `Anim2D` icons read.
    icon: anim2d::Conditions,
    /// `drawAmmo`'s position, and its screen offset in pixels.
    ammo_at: Vec3,
    ammo_offset: f32,
    /// `getContainerPipsToShow` and the infantry riders, and
    /// `drawContained`'s position and screen offset.
    contained: Option<(i32, i32, usize)>,
    contained_at: Vec3,
    contained_offset: f32,
}

/// The state after a frame.
struct Snapshot {
    frame: u32,
    /// Boxes, posed models, particles and the human's shroud.
    drawn: PlayDrawn,
    objects: Vec<PickObject>,
    /// The human's `m_currentSelection`, read from the logic.
    selected: Vec<ObjectId>,
    /// The computer's objects and where they are.
    computer: Vec<(ObjectId, Vec3)>,
    /// The first selected object's command bar, if it is the human's.
    bar: Option<Bar>,
    /// `Drawable::s_fullAmmo` and `s_emptyAmmo`.
    ammo_icons: [Option<icons::Icon>; 2],
    /// `SCPPipFull` and `SCPPipEmpty`.
    pip_icons: [Option<icons::Icon>; 2],
    /// `Drawable::s_veterancyImage` for veteran, elite and heroic.
    veterancy_icons: [Option<icons::Icon>; 3],
    /// The moused-over object's tooltip (`createMouseoverHint`).
    tip: Option<mouse_tip::ObjectTip>,
    money: u32,
    /// The human's `Energy::getProduction` and `getConsumption`.
    power: (i32, i32),
    power_bar: Option<Arc<power::PowerBar>>,
    /// The control bar's frame for the human's side.
    chrome: Option<Arc<crate::chrome::Chrome>>,
    /// `InGameUI::m_idleWorkers` for the human: each idle dozer, in the
    /// order it went idle, with what a click on the idle worker button
    /// selects for it (the dozer, or its container) and where that is.
    idle_workers: Vec<IdleWorker>,
    /// `InGameUI::postDraw`'s superweapon countdown lines.
    superweapons: Vec<crate::superweapons::Row>,
    /// `InGameUI`'s floating text (the cash a deposit, a hack or a
    /// bounty pays), by world position.
    floating: Vec<crate::world_text::WorldLabel>,
    anims: Arc<anim2d::Library>,
    /// `ScoreScreen.wnd` and its rows, once the game is over or quit.
    score_screen: Option<Arc<score::ScoreScreen>>,
    /// The game was quit from the quit menu (`exitQuitMenu`): its score
    /// screen comes up without an outcome.
    exited: bool,
    scores: Vec<score::Row>,
    /// `calculateAcademyAdvice`'s tips for the score screen's tactical
    /// analysis, as shown.
    advice: Vec<String>,
    placement: Option<Answer>,
    /// `Player::hasRadar` for the human.
    has_radar: bool,
    /// `TheRadar->forceOn`: on for an observer, a replay's observer and a
    /// defeated local player (`VictoryConditions`, `startNewGame`).
    radar_forced: bool,
    /// The observer's control bar (`m_isObserverCommandBar`): on while
    /// the local player is not active.
    observer: Option<observer::View>,
    /// The observer's portrait and upgrade cameos of its selection.
    observer_portrait: Option<controlbar::Portrait>,
    /// The human's shroud on the radar.
    radar_shroud: RadarShroud,
    /// The radar's objects (`W3DRadar`'s overlay texture).
    radar_overlay: crate::hud::HudTexture,
    outcome: Option<Outcome>,
    /// The outcome's window (`Victorious.wnd`, `Defeat.wnd`).
    end_screen: Option<Arc<endgame::EndScreen>>,
    /// The context clicks evaluated for this frame (`context.rs`).
    events: Vec<context::Event>,
    /// What a click at the cursor would do.
    hint: Hint,
    /// The selection's waypoint paths (`W3DWaypointBuffer`'s waypoint
    /// mode): each from the unit through its goal path's points left.
    waypoints: Vec<Vec<Vec3>>,
    /// The selection's rally lines ([`rally_line::rally_line`]).
    rallies: Vec<rally_line::RallyLine>,
    /// The models drawn with the rally lines (their `SCMNode` nodes and
    /// `ControlBar::showRallyPoint`'s `RallyPointMarker`) and with the
    /// waypoint paths (`SCMNode` at each waypoint), with their bones;
    /// `None` when the node model does not load.
    path_models: Option<PathModels>,
    /// Defeated players, with their display names.
    defeated: Vec<(usize, String)>,
    /// The middle of a laser being drawn, for the game test's picture.
    laser: Option<[f32; 2]>,
    /// The human's rank, purchase window and shortcuts.
    generals: Option<generals::Generals>,
    /// The display names and places of the structures the human's dozers
    /// finished this frame, for `DOZER:ConstructionComplete` and the
    /// radar's `RADAR_EVENT_CONSTRUCTION`.
    built: Vec<(String, [f32; 2])>,
    /// The logic's selection-independent `markUIDirty` calls this frame
    /// ([`crate::ui_marks`]): any player's finished structure or new
    /// science, a capture, the local player's upgrades, a destroyed local
    /// special-power object.
    ui_marks: u32,
    /// The human's message-line messages this frame, in order: finished
    /// upgrades (`ProductionUpdate`'s `UPGRADE:UpgradeComplete`) and the
    /// radar's attack notes (`Radar::tryUnderAttackEvent`).
    messages: Vec<crate::audio::eva::UiNote>,
    /// `PopulateInGameDiplomacyPopup`'s rows; empty in a mission, which
    /// shows the briefing list instead.
    diplomacy: Vec<diplomacy::Row>,
    /// Where `VIEW_COMMAND_CENTER` looks (`viewCommandCenter`).
    home: Option<[f32; 2]>,
    /// The human's hero for `SELECT_HERO` (`iNeedAHero`), or its
    /// container, and where it is.
    hero: Option<(ObjectId, Vec3)>,
    /// Where `VIEW_TEAMn` looks: the last live object of hotkey squad n.
    team_views: [Option<Vec3>; 10],
    /// Every object's drawable, newest first (`TheGameClient`'s list).
    drawables: Vec<input::DrawableRef>,
    /// `Radar::getLastEventLoc`.
    last_radar_event: Option<[f32; 2]>,
    /// The radar events the logic raised since the last snapshot
    /// (`Radar::createEvent` / `tryEvent`), with or without audio.
    radar: Vec<(crate::audio::eva::RadarEvent, [f32; 2])>,
    /// The client's script actions since the last snapshot the window
    /// took, by the client update that gave them.
    script: Vec<(u64, script_ui::ScriptEvent)>,
    /// The client updates since the last snapshot the window took, with
    /// their logic frames: a frame frozen for a camera movement has many.
    /// Each client update's tick, logic frame and view filter draw.
    script_ticks: Vec<(u64, u32, crate::view_fx::FilterDraw)>,
    /// The scripted camera's pose, counted, when the scripts moved it.
    camera: Option<(u64, script_ui::ViewPose)>,
    /// The script counters, for the named timers.
    counters: Vec<(Vec<u8>, i32)>,
    /// The local player's `getSkillPoints`, which a campaign carries to
    /// its next mission (`initSinglePlayer`).
    rank_points: i32,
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

/// A shell script's click's up, this many passes after its down, as
/// `tools/retail_shell_screenshots.sh` gives retail's.
const CLICK_UP_PASSES: u32 = 4;
/// The pass after a scripted start's click's up (the start begins there)
/// whose redraw first shows the load screen: the up's pass and one more
/// go on in the shell, and the next draws black (retail's `retail-p306`
/// shell, `p307` black, `p308` the load screen for a click at 300, its
/// up at 304).
const LOAD_FIRST_UPDATE: u32 = 4;

/// [`App::script_load_pass`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptLoad {
    Shell,
    Black,
    Update,
}

/// One of the load screen's updates.
#[derive(Debug, Clone)]
enum LoadUpdate {
    /// `LoadScreen::init` with the resolved game.
    Resolved(Box<iron_dunes_formats::game_info::GameInfo>),
    /// `LoadScreen::update(percent)`.
    Progress(i32),
}

/// The load screen's updates in retail's order. The port's start reports
/// the particle and map loads before it resolves the random sides, which
/// retail's `startNewGame` resolves first (`ea-GameLogic.cpp:1252-1299`),
/// and it has no `LOAD_PROGRESS_START`: those come after the resolve,
/// as retail's `init` and `updateLoadProgress(LOAD_PROGRESS_START)` go.
#[derive(Debug, Default)]
struct LoadQueue {
    events: std::collections::VecDeque<LoadUpdate>,
    resolved: bool,
    early: Vec<i32>,
}

impl LoadQueue {
    fn push(&mut self, event: iron_dunes_tools::load_progress::LoadEvent<'_>) {
        use iron_dunes_tools::load_progress::{stage, LoadEvent};
        match event {
            LoadEvent::Progress(p) if p == stage::POST_PARTICLE_INI_LOAD => {
                // A new start.
                self.resolved = false;
                self.early.clear();
                self.early.push(p);
            }
            LoadEvent::Progress(p) if !self.resolved => self.early.push(p),
            LoadEvent::Progress(p) => self.events.push_back(LoadUpdate::Progress(p)),
            LoadEvent::Resolved(game) => {
                self.resolved = true;
                self.events
                    .push_back(LoadUpdate::Resolved(Box::new(game.clone())));
                self.events.push_back(LoadUpdate::Progress(stage::START));
                for p in self.early.drain(..) {
                    self.events.push_back(LoadUpdate::Progress(p));
                }
            }
        }
    }

    /// The next update a load screen draw shows: `init` comes with its
    /// first `update`.
    fn pop(&mut self) -> Vec<LoadUpdate> {
        let mut out = Vec::new();
        while let Some(e) = self.events.pop_front() {
            let resolved = matches!(e, LoadUpdate::Resolved(_));
            out.push(e);
            if !resolved {
                break;
            }
        }
        out
    }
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

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `DISABLED_HELD`'s bit in `m_disabledMask`.
const DISABLED_HELD: u32 = 1 << 3;

/// `InGameUI::createMouseoverHint`'s tooltip for object `id`: its
/// `DisplayName` (else `ThingTemplate:<name>`), a supply warehouse's
/// remaining money (`TOOLTIP:SupplyWarehouse`) and, the skirmish being a
/// multiplayer game (`RecorderClass::isMultiplayer`), a playable side's
/// player name; shown only where the human's shroud is clear at the
/// object's cell, and never for an `OBJECT:Prop`. The player is a
/// garrison's apparent controller for the human, else the controller. A
/// disguised `DISGUISER` whose player is not allied with the human shows
/// an active human (not an observer, so not a replay's observer) its
/// disguise's name, player and colour.
fn object_tip(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    human: usize,
    id: ObjectId,
    text: &generals::Text,
    names: &[String],
) -> Option<mouse_tip::ObjectTip> {
    let index = list.find(id)?;
    let o = &list.objects[index];
    let own = &ctx.things.templates[o.template];
    let (thing, who, colour_of) = tip_identity(list, ctx, index, human);
    let thing = &ctx.things.templates[thing];
    let display = text.fetch_raw(&thing.display_name);
    let mut str = display.clone().unwrap_or_else(|| {
        let mut label = b"ThingTemplate:".to_vec();
        label.extend_from_slice(&own.name);
        text.fetch_raw(&label).unwrap_or_default()
    });
    let boxes = o.modules.iter().find_map(|m| match &m.state {
        ModuleState::Dock(dock) if dock.is_warehouse => Some(dock.boxes_stored),
        _ => None,
    });
    if let Some(boxes) = boxes {
        let value = boxes * ctx.base_value_per_supply_box;
        if let Some(format) = text.fetch_raw(b"TOOLTIP:SupplyWarehouse") {
            str.push_str(&format.replacen("%d", &value.to_string(), 1));
        }
    }
    let who = who?;
    let player = ctx.players.players.get(who)?;
    let playable = player
        .template
        .and_then(|t| ctx.player_templates.templates.get(t))
        .is_some_and(|t| t.playable_side);
    let tooltip = if playable {
        format!("{str}\n{}", player_name(names, who))
    } else {
        str
    };
    let pm = &list.partition;
    let (x, y) = pm.world_to_cell(o.position[0], o.position[1]);
    let clear = pm
        .cell_at(x, y)
        .and_then(|c| pm.cells.get(c))
        .is_some_and(|cell| {
            human < cell.shroud.len() && cell.shroud_status(human) == CellShroudStatus::Clear
        });
    let prop = text.fetch_raw(b"OBJECT:Prop");
    if !clear || (display.is_some() && display == prop) {
        return None;
    }
    let c = colour_of
        .and_then(|p| ctx.players.players.get(p))
        .map_or(0, |p| p.color);
    Some(mouse_tip::ObjectTip {
        id,
        text: tooltip,
        colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
    })
}

/// [`object_tip`]'s template, player and colour's player for `human`:
/// the player is a garrison's apparent controller for the human, else the
/// controller, and the colour the controller's indicator colour, a
/// garrison taking its apparent controller's. A disguised `DISGUISER`
/// whose player is not allied with the human's default team shows an
/// active human (not an observer, so not a replay's observer) its
/// disguise's template, player (`getNthPlayer`, none for an index of no
/// player) and that player's colour.
pub(crate) fn tip_identity(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    human: usize,
) -> (usize, Option<usize>, Option<usize>) {
    let o = &list.objects[index];
    let apparent = iron_dunes_logic::client::apparent_controlling_player(list, ctx, index, human);
    let player = apparent.unwrap_or_else(|| owner(ctx, o));
    if ctx.things.templates[o.template].kind_of & kind_bit("DISGUISER") != 0 {
        if let Some((template, disguise_player)) = disguise(o) {
            let client = ctx.players.players.get(human);
            let relation = client
                .and_then(|c| c.default_team)
                .map_or(Relationship::Neutral, |t| {
                    ctx.players.players[player].get_relationship(ctx.teams, t)
                });
            let active = client.is_some_and(|c| !c.observer && !c.is_player_dead);
            if relation != Relationship::Allies && active {
                let disguise_player = usize::try_from(disguise_player)
                    .ok()
                    .filter(|&p| p < ctx.players.players.len());
                return (template, disguise_player, disguise_player);
            }
        }
    }
    (o.template, Some(player), Some(player))
}

/// `StealthUpdate::isDisguised`'s template to look like and
/// `getDisguisedPlayerIndex`, for an object with a disguise.
fn disguise(o: &Object) -> Option<(usize, i32)> {
    o.modules.iter().find_map(|m| match m.state {
        ModuleState::Stealth {
            disguise_as_template: Some(template),
            disguise_as_player_index,
            ..
        } => Some((template, disguise_as_player_index)),
        _ => None,
    })
}

/// `Object::getAmmoPipShowingInfo`: the first weapon whose template
/// `ShowsAmmoPips` (`findAmmoPipShowingWeapon`), its `ClipSize` and
/// `getRemainingAmmo` (none while `RELOADING_CLIP`, with `getStatus`'s
/// refresh: past the next fire frame it is ready or out of ammo).
fn ammo_pips(o: &Object, ctx: &NewObjectContext<'_>) -> Option<(i32, i32)> {
    let now = ctx.frame;
    o.weapon_set.weapons.iter().flatten().find_map(|w| {
        let template = ctx.weapons.get(w.template)?;
        if !template.shows_ammo_pips {
            return None;
        }
        let reloading = now >= w.pre_attack_finished_frame
            && now < w.when_we_can_fire_again
            && w.status == WeaponStatus::ReloadingClip;
        Some((
            template.clip_size,
            if reloading { 0 } else { w.ammo_in_clip },
        ))
    })
}

/// The body's damage state (`BODY_PRISTINE` without an active body).
fn damage_state(o: &Object) -> u8 {
    o.body
        .and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        })
        .unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

fn owner(ctx: &NewObjectContext<'_>, object: &Object) -> usize {
    let team = &ctx.teams.teams[object.team];
    ctx.teams.prototypes[team.prototype].owner
}

/// `Water.ini`'s `WaterTransparency` `RadarWaterColor` (0 to 1), or the
/// constructor's unscaled (140, 140, 255) without one.
fn radar_water_colour(fs: &mut FileSystem) -> [f32; 3] {
    let mut data = iron_dunes_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Water.ini"[..],
        b"Data\\INI\\Water.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, iron_dunes_formats::ini::LoadType::Overwrite, None);
        }
    }
    let t = data
        .water
        .transparency
        .or(data.water.transparency_base)
        .unwrap_or_default();
    let c = t.radar_color;
    [c.red, c.green, c.blue]
}

/// The playable area's size in world units (`m_mapExtent`).
fn play_extent(map: &iron_dunes_map::height_map::WorldHeightMap) -> [f32; 2] {
    let (cells_x, cells_y) = map.boundaries.first().copied().unwrap_or((
        map.width - 2 * map.border_size,
        map.height - 2 * map.border_size,
    ));
    [
        cells_x.max(1) as f32 * MAP_XY_FACTOR,
        cells_y.max(1) as f32 * MAP_XY_FACTOR,
    ]
}

fn build_map(
    frame: &LiveFrame<'_, '_>,
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
    camera: [f32; 5],
) -> PlayMap {
    let (map, ctx, list) = (frame.height_map, &*frame.ctx, &*frame.list);
    let tiles = Tiles::load(map, ctx.terrain.and_then(|t| t.terrain_types), fs);
    let mesh = build_mesh(map, &tiles);
    let atlas = tiles.atlas();
    let water = play_water(map, ctx);
    let standing_water = play_standing_water(map, ctx, &water, fs, library);
    let command_center = kind_bit("COMMANDCENTER");
    let start = list
        .registered
        .iter()
        .map(|&i| &list.objects[i])
        .find(|o| {
            ctx.things.templates[o.template].kind_of & command_center != 0
                && owner(ctx, o) == frame.human
        })
        .map(|o| [o.position[0], o.position[1]]);
    let (cells_x, cells_y) = map.boundaries.first().copied().unwrap_or((
        map.width - 2 * map.border_size,
        map.height - 2 * map.border_size,
    ));
    let middle = [
        cells_x as f32 * MAP_XY_FACTOR / 2.0,
        cells_y as f32 * MAP_XY_FACTOR / 2.0,
    ];
    let mut start = start.unwrap_or(middle);
    // A debugging look at the shore: the water corner nearest the middle.
    if std::env::var_os("IRON_DUNES_DEBUG_LOOK_AT_WATER").is_some() {
        let d = |p: &[f32; 3]| (p[0] - middle[0]).powi(2) + (p[1] - middle[1]).powi(2);
        if let Some(p) = water.iter().min_by(|a, b| d(a).total_cmp(&d(b))) {
            start = [p[0], p[1]];
        }
    }
    let cells = [cells_x.max(1) as usize, cells_y.max(1) as usize];
    let extent = [
        cells[0] as f32 * MAP_XY_FACTOR,
        cells[1] as f32 * MAP_XY_FACTOR,
    ];
    let ground = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let underwater = |x: f32, y: f32| {
        let t = ctx.terrain?;
        if t.is_underwater(x, y).ok()? {
            t.surface_height(x, y).ok()
        } else {
            None
        }
    };
    // `TerrainLogic::findBridgeAt` (the newest bridge first) and whether
    // its object stands, not rubble.
    let bridge = |x: f32, y: f32| {
        let b = list
            .bridges
            .iter()
            .rev()
            .find(|b| b.is_point_on_bridge(x, y))?;
        let o = &list.objects[list.find(b.object?)?];
        let rubble = match o.body.map(|m| &o.modules[m].state) {
            Some(ModuleState::ActiveBody(body)) => {
                body.damage_state == iron_dunes_logic::body::BODY_RUBBLE
            }
            _ => false,
        };
        if rubble {
            return None;
        }
        let colour = ctx
            .terrain
            .and_then(|t| t.roads)
            .and_then(|r| r.find_bridge(&b.template))
            .map_or([1.0; 3], |t| {
                [t.radar_color.red, t.radar_color.green, t.radar_color.blue]
            });
        let i = &b.info;
        let z = (i.from_left[2] + i.from_right[2] + i.to_left[2] + i.to_right[2]) / 4.0;
        Some((colour, z))
    };
    let radar = radar::RadarTerrain {
        map,
        tiles: &tiles,
        extent,
        water_colour: radar_water_colour(fs),
        ground: &ground,
        water: &underwater,
        bridge: &bridge,
    }
    .texture();
    let road_points = ctx
        .art
        .map(|art| art.borrow().road_points.clone())
        .unwrap_or_default();
    let roads = crate::roads::road_decals(
        &road_points,
        ctx.terrain.and_then(|t| t.roads),
        map,
        &mesh,
        fs,
        library,
    );
    PlayMap {
        roads,
        shake: crate::view_fx::ShakeSettings::load(fs),
        extent: [
            cells[0] as f32 * MAP_XY_FACTOR,
            cells[1] as f32 * MAP_XY_FACTOR,
        ],
        radar,
        mesh,
        atlas,
        water,
        standing_water,
        lights: play_lights(map, fs),
        snow: {
            let (base, weather) = crate::snow::load_settings(fs, Some(frame.map_name));
            crate::snow::Snow::new(&base, &weather).map(|mut snow| {
                snow.texture = library.texture(fs, snow.texture_name());
                snow
            })
        },
        camera,
        start,
        ground: ctx
            .terrain
            .and_then(|t| t.surface_height(start[0], start[1]).ok())
            .unwrap_or(0.0),
        grid: HeightGrid::from_map(map),
    }
}

/// The worker's per-frame loaders and the client's scene.
struct Loaders {
    library: ModelLibrary,
    images: ImageLoader,
    scene: PlayScene,
    text: generals::Text,
    ammo_place: icons::AmmoPipPlace,
    /// The `Anim2D` icon templates.
    anims: Arc<anim2d::Library>,
    /// The computer's `skirmishDifficulty`, which names its slot.
    difficulty: i32,
    /// Each player's name as the game shows it, made on the first frame.
    names: Option<Vec<String>>,
    /// `ScoreScreen.wnd`, loaded when the game ends.
    score_screen: Option<Option<Arc<score::ScoreScreen>>>,
    /// The score screen's academy tips, chosen once as it comes up.
    advice: Option<Vec<String>>,
    /// The human's side's power meter, loaded on the first frame.
    power_bar: Option<Option<Arc<power::PowerBar>>>,
    /// The human's side's control bar frame, loaded on the first frame.
    chrome: Option<Option<Arc<crate::chrome::Chrome>>>,
    /// `--replay`: the client's selection, set by the start alone.
    replay_selection: Option<Option<Vec<ObjectId>>>,
    /// `--replay-selects`: the client's selection as the recorded
    /// selections would make it with `affectClient` on, and how much of
    /// the logic's log it has taken.
    client_selects: Option<(usize, Option<Vec<ObjectId>>)>,
    /// The players whose defeat the game never tells: defeated by frame 1,
    /// or before the client's first look. `None` until that look.
    defeat_untold: Option<Vec<usize>>,
    /// `InGameUI::m_idleWorkers` for the human, oldest first: `addIdleWorker`
    /// appends a dozer as it goes idle, `removeIdleWorker` drops it.
    idle_workers: Vec<ObjectId>,
    /// `InGameUI::m_superweapons`.
    superweapons: crate::superweapons::Superweapons,
    /// `InGameUI::m_floatingTextList`, and the logic frame whose cash it
    /// last took (a frame's snapshot can be taken twice).
    floating: Option<crate::world_text::FloatingTexts>,
    floating_frame: Option<u32>,
    /// The superweapon-ready EVA lines the last snapshot raised, for the
    /// next frame's `Eva::update`.
    superweapon_eva: Vec<&'static str>,
    /// `InGameUI::m_radiusCursors`, and each one's decal texture as loaded.
    radius_cursors: crate::radius_cursor::Templates,
    radius_textures: HashMap<usize, Option<u32>>,
    /// `GameData`'s selection flash and each drawable's flash.
    selection_flash: (f32, bool),
    flashes: HashMap<ObjectId, TintEnvelope>,
    was_selected: HashSet<ObjectId>,
    /// Each outcome's window, loaded when the game ends.
    end_screens: HashMap<Outcome, Option<Arc<endgame::EndScreen>>>,
    /// A single player mission: its scripts decide it, and its score
    /// screen shows the local player alone.
    campaign: bool,
    /// The radar's copy of the human's shroud.
    radar_shroud: radar::RadarShroudState,
    /// The radar's objects as last drawn, and the refresh that drew them.
    radar_overlay: Option<(u32, crate::hud::HudTexture)>,
    /// `TheGameInfo`'s slots, for the player list; empty in a mission.
    slots: Vec<iron_dunes_formats::game_info::GameSlot>,
    /// The structures under construction last frame.
    building: HashSet<ObjectId>,
    /// Last frame's state for the logic's `markUIDirty` calls.
    ui_watch: crate::ui_marks::UiMarkWatch,
    /// The local player when the snapshot shows another's view (the
    /// player observer), else none.
    local_player: Option<usize>,
    /// The observer bar's lists, and whether the loaded chrome is the
    /// observer's scheme.
    observer: crate::observer::Builder,
    chrome_observer: bool,
}

/// `OBJECT_STATUS_STEALTHED`, `_DETECTED`, `_IS_CARBOMB` and `_DISGUISED`.
const STATUS_STEALTHED: u128 = 1 << 16;
const STATUS_DETECTED: u128 = 1 << 17;
const STATUS_IS_CARBOMB: u128 = 1 << 28;
const STATUS_DISGUISED: u128 = 1 << 43;

/// `Drawable::m_selectionFlashEnvelope`, a `TintEnvelope` with no
/// sustain: from the current colour to the peak over the attack frames,
/// then back to nothing by a quarter of the peak each update.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct TintEnvelope {
    attack_rate: [f32; 3],
    decay_rate: [f32; 3],
    peak: [f32; 3],
    current: [f32; 3],
    /// 0 rest, 1 attack, 2 decay.
    state: u8,
    affect: bool,
}

/// `TintEnvelope`'s `FADE_RATE_EPSILON`.
const FADE_RATE_EPSILON: f32 = 0.001;

fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

impl TintEnvelope {
    /// `TintEnvelope::play`, as `flashAsSelected` calls it.
    fn play(&mut self, peak: [f32; 3], attack: u32, decay: u32) {
        self.peak = peak;
        let attack = 1.0 / attack.max(1) as f32;
        let decay = -1.0 / decay.max(1) as f32;
        let delta = std::array::from_fn(|i| self.current[i] - peak[i]);
        self.attack_rate = std::array::from_fn(|i| (peak[i] - self.current[i]) * attack);
        self.decay_rate = peak.map(|c| c * decay);
        self.state = 1;
        self.affect = true;
        if length(delta) <= FADE_RATE_EPSILON {
            // Sustaining with no sustain frames releases to the decay.
            self.state = 2;
        }
    }

    /// `TintEnvelope::update`, each `Drawable::updateDrawable`.
    fn update(&mut self) {
        match self.state {
            2 => {
                if length(self.decay_rate) > length(self.current)
                    || length(self.current) <= FADE_RATE_EPSILON
                {
                    self.state = 0;
                    self.affect = false;
                } else {
                    for i in 0..3 {
                        self.current[i] += self.decay_rate[i];
                    }
                    self.affect = true;
                }
            }
            1 => {
                let delta: [f32; 3] = std::array::from_fn(|i| self.current[i] - self.peak[i]);
                if length(self.attack_rate) > length(delta) || length(delta) <= FADE_RATE_EPSILON {
                    self.state = 2;
                } else {
                    for i in 0..3 {
                        self.current[i] += self.attack_rate[i];
                    }
                    self.affect = true;
                }
            }
            _ => {
                self.current = [0.0; 3];
                self.affect = false;
            }
        }
    }
}

/// `Drawable::onSelected`'s `flashAsSelected` and the envelopes' updates
/// before the frame's draw: white, or the house colour with
/// `SelectionFlashHouseColor`, saturated (`saturateRGB`: by the factor,
/// less half of it), which `W3DScene` adds to the drawable's lights.
/// The logic's own `flashAsSelected` calls of the frame just run (a
/// defector's ticks, a captured building's, a sabotaged building) start
/// first: the drawables update their envelopes in the client update after
/// that logic update.
fn selection_flash(
    loaders: &mut Loaders,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selected: &[ObjectId],
    drawn: &mut PlayDrawn,
) {
    let (factor, house) = loaders.selection_flash;
    let saturate = |c: [f32; 3]| c.map(|c| c * factor - factor * 0.5);
    for event in &list.fx_events.0 {
        let iron_dunes_logic::fx_events::FxEvent::Flash { object, colour } = *event else {
            continue;
        };
        let Some(index) = list.find(object) else {
            continue;
        };
        use iron_dunes_logic::fx_events::FlashColour;
        let peak = match colour {
            FlashColour::White => [1.0; 3],
            FlashColour::Selection if house => {
                saturate(crate::watch3d::house_colour(ctx, &list.objects[index]))
            }
            FlashColour::Selection => saturate([1.0; 3]),
            FlashColour::HouseOf(by) => {
                let by = list.find(by).unwrap_or(index);
                saturate(crate::watch3d::house_colour(ctx, &list.objects[by]))
            }
        };
        loaders.flashes.entry(object).or_default().play(peak, 0, 4);
    }
    for envelope in loaders.flashes.values_mut() {
        envelope.update();
    }
    loaders.flashes.retain(|_, e| e.affect || e.state != 0);
    let mut peaks: HashMap<ObjectId, [f32; 3]> = HashMap::new();
    for (m, &owner) in drawn.models.iter().zip(&drawn.owners) {
        peaks.entry(list.objects[owner].id).or_insert(m.house);
    }
    for &id in selected {
        if loaders.was_selected.contains(&id) {
            continue;
        }
        let colour = if house {
            peaks.get(&id).copied().unwrap_or([1.0; 3])
        } else {
            [1.0; 3]
        };
        let peak = colour.map(|c| c * factor - factor * 0.5);
        loaders.flashes.entry(id).or_default().play(peak, 0, 4);
    }
    loaders.was_selected = selected.iter().copied().collect();
    if loaders.flashes.is_empty() {
        return;
    }
    for (m, &owner) in drawn.models.iter_mut().zip(&drawn.owners) {
        if let Some(e) = loaders.flashes.get(&list.objects[owner].id) {
            if e.affect {
                m.tint = e.current;
            }
        }
    }
}

/// The pending command's radius cursor at `position`
/// (`InGameUI::setRadiusCursor` and `handleRadiusCursor`), sized afresh
/// each frame from its source object: the bar's object, or a shortcut's
/// most ready one.
fn radius_cursor_decal(
    frame: &LiveFrame<'_, '_>,
    fs: &mut FileSystem,
    loaders: &mut Loaders,
    pending: Pending,
    position: [f32; 2],
) -> Option<crate::render3d::Decal> {
    let (library, textures) = (&mut loaders.library, &mut loaders.radius_textures);
    crate::radius_cursor::for_pending(
        frame.list,
        frame.ctx,
        frame.human,
        frame.height_map,
        &loaders.radius_cursors,
        pending,
        position,
        |cursor, name| {
            *textures
                .entry(cursor)
                .or_insert_with(|| library.texture(fs, name))
        },
    )
}

fn snapshot(
    frame: &mut LiveFrame<'_, '_>,
    fs: &mut FileSystem,
    loaders: &mut Loaders,
    query: Option<Query>,
    aim: Option<(Pending, [f32; 2])>,
    exited: bool,
) -> Snapshot {
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    loaders
        .scene
        .step(list, ctx, fs, &mut loaders.library, frame.human);
    let mut drawn = loaders.scene.draw(list, ctx, &loaders.library, frame.human);
    if let Some((pending, position)) = aim {
        drawn
            .decals
            .extend(radius_cursor_decal(frame, fs, loaders, pending, position));
    }
    let selectable = kind_bit("SELECTABLE");
    let always_selectable = kind_bit("ALWAYS_SELECTABLE");
    let unselectable_status = iron_dunes_logic::death::status_bit("UNSELECTABLE")
        | iron_dunes_logic::death::status_bit("MASKED");
    let structure = kind_bit("STRUCTURE");
    let dozer = kind_bit("DOZER");
    let command_center = kind_bit("COMMANDCENTER");
    let always_visible = kind_bit("ALWAYS_VISIBLE");
    let capturable = kind_bit("CAPTURABLE");
    let can_attack = kind_bit("CAN_ATTACK");
    let select_all_excluded =
        kind_bit("DOZER") | kind_bit("HARVESTER") | kind_bit("IGNORES_SELECT_ALL");
    let sphere_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "SPHERE");
    let ignored_in_gui = kind_bit("IGNORED_IN_GUI");
    let force_attackable = kind_bit("FORCEATTACKABLE");
    let mob_nexus = kind_bit("MOB_NEXUS");
    let vehicle = kind_bit("VEHICLE");
    let huge_vehicle = kind_bit("HUGE_VEHICLE");
    let no_heal_icon = kind_bit("NO_HEAL_ICON");
    let place = loaders.ammo_place;
    let slotted = !loaders.slots.is_empty();
    if loaders.names.is_none()
        && (loaders.campaign || loaders.replay_selection.is_some() || slotted)
    {
        // A mission's players keep the map's display names. A game of
        // slots (a LAN game, the shell's skirmish, a replay) names every
        // player by its slot: `startNewGame` sets each `playerDisplayName`
        // to `GameSlot::getName` (GameLogic.cpp:1340), the LAN name of a
        // human and "Easy Army" and so on of a computer, which every
        // client shows alike.
        let names = ctx.players.players.iter();
        let names = names.map(|p| String::from_utf16_lossy(&p.display_name));
        loaders.names = Some(names.collect());
    }
    if loaders.names.is_none() {
        let names = player_names(
            ctx,
            frame.human,
            frame.computer,
            loaders.difficulty,
            &loaders.text,
        );
        loaders.names = Some(names);
    }
    let names = loaders.names.clone().unwrap_or_default();
    let names = &names;
    let human = ctx.players.players.get(frame.human);
    let rank_points = human.map_or(0, |p| p.skill_points);
    let mut objects = Vec::new();
    let mut computer = Vec::new();
    // The radar's two lists, the human's own objects last: (priority,
    // newest first, the blip).
    let mut radar_blips: [Vec<(u8, std::cmp::Reverse<ObjectId>, Blip)>; 2] = Default::default();
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        let kind = thing.kind_of;
        let who = owner(ctx, o);
        if who == frame.computer {
            computer.push((o.id, o.position));
        }
        // A drawable the local player does not see (fogged, shrouded or
        // stealthed) is neither drawn nor picked (`pickDrawable` casts
        // against shown render objects only), nor on the radar
        // (`isTemporarilyHidden`, `getShroudedStatus`), nor given icons.
        if !loaders.scene.shown(o.id) {
            continue;
        }
        let own = who == frame.human;
        let relationship = human.map(|p| p.get_relationship(ctx.teams, o.team));
        let enemy = !own && relationship == Some(Relationship::Enemies);
        let relation = match relationship {
            _ if own => Relation::Mine,
            Some(Relationship::Allies) => Relation::Ally,
            Some(Relationship::Enemies) => Relation::Enemy,
            _ => Relation::Neutral,
        };
        let is_selectable = iron_dunes_logic::dispatch::selection::is_selectable(list, ctx, index);
        let can_select = select_rules::can_select(
            &select_rules::Selectability {
                effectively_dead: o.effectively_dead,
                always_selectable: kind & always_selectable != 0,
                selectable_kind: kind & selectable != 0,
                force_attackable: kind & force_attackable != 0,
                // Shown, as the loop's `shown` test made sure.
                hidden: false,
                structure: kind & structure != 0,
                unselectable_status: o.status & unselectable_status != 0,
                is_selectable,
                mine: own,
            },
            false,
        );
        let g = &o.geometry;
        let height = if Some(g.geometry_type) == sphere_geometry {
            2.0 * g.major_radius
        } else {
            g.height
        };
        let max = iron_dunes_logic::body::max_health(o);
        let hp = iron_dunes_logic::body::health(o);
        let p = o.position;
        let top = iron_dunes_logic::collide::max_height_above_position(g);
        let bounding = icons::bounding_sphere_radius(
            GEOMETRY_NAMES.get(g.geometry_type).copied().unwrap_or(""),
            g.major_radius,
            g.minor_radius,
            g.height,
        );
        let center_z = if Some(g.geometry_type) == sphere_geometry {
            0.0
        } else {
            g.height * 0.5
        };
        // `getIndicatorColor`: the controlling player's colour as it is
        // (a white civilian player stays white on the radar), else black.
        let rgb = ctx.players.players.get(who).map_or([0, 0, 0], |p| {
            let c = p.color;
            [(c >> 16) as u8, (c >> 8) as u8, c as u8]
        });
        let on_radar = radar::object_visible(list, index, frame.human, kind & always_visible != 0);
        // `Radar::addObject` takes what `Object::getRadarPriority` puts on
        // the radar; `renderObjectList` skips the fogged and shrouded, a
        // local-only unit not the human's, and an enemy's stealthed
        // object undetected and undisguised, and twinkles the stealthed.
        let mut priority = thing.radar_priority;
        if priority == radar::RADAR_PRIORITY_INVALID
            && (iron_dunes_logic::partition::is_garrisonable(list, ctx, index)
                || kind & capturable != 0)
        {
            priority = radar::RADAR_PRIORITY_STRUCTURE;
        }
        if o.status & STATUS_IS_CARBOMB != 0 {
            priority = radar::RADAR_PRIORITY_UNIT;
        }
        let stealthed = o.status & STATUS_STEALTHED != 0;
        let unseen_stealth =
            stealthed && enemy && o.status & (STATUS_DETECTED | STATUS_DISGUISED) == 0;
        if on_radar
            && priority > radar::RADAR_PRIORITY_NOT_ON_RADAR
            && !(priority == radar::RADAR_PRIORITY_LOCAL_UNIT_ONLY && !own)
            && !unseen_stealth
        {
            let alpha = if stealthed {
                radar::stealth_alpha(ctx.frame)
            } else {
                255
            };
            radar_blips[usize::from(own)].push((
                priority,
                std::cmp::Reverse(o.id),
                Blip {
                    position: [o.position[0], o.position[1]],
                    colour: [rgb[0], rgb[1], rgb[2], alpha],
                },
            ));
        }
        objects.push(PickObject {
            id: o.id,
            template: o.template,
            position: p,
            center: [p[0], p[1], p[2] + height / 2.0],
            radius: g.major_radius.max(height / 2.0).max(3.0),
            height,
            footprint: (kind & structure != 0).then(|| {
                let across = if g.geometry_type == GEOMETRY_BOX {
                    g.minor_radius
                } else {
                    g.major_radius
                };
                ([g.major_radius, across], o.orientation)
            }),
            own,
            enemy,
            selectable: kind & selectable != 0,
            relation,
            pick_selectable: kind & (selectable | always_selectable) != 0,
            is_selectable,
            can_select,
            structure: kind & structure != 0,
            dozer: kind & dozer != 0,
            command_center: kind & command_center != 0,
            can_attack: kind & can_attack != 0,
            select_all_excluded: kind & select_all_excluded != 0,
            kin: thing
                .reskinned_from
                .as_deref()
                .and_then(|n| ctx.things.find_index(n))
                .unwrap_or(o.template),
            under_construction: o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0,
            construction: (o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0)
                .then_some(o.construction_percent.clamp(0.0, 100.0)),
            health: if max > 0.0 {
                (iron_dunes_logic::body::health(o) / max).clamp(0.0, 1.0)
            } else {
                1.0
            },
            on_radar,
            health_box: icons::health_box_width(
                g.major_radius,
                g.minor_radius,
                kind & ignored_in_gui != 0,
            ),
            health_box_at: [
                p[0],
                p[1],
                p[2] + icons::health_box_lift(top, kind & mob_nexus != 0),
            ],
            geometry_center: [p[0], p[1], p[2] + center_z],
            has_health: max != 0.0 && hp != 0.0,
            damage_state: damage_state(o),
            bar_blue: o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
                || (o.disabled_mask != 0 && o.disabled_mask & DISABLED_HELD == 0),
            force_attackable: kind & force_attackable != 0,
            sold: o.status & OBJECT_STATUS_SOLD != 0,
            veterancy: o.veterancy_level,
            ammo: own.then(|| ammo_pips(o, ctx)).flatten(),
            icon: icon_conditions(
                o,
                list,
                ctx,
                IconKinds {
                    structure: kind & structure != 0,
                    vehicle: kind & vehicle != 0,
                    huge_vehicle: kind & huge_vehicle != 0,
                    no_heal_icon: kind & no_heal_icon != 0,
                    own,
                },
            ),
            ammo_at: [
                p[0] + place.world[0],
                p[1] + place.world[1],
                p[2] + place.world[2] + top,
            ],
            ammo_offset: place.screen_y * bounding,
            contained: own
                .then(|| iron_dunes_logic::client::container_pips(list, ctx, index))
                .flatten(),
            contained_at: [
                p[0] + place.container_world[0],
                p[1] + place.container_world[1],
                p[2] + place.container_world[2] + top,
            ],
            contained_offset: place.container_screen_y * bounding,
        });
    }
    // `InGameUI::getIdleWorkerCount`: the dozers `DozerPrimaryIdleState`
    // lists while their AI is idle.
    let idle_now: Vec<ObjectId> = list
        .objects
        .iter()
        .filter(|o| {
            !o.effectively_dead
                && ctx.things.templates[o.template].kind_of & dozer != 0
                && owner(ctx, o) == frame.human
                && o.modules.iter().rev().find_map(|m| match &m.state {
                    ModuleState::Ai(ai) => {
                        Some(ai.dozer.as_ref().is_some_and(|d| d.is_marked_as_idle))
                    }
                    _ => None,
                }) == Some(true)
        })
        .map(|o| o.id)
        .collect();
    loaders.idle_workers.retain(|id| idle_now.contains(id));
    for id in idle_now {
        if !loaders.idle_workers.contains(&id) {
            loaders.idle_workers.push(id);
        }
    }
    let idle_workers: Vec<IdleWorker> = loaders
        .idle_workers
        .iter()
        .filter_map(|&id| {
            let index = list.find(id)?;
            let shown = &list.objects[list.objects[index].contained_by.unwrap_or(index)];
            Some(IdleWorker {
                id,
                select: shown.id,
                position: shown.position,
            })
        })
        .collect();
    let superweapons = {
        let local = ctx.players.players.get(frame.human);
        let text = &loaders.text;
        let shown = loaders.superweapons.update(
            list,
            ctx,
            &|label| text.fetch_shown(label),
            &|player, team| {
                use crate::superweapons::ReadyOwner;
                if player == frame.human {
                    ReadyOwner::Own
                } else if local
                    .is_some_and(|p| p.get_relationship(ctx.teams, team) == Relationship::Enemies)
                {
                    ReadyOwner::Enemy
                } else {
                    ReadyOwner::Ally
                }
            },
        );
        for (kind, whose) in shown.ready {
            if let Some(name) = crate::superweapons::ready_message(kind, whose) {
                loaders.superweapon_eva.push(name);
            }
        }
        shown.rows
    };
    // `addFloatingText` for the frame's cash, then `updateFloatingText`.
    let floating = {
        let text = &loaders.text;
        let texts = loaders.floating.get_or_insert_with(|| {
            crate::world_text::FloatingTexts::new(text.fetch(b"GUI:AddCash"))
        });
        if loaders.floating_frame != Some(ctx.frame) {
            loaders.floating_frame = Some(ctx.frame);
            texts.step(list, Some(frame.human), ctx.frame);
        }
        let mut labels = Vec::new();
        texts.labels(&mut labels);
        labels
    };
    let mut selected: Vec<ObjectId> = list
        .selections
        .current(frame.human)
        .map(|s| s.ids().to_vec())
        .unwrap_or_default();
    // `ReplayObserver` has no records, so its group is the clicks alone:
    // `TheInGameUI`'s selection.
    let watching = human.is_some_and(|p| p.observer);
    if let Some(kept) = loaders.replay_selection.as_mut().filter(|_| !watching) {
        // Playback: the recorded selection messages change the logic's
        // groups, not `TheInGameUI`'s selection, which keeps what the
        // start selected (each player's command center) less the dead.
        let kept = kept.get_or_insert_with(|| selected.clone());
        kept.retain(|&id| list.find(id).is_some());
        selected = kept.clone();
    }
    if let Some((taken, client)) = loaders.client_selects.as_mut().filter(|_| !watching) {
        // `selectObject` with `affectClient` for the local player:
        // `deselectAllDrawables` on a new selection, then
        // `selectDrawable`, which puts a drawable not yet selected at the
        // front of `m_selectedDrawables`. The recorded deselections leave
        // the client alone (retail's selection cave only hooks
        // `selectObject`); the logic's own `deselectObject(..., TRUE)`
        // (a slow death, a collapse, an unmanned vehicle, a sale)
        // deselects the drawable whoever the local player is.
        let client = client.get_or_insert_with(|| selected.clone());
        let log = list.selections.client_log.as_deref().unwrap_or_default();
        for select in log.iter().skip(*taken) {
            if select.deselect {
                client.retain(|&id| id != select.id);
                continue;
            }
            if select.player != frame.human {
                continue;
            }
            if select.new_selection {
                client.clear();
            }
            if !client.contains(&select.id) {
                client.insert(0, select.id);
            }
        }
        *taken = log.len().max(*taken);
        // `disregardDrawable` for a destroyed drawable, and
        // `updateHiddenStatus` for one an enclosing container hides
        // (`OpenContain::addOrRemoveObjFromWorld`; `GarrisonContain::
        // onContaining` deselects its riders too).
        client.retain(|&id| {
            list.find(id)
                .is_some_and(|i| !iron_dunes_logic::contain::is_enclosed_rider(list, ctx, i))
        });
        selected = client.clone();
    }
    selection_flash(loaders, list, ctx, &selected, &mut drawn);
    let first = selected
        .first()
        .and_then(|&id| list.find(id))
        .filter(|&i| owner(ctx, &list.objects[i]) == frame.human);
    // `Energy::getProduction` is zero while the power is sabotaged.
    let (money, power) = human.map_or((0, (0, 0)), |p| {
        let production = if ctx.frame < p.power_sabotaged_till_frame {
            0
        } else {
            p.energy_production
        };
        (p.money, (production, p.energy_consumption))
    });
    let power_bar = loaders
        .power_bar
        .get_or_insert_with(|| {
            let side = human.map_or(String::new(), |p| {
                String::from_utf8_lossy(&p.side).into_owned()
            });
            power::PowerBar::load(fs, &mut loaders.images, &side).map(Arc::new)
        })
        .clone();
    // `setControlBarSchemeByPlayer`: a local player not active (an
    // observer, or one `killPlayer` has defeated) gets the observer's bar,
    // under `FactionObserver`'s scheme.
    let local = loaders.local_player.unwrap_or(frame.human);
    let observer_bar = ctx
        .players
        .players
        .get(local)
        .is_some_and(|p| p.observer || p.is_player_dead);
    if observer_bar != loaders.chrome_observer {
        loaders.chrome_observer = observer_bar;
        loaders.chrome = None;
    }
    let chrome = loaders
        .chrome
        .get_or_insert_with(|| {
            let side = if observer_bar {
                "Observer".to_owned()
            } else {
                human.map_or(String::new(), |p| {
                    String::from_utf8_lossy(&p.side).into_owned()
                })
            };
            let shortcuts = human
                .and_then(|p| p.template)
                .map(|t| {
                    ctx.player_templates.templates[t]
                        .special_power_shortcut_win_name
                        .clone()
                })
                .unwrap_or_default();
            crate::chrome::Chrome::load(fs, &mut loaders.images, &loaders.text, &side, &shortcuts)
                .map(|mut c| {
                    if let Some(h) = &mut c.help_popup {
                        h.resolve(ctx.commands);
                    }
                    Arc::new(c)
                })
        })
        .clone();
    let placement = query.map(|q| placement::answer(q, list, ctx, fs, &mut loaders.library));
    let has_radar = human.is_some_and(|p| p.has_radar());
    let observer = observer_bar.then(|| {
        loaders.observer.update(
            list,
            ctx,
            &loaders.slots,
            names,
            &loaders.text,
            &mut loaders.images,
            fs,
        )
    });
    let outcome = if loaders.campaign {
        endgame::script_outcome(list.scripts.as_deref())
    } else {
        endgame::outcome(
            ctx.players.single_alliance_remaining,
            ctx.players
                .is_defeated
                .get(frame.human)
                .copied()
                .unwrap_or(false),
        )
    };
    let end_screen = outcome.and_then(|o| {
        let images = &mut loaders.images;
        loaders
            .end_screens
            .entry(o)
            .or_insert_with(|| endgame::EndScreen::load(o, fs, images).map(Arc::new))
            .clone()
    });
    // `ControlBar`: one object's context, or the multi-select context of
    // several.
    let own: Vec<usize> = selected
        .iter()
        .filter_map(|&id| list.find(id))
        .filter(|&i| owner(ctx, &list.objects[i]) == frame.human)
        .collect();
    // The observer's bar has no command contexts (`ControlBar::update`
    // returns after the portrait).
    // A selection the human does not control shows only its portrait.
    let observer_portrait = if observer_bar {
        controlbar::observer_portrait(frame.list, frame.ctx, &selected, &mut loaders.images, fs)
    } else {
        controlbar::uncontrolled_portrait(
            frame.list,
            frame.ctx,
            frame.human,
            &selected,
            &mut loaders.images,
            fs,
        )
    };
    let bar = if observer_bar {
        None
    } else if own.len() > 1 {
        controlbar::build_multi_bar(frame.list, frame.ctx, &own, &mut loaders.images, fs)
    } else {
        first.map(|i| controlbar::build_bar(frame.list, frame.ctx, i, &mut loaders.images, fs))
    };
    let pip_icons = [&b"SCPPipFull"[..], b"SCPPipEmpty"].map(|name| {
        loaders
            .images
            .find_sized(fs, name)
            .map(|(image, size)| icons::Icon { image, size })
    });
    let ammo_icons = [&b"SCPAmmoFull"[..], b"SCPAmmoEmpty"].map(|name| {
        loaders
            .images
            .find_sized(fs, name)
            .map(|(image, size)| icons::Icon { image, size })
    });
    let veterancy_icons = [&b"SCVeter1"[..], b"SCVeter2", b"SCVeter3"].map(|name| {
        loaders
            .images
            .find_sized(fs, name)
            .map(|(image, size)| icons::Icon { image, size })
    });
    let generals = generals::build(
        frame.list,
        frame.ctx,
        frame.human,
        &mut loaders.images,
        fs,
        &loaders.text,
    );
    let home = command_center_view(frame.list, frame.ctx, frame.human);
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let (waypoints, rallies) = selection_paths(list, ctx, &own);
    let marker = (selected.len() == 1)
        .then(|| rallies.first().and_then(|l| l.points.last().copied()))
        .flatten();
    let marker_colour = ctx.players.players.get(frame.human).map_or([1.0; 3], |p| {
        iron_dunes_viewer::player_rgb(p.color).map(|c| f32::from(c) / 255.0)
    });
    let path_models = path_models(
        &mut loaders.library,
        fs,
        &waypoints,
        &rallies,
        marker.map(|at| (at, marker_colour, ctx.frame)),
    );
    let hero = hero_of(list, ctx, frame.human);
    let drawables = drawable_list(list, ctx, frame.human);
    let team_views = std::array::from_fn(|team| {
        let squad = list.selections.hotkey(frame.human, team)?;
        squad
            .ids()
            .iter()
            .filter_map(|&id| list.find(id))
            .rfind(|&i| iron_dunes_logic::dispatch::selection::is_selectable(list, ctx, i))
            .map(|i| list.objects[i].position)
    });
    // `DozerActionDoActionState::update`: a structure finished by a
    // locally controlled dozer is told (`TheInGameUI->message`).
    let mut built = Vec::new();
    let mut building = HashSet::new();
    let mut constructions_completed = 0;
    let mut owners = HashMap::new();
    let mut powers = HashSet::new();
    for &i in &list.registered {
        let o = &list.objects[i];
        if o.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        let who = owner(ctx, o);
        owners.insert(o.id, who);
        if who == frame.human
            && o.modules
                .iter()
                .any(|m| matches!(m.state, ModuleState::SpecialPower(_)))
        {
            powers.insert(o.id);
        }
        if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
            building.insert(o.id);
            continue;
        }
        if loaders.building.contains(&o.id) {
            constructions_completed += 1;
        }
        if loaders.building.contains(&o.id)
            && list
                .find(o.builder)
                .is_some_and(|d| owner(ctx, &list.objects[d]) == frame.human)
        {
            let thing = &ctx.things.templates[o.template];
            let name = loaders
                .text
                .fetch_raw(&thing.display_name)
                .unwrap_or_else(|| {
                    let format = loaders.text.fetch_shown(b"INI:MissingDisplayName");
                    format.replacen("%s", &String::from_utf8_lossy(&thing.name), 1)
                });
            built.push((name, [o.position[0], o.position[1]]));
        }
    }
    loaders.building = building;
    let local = ctx.players.players.get(frame.human);
    let ui_marks = loaders.ui_watch.marks(crate::ui_marks::UiState {
        sciences: ctx
            .players
            .players
            .iter()
            .map(|p| p.sciences.len())
            .collect(),
        owners,
        upgrades: local.map_or((0, 0), |p| (p.upgrades_in_progress, p.upgrades_completed)),
        powers,
        constructions_completed,
    });
    // `VictoryConditions::update` tells a defeat only when it comes after
    // frame 1 (`getFrame() > 1`); this frame's state is the update of the
    // frame before it. A defeat already there when the client first looks
    // (a loaded game) was told before.
    let now_defeated: Vec<usize> = (0..ctx.players.player_count)
        .filter(|&i| ctx.players.is_defeated.get(i).copied().unwrap_or(false))
        .collect();
    let defeated = told_defeats(&mut loaders.defeat_untold, &now_defeated, ctx.frame)
        .into_iter()
        .map(|i| (i, player_name(names, i)))
        .collect();
    let score_screen = if outcome.is_some() || exited {
        let (images, text) = (&mut loaders.images, &loaders.text);
        let replay = loaders.replay_selection.is_some();
        loaders
            .score_screen
            .get_or_insert_with(|| {
                score::ScoreScreen::load(fs, images, text).map(|mut s| {
                    s.replay = replay;
                    Arc::new(s)
                })
            })
            .clone()
    } else {
        None
    };
    let scores = if score_screen.is_some() {
        let only = loaders.campaign.then_some(frame.human);
        score_rows(ctx, names, only, &mut loaders.images, fs)
    } else {
        Vec::new()
    };
    let advice = if score_screen.is_some() {
        let local = loaders.local_player.unwrap_or(frame.human);
        let listed = scores.iter().any(|r| r.player == local);
        loaders
            .advice
            .get_or_insert_with(|| academy_advice(ctx, local, listed, &loaders.text))
            .clone()
    } else {
        Vec::new()
    };
    Snapshot {
        home,
        hero,
        team_views,
        drawables,
        last_radar_event: None,
        radar: Vec::new(),
        // The frame's `ViewShake`s; the caller stamps them with its tick.
        script: loaders
            .scene
            .take_shakes()
            .into_iter()
            .map(|(at, kind)| {
                let at = Some([at[0], at[1]]);
                (0, script_ui::ScriptEvent::Shake { at, kind })
            })
            .collect(),
        script_ticks: Vec::new(),
        camera: None,
        counters: list.scripts.as_ref().map_or(Vec::new(), |s| {
            s.counters
                .iter()
                .map(|c| (c.name.clone(), c.value))
                .collect()
        }),
        rank_points,
        waypoints,
        rallies,
        path_models,
        defeated,
        laser: loaders.scene.laser_spot(),
        generals,
        built,
        ui_marks,
        messages: Vec::new(),
        diplomacy: diplomacy_rows(ctx, names, &loaders.slots, &loaders.text),
        events: Vec::new(),
        hint: Hint::Nothing,
        has_radar,
        radar_forced: observer_bar,
        observer,
        observer_portrait,
        radar_shroud: loaders
            .radar_shroud
            .update(list, frame.human, play_extent(frame.height_map)),
        radar_overlay: {
            // `W3DRadar::draw` rebuilds the overlay once every
            // `OVERLAY_REFRESH_RATE` (6) client frames. The client's frame
            // count runs ahead of the logic's by the frames drawn before
            // the game; one ahead matches the retail shots' stealth
            // twinkle.
            let refresh = (ctx.frame + 1) / 6;
            if loaders
                .radar_overlay
                .as_ref()
                .is_none_or(|(at, _)| *at != refresh)
            {
                let mut blips = Vec::new();
                for l in &mut radar_blips {
                    l.sort_by_key(|(p, id, _)| (*p, *id));
                    blips.extend(l.iter().map(|(_, _, b)| *b));
                }
                let texture = radar::overlay(&blips, play_extent(frame.height_map));
                loaders.radar_overlay = Some((refresh, texture));
            }
            loaders
                .radar_overlay
                .as_ref()
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| radar::overlay(&[], [1.0; 2]))
        },
        outcome,
        end_screen,
        frame: frame.ctx.frame,
        drawn,
        objects,
        selected,
        computer,
        bar,
        veterancy_icons,
        ammo_icons,
        pip_icons,
        tip: None,
        money,
        power,
        power_bar,
        chrome,
        idle_workers,
        superweapons,
        floating,
        anims: loaders.anims.clone(),
        score_screen,
        exited,
        scores,
        advice,
        placement,
    }
}

/// The local player's client-side academy records since the last frame.
/// `recordDoubleClickAttackMoveOrderGiven` needs `m_doubleClickAttackMove`,
/// off by default and not offered by the port, so it never records.
#[derive(Debug, Clone, Copy, Default)]
struct AcademyClient {
    drag_selections: u32,
}

/// Adds the client's academy records to the local player's stats, which
/// the original keeps on the logic's player object (no CRC reads them).
fn take_academy_client(shared: &Shared, frame: &mut LiveFrame<'_, '_>) {
    let client = std::mem::take(&mut *lock(&shared.academy_client));
    if let Some(p) = frame.ctx.players.players.get_mut(frame.human) {
        let a = &mut p.academy;
        a.drag_select_units = a.drag_select_units.wrapping_add(client.drag_selections);
    }
}

/// `populatePlayerInfo`'s academy block for the local player: in a
/// skirmish or an internet game, its `calculateAcademyAdvice` tips, each
/// fetched (`"\n\n"` and the label's text); otherwise none, the list left
/// empty. The draws are `GameClientRandomValue`'s, from the client's own
/// generator.
fn academy_advice(
    ctx: &NewObjectContext<'_>,
    local: usize,
    listed: bool,
    text: &generals::Text,
) -> Vec<String> {
    use iron_dunes_logic::academy::{client_random_value, AdviceContext};
    use iron_dunes_logic::player::GameMode;
    if !listed
        || !matches!(
            ctx.players.game_mode,
            GameMode::Skirmish | GameMode::Internet
        )
    {
        return Vec::new();
    }
    let Some(player) = ctx.players.players.get(local) else {
        return Vec::new();
    };
    let neutral_vehicles_sniped = ctx
        .players
        .players
        .first()
        .map_or(0, |n| n.academy.vehicles_sniped);
    let advice = AdviceContext {
        now: ctx.frame,
        // `m_useAlternateMouse`: the port has only the default interface.
        alternate_mouse: false,
        local_mines: player.academy.mines,
        neutral_vehicles_sniped,
    };
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x2545_f491, |d| d.as_nanos() as u64);
    let mut rand = |lo: i32, hi: i32| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        client_random_value((seed >> 32) as u32, lo, hi)
    };
    player
        .academy
        .calculate_advice(&advice, &mut rand)
        .unwrap_or_default()
        .into_iter()
        .map(|label| format!("\n\n{}", text.fetch_shown(label.as_bytes())))
        .collect()
}

/// `getPlayerDisplayName` as a retail skirmish sets it from its slots
/// (`GameSlot::setState`): the human's `SkirmishPreferences::getUserName`,
/// which without a `Skirmish.ini` is the machine's name
/// (`IPEnumeration::getMachineName`), and the computer's `GUI:EasyAI`,
/// `GUI:MediumAI` or `GUI:HardAI` (a negative `difficulty`: the shell's
/// game, whose slots name every computer). Other players keep their own.
fn player_names(
    ctx: &NewObjectContext<'_>,
    human: usize,
    computer: usize,
    difficulty: i32,
    text: &generals::Text,
) -> Vec<String> {
    ctx.players
        .players
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == human {
                machine_name().unwrap_or_else(|| String::from_utf16_lossy(&p.display_name))
            } else if i == computer && difficulty >= 0 {
                let label: &[u8] = match difficulty {
                    0 => b"GUI:EasyAI",
                    2 => b"GUI:HardAI",
                    _ => b"GUI:MediumAI",
                };
                text.fetch_shown(label)
            } else {
                String::from_utf16_lossy(&p.display_name)
            }
        })
        .collect()
}

/// `gethostname`, trimmed; `None` when it is empty or unreadable.
pub(crate) fn machine_name() -> Option<String> {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())?;
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The defeated players `VictoryConditions::update` has told of, seen on
/// the snapshot of `frame` (the state the update of `frame - 1` left).
/// `untold` keeps the defeats it never tells: one on frame 1 or before,
/// and those already there when the client first looked.
fn told_defeats(untold: &mut Option<Vec<usize>>, defeated: &[usize], frame: u32) -> Vec<usize> {
    let untold = untold.get_or_insert_with(|| defeated.to_vec());
    for &i in defeated {
        if !untold.contains(&i) && frame.saturating_sub(1) <= 1 {
            untold.push(i);
        }
    }
    defeated
        .iter()
        .copied()
        .filter(|i| !untold.contains(i))
        .collect()
}

fn player_name(names: &[String], player: usize) -> String {
    names.get(player).cloned().unwrap_or_default()
}

/// `PopulateInGameDiplomacyPopup`: a row per occupied slot, its player
/// found by its `player<n>` name key. Every slot of a replay or a skirmish
/// is in the game (`isInGame`: a computer, or the skirmish's human).
fn diplomacy_rows(
    ctx: &NewObjectContext<'_>,
    names: &[String],
    slots: &[iron_dunes_formats::game_info::GameSlot],
    text: &generals::Text,
) -> Vec<diplomacy::Row> {
    let mut rows = Vec::new();
    for (slot_num, slot) in slots.iter().enumerate().take(diplomacy::MAX_SLOTS) {
        if !slot.is_occupied() {
            continue;
        }
        let wanted = format!("player{slot_num}");
        let Some((index, p)) = ctx
            .players
            .players
            .iter()
            .enumerate()
            .take(ctx.players.player_count)
            .find(|(_, p)| ctx.name_keys.key_to_name(p.name_key) == Some(wanted.as_bytes()))
        else {
            continue;
        };
        let alive = !ctx.players.is_defeated.get(index).copied().unwrap_or(false);
        let side = if slot.orig_player_template
            == iron_dunes_formats::game_info::PLAYERTEMPLATE_OBSERVER
        {
            text.fetch_shown(b"GUI:Observer")
        } else if slot.player_template < 0 && p.template.is_none() {
            text.fetch_shown(b"GUI:Random")
        } else {
            p.template
                .and_then(|t| ctx.player_templates.templates.get(t))
                .and_then(|t| t.display_name.as_deref())
                .map(|l| text.fetch_shown(l))
                .unwrap_or_default()
        };
        let team = if slot.is_ai() && slot.team_number == -1 {
            text.fetch_shown(b"Team:AI")
        } else {
            text.fetch_shown(format!("Team:{}", slot.team_number + 1).as_bytes())
        };
        let (status, status_colour) = if alive {
            ("GUI:PlayerAlive", diplomacy::ALIVE)
        } else if p.observer {
            ("GUI:PlayerObserver", diplomacy::OBSERVER)
        } else {
            ("GUI:PlayerDead", diplomacy::DEAD)
        };
        let c = p.color;
        rows.push(diplomacy::Row {
            name: player_name(names, index),
            side,
            team,
            colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255],
            status: text.fetch_shown(status.as_bytes()),
            status_colour,
        });
    }
    rows
}

/// `grabMultiPlayerInfo`'s players: each `player<n>` slot's score, name,
/// colour and side icon, and `populatePlayerInfo`'s counts. The slot is
/// found by its name key (`findPlayerWithNameKey`), which keeps the slot's
/// name after a computer's `m_playerName` becomes its qualified skirmish
/// side (`Player::initFromDict`); the key is read back, not made, so the
/// logic's name keys are left alone.
fn score_rows(
    ctx: &NewObjectContext<'_>,
    names: &[String],
    only: Option<usize>,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Vec<score::Row> {
    let mut rows = Vec::new();
    for slot in 0..score::MAX_SLOTS {
        let wanted = format!("player{slot}");
        let found = match only {
            // `grabSinglePlayerInfo`: the local player alone, first.
            Some(local) => ctx
                .players
                .players
                .get(local)
                .filter(|_| slot == 0)
                .map(|p| (local, p)),
            None => ctx
                .players
                .players
                .iter()
                .enumerate()
                .take(ctx.players.player_count)
                .find(|(_, p)| ctx.name_keys.key_to_name(p.name_key) == Some(wanted.as_bytes())),
        };
        let Some((index, p)) = found else {
            continue;
        };
        let k = &p.score_keeper;
        let side_icon = p
            .template
            .and_then(|t| ctx.player_templates.templates.get(t))
            .and_then(|t| images.find(fs, &t.side_icon_image));
        let c = p.color;
        rows.push(score::Row {
            slot,
            player: index,
            name: player_name(names, index),
            colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8],
            observer: p.observer,
            score: k.calculate_score(p.money_earned),
            values: [
                k.total_units_built,
                k.total_units_lost,
                k.total_units_destroyed(),
                k.total_buildings_built,
                k.total_buildings_lost,
                k.total_buildings_destroyed(),
                p.money_earned,
            ],
            side_icon,
        });
    }
    rows
}

/// The kinds `icon_conditions` reads.
pub(crate) struct IconKinds {
    pub(crate) structure: bool,
    pub(crate) vehicle: bool,
    pub(crate) huge_vehicle: bool,
    pub(crate) no_heal_icon: bool,
    pub(crate) own: bool,
}

/// `Drawable::drawHealing` .. `drawDisabled`'s view of the object.
pub(crate) fn icon_conditions(
    o: &Object,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    kinds: IconKinds,
) -> anim2d::Conditions {
    let bit = |names: &[&str], name: &str| {
        names
            .iter()
            .position(|n| *n == name)
            .map_or(0, |i| 1u32 << i)
    };
    let last_healing = match o.body.map(|m| &o.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => body.last_healing_timestamp,
        _ => 0,
    };
    let healing = anim2d::healing_shown(
        iron_dunes_logic::body::health(o),
        iron_dunes_logic::body::max_health(o),
        ctx.frame,
        last_healing,
    );
    // `StickyBombUpdate::getTargetObject`, and its `m_dieFrame`.
    let sticky_bomb = o.modules.iter().find_map(|m| match &m.state {
        ModuleState::StickyBomb {
            target, die_frame, ..
        } if list.find(*target).is_some() => Some(*die_frame),
        _ => None,
    });
    let bonus = o.weapon_bonus_condition;
    let enthusiastic = bit(&WEAPON_BONUS_NAMES, "ENTHUSIASTIC");
    let subliminal = bit(&WEAPON_BONUS_NAMES, "SUBLIMINAL");
    // `DISABLED_HACKED`, `_EMP`, `_PARALYZED`, `_UNDERPOWERED` and
    // `_SUBDUED`, as `DisabledType` numbers them.
    let disabled = [1, 2, 4, 6, 10].iter().fold(0u32, |m, i| m | 1 << i);
    anim2d::Conditions {
        structure: kinds.structure,
        vehicle: kinds.vehicle,
        huge_vehicle: kinds.huge_vehicle,
        no_heal_icon: kinds.no_heal_icon || o.status & OBJECT_STATUS_SOLD != 0,
        healing,
        car_bomb: kinds.own && o.weapon_set_flags & bit(&WEAPON_SET_NAMES, "CARBOMB") != 0,
        sticky_bomb,
        enthusiastic: (bonus & enthusiastic != 0).then_some(bonus & subliminal != 0),
        disabled: o.disabled_mask & disabled != 0,
    }
}

/// `findCommandCenterOrMostExpensiveBuilding` over the human's objects:
/// the (last) command center, else the structure that costs the most to
/// build (`calcCostToBuild`), the first of equals.
fn command_center_view(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    human: usize,
) -> Option<[f32; 2]> {
    let command_center = kind_bit("COMMANDCENTER");
    let structure = kind_bit("STRUCTURE");
    let (mut found, mut is_cc, mut best, mut at) = (false, false, -1, [0.0; 2]);
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0 || owner(ctx, o) != human {
            continue;
        }
        let kind = ctx.things.templates[o.template].kind_of;
        if kind & command_center != 0 {
            is_cc = true;
            at = [o.position[0], o.position[1]];
        } else if !is_cc {
            if kind & structure == 0 {
                continue;
            }
            let (template, position) = (o.template, o.position);
            let cost = iron_dunes_logic::client::cost_to_build(ctx, human, template);
            if cost > best {
                best = cost;
                at = [position[0], position[1]];
            }
        }
        found = true;
    }
    found.then_some(at)
}

/// The client's drawable list: one drawable an object, made with it and
/// prepended (`friend_createDrawable`), so newest (highest id) first.
/// Drawables without objects are not modelled.
fn drawable_list(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    human: usize,
) -> Vec<input::DrawableRef> {
    let immobile = kind_bit("IMMOBILE");
    let no_select = kind_bit("NO_SELECT");
    let dozer = kind_bit("DOZER");
    let mut out: Vec<input::DrawableRef> = list
        .registered
        .iter()
        .map(|&i| &list.objects[i])
        .filter(|o| o.status & OBJECT_STATUS_DESTROYED == 0)
        .map(|o| {
            let kind = ctx.things.templates[o.template].kind_of;
            input::DrawableRef {
                id: o.id,
                position: o.position,
                own: owner(ctx, o) == human,
                mobile: kind & immobile == 0 && o.disabled_mask == 0,
                contained: o.contained_by.is_some(),
                no_select: kind & no_select != 0,
                dozer: kind & dozer != 0,
            }
        })
        .collect();
    out.sort_unstable_by_key(|d| std::cmp::Reverse(d.id));
    out
}

/// One entry of `InGameUI::m_idleWorkers`.
#[derive(Clone, Copy)]
struct IdleWorker {
    id: ObjectId,
    /// The dozer, or what contains it (`selectNextIdleWorker`).
    select: ObjectId,
    position: Vec3,
}

/// `iNeedAHero`: the human's first `KINDOF_HERO`, or what contains it.
fn hero_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    human: usize,
) -> Option<(ObjectId, Vec3)> {
    let hero = kind_bit("HERO");
    let index = list.registered.iter().copied().find(|&i| {
        let o = &list.objects[i];
        o.status & OBJECT_STATUS_DESTROYED == 0
            && owner(ctx, o) == human
            && ctx.things.templates[o.template].kind_of & hero != 0
    })?;
    let o = &list.objects[index];
    let shown = o.contained_by.unwrap_or(index);
    let s = &list.objects[shown];
    Some((s.id, s.position))
}

/// Hands the window a snapshot with the models and textures it needs.
fn publish(shared: &Shared, loaders: &mut Loaders, mut shot: Snapshot) {
    let mut status = lock(&shared.status);
    // A snapshot the window has not taken keeps its click events.
    if let Some(mut old) = status.latest.take() {
        old.events.append(&mut shot.events);
        shot.events = old.events;
        old.script.append(&mut shot.script);
        shot.script = old.script;
        old.script_ticks.append(&mut shot.script_ticks);
        shot.script_ticks = old.script_ticks;
        shot.camera = shot.camera.or(old.camera);
        old.built.append(&mut shot.built);
        shot.built = old.built;
        shot.ui_marks += old.ui_marks;
        old.messages.append(&mut shot.messages);
        shot.messages = old.messages;
        old.radar.append(&mut shot.radar);
        shot.radar = old.radar;
    }
    status
        .new_textures
        .append(&mut loaders.library.new_textures);
    status.new_models.append(&mut loaders.library.new_models);
    status
        .new_hud_textures
        .append(&mut loaders.images.new_textures);
    status.latest = Some(shot);
}

/// Whether the quit menu asked for a restart, clearing the request and the
/// ended game's state (`clearGameData(FALSE)`: no score screen).
fn take_restart(shared: &Shared) -> bool {
    let mut control = lock(&shared.control);
    if !control.restart || control.quit {
        return false;
    }
    control.restart = false;
    control.paused = false;
    control.exit = false;
    control.leave = false;
    drop(control);
    *lock(&shared.status) = Status::default();
    lock(&shared.orders).clear();
    lock(&shared.clicks).clear();
    *lock(&shared.human) = None;
    true
}

/// The score screen's `ButtonContinue` asked for the next (or the same)
/// mission: the ended game's state goes as a restart's does.
fn take_next_campaign(shared: &Shared) -> Option<CampaignGame> {
    if lock(&shared.control).quit {
        return None;
    }
    let next = lock(&shared.next_campaign).take()?;
    lock(&shared.control).restart = true;
    take_restart(shared).then_some(next)
}

/// [`run_logic`], then for a single player game each mission the score
/// screen continues to, and the quit menu's restarts of it; the
/// summaries joined.
fn run_chain(
    args: &mut PlayArgs,
    shared: &Shared,
    proxy: &EventLoopProxy<()>,
) -> io::Result<String> {
    let mut played = Vec::new();
    loop {
        let result = run_logic(args, shared, proxy);
        args.resume = None;
        *lock(&shared.save_description) = None;
        played.push(result?);
        // `loadGame`: the saved game's start, resumed.
        let load = lock(&shared.load_request).take();
        if let Some((start, save)) = load {
            take_restart(shared);
            start_game(args, start);
            args.resume = Some(save);
            continue;
        }
        if let Some(next) = take_next_campaign(shared) {
            args.campaign = Some(next);
            continue;
        }
        if args.campaign.is_some() && take_restart(shared) {
            continue;
        }
        return Ok(played.join("\n"));
    }
}

/// The frames `IRON_DUNES_DEBUG_SAVELOAD` compares after its save.
const DEBUG_SAVE_LOAD_FRAMES: u32 = 300;

/// The logic CRC, as the replay check computes it.
fn logic_crc_of(frame: &LiveFrame<'_, '_>) -> u32 {
    let list = &*frame.list;
    iron_dunes_logic::logic_crc::logic_crc(
        list,
        frame.ctx.weapons,
        frame.ctx.random,
        frame.ctx.players,
        frame.ctx.ai_data,
        &[],
        &mut |crc| iron_dunes_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
    )
}

/// `IRON_DUNES_DEBUG_SAVELOAD=<frame>`: the game saves itself before that
/// frame, runs on [`DEBUG_SAVE_LOAD_FRAMES`] frames, then loads the save
/// and checks that the resumed game has the same logic CRC each of those
/// frames; then the program ends. True when the game is to stop here.
fn debug_save_load_step(
    at: u32,
    frame: &mut LiveFrame<'_, '_>,
    shared: &Shared,
    start: &crate::save_play::GameStart,
    view: Option<iron_dunes_tools::save_game::TacticalView>,
    resumed: bool,
) -> io::Result<bool> {
    let f = frame.ctx.frame;
    if f < at {
        return Ok(false);
    }
    let file = std::env::temp_dir().join("iron-dunes-debug.sav");
    let end = at + DEBUG_SAVE_LOAD_FRAMES;
    if !resumed {
        if f == at {
            let context = crate::save_play::SaveContext {
                start,
                map_name: frame.map_name,
                map_bytes: frame.map_file,
                campaign: None,
            };
            let save = crate::save_play::make_save(frame, &context, view, "debug")?;
            std::fs::write(&file, save.write()?)?;
            eprintln!("saveload: saved {} before frame {f}", file.display());
        }
        if f < end {
            let crc = logic_crc_of(frame);
            lock(&shared.debug_crcs).push((f, crc));
            return Ok(false);
        }
        let (start, save) = crate::save_play::load(&file)?;
        *lock(&shared.load_request) = Some((start, Box::new(save)));
        lock(&shared.control).restart = true;
        return Ok(true);
    }
    if f < end {
        let crc = logic_crc_of(frame);
        let expected = lock(&shared.debug_crcs)
            .iter()
            .find(|(g, _)| *g == f)
            .map(|&(_, c)| c);
        if expected != Some(crc) {
            eprintln!("saveload: frame {f}: CRC {crc:08X}, the saved game's {expected:08X?}");
            lock(&shared.control).quit = true;
            return Ok(true);
        }
        return Ok(false);
    }
    eprintln!("saveload: the resumed game matched {DEBUG_SAVE_LOAD_FRAMES} frames from frame {at}");
    let _ = std::fs::remove_file(&file);
    lock(&shared.control).quit = true;
    Ok(true)
}

/// `View::xfer`'s camera: its angle and the point it looks at, on the
/// ground.
fn tactical_view(view: &script_ui::LogicView) -> iron_dunes_tools::save_game::TacticalView {
    let c = &view.camera;
    iron_dunes_tools::save_game::TacticalView {
        angle: c.angle,
        position: [c.pos[0], c.pos[1], c.ground],
    }
}

/// What `args` starts, for a save's start block.
fn game_start(args: &PlayArgs) -> crate::save_play::GameStart {
    use crate::save_play::{CommandGame, GameStart};
    match (&args.campaign, &args.skirmish) {
        (Some(c), _) => GameStart::Campaign(c.clone()),
        (None, Some(s)) => GameStart::Skirmish(s.clone()),
        (None, None) => GameStart::Command(CommandGame {
            map: args.map.clone(),
            faction: args.faction.clone(),
            ai_faction: args.ai_faction.clone(),
            difficulty: args.difficulty,
            seed: args.seed,
            opponents: args.opponents,
            setup: args.game_setup.clone(),
        }),
    }
}

/// `args` set to start a loaded save's game.
fn start_game(args: &mut PlayArgs, start: crate::save_play::GameStart) {
    use crate::save_play::GameStart;
    match start {
        GameStart::Campaign(c) => {
            args.campaign = Some(c);
            args.skirmish = None;
        }
        GameStart::Skirmish(s) => {
            args.campaign = None;
            args.skirmish = Some(s);
        }
        GameStart::Command(c) => {
            args.campaign = None;
            args.skirmish = None;
            args.map = c.map;
            args.faction = c.faction;
            args.ai_faction = c.ai_faction;
            args.difficulty = c.difficulty;
            args.seed = c.seed;
            args.opponents = c.opponents;
            args.game_setup = c.setup;
        }
    }
}

/// `setEditDescription`: a campaign's name and mission number, else the
/// map's file name without its extension.
fn save_description(
    args: &PlayArgs,
    fs: &mut FileSystem,
    text: &generals::Text,
    map: &[u8],
) -> String {
    if let Some(game) = &args.campaign {
        let campaigns = crate::campaign::Campaigns::load(fs);
        if let Some(c) = campaigns.campaign(game) {
            return format!(
                "{} {}",
                text.fetch_shown(&c.campaign_name_label),
                game.mission + 1
            );
        }
    }
    let leaf = map.rsplit(|&b| b == b'\\').next().unwrap_or(map);
    let leaf = String::from_utf8_lossy(leaf).into_owned();
    match leaf.len().checked_sub(4) {
        Some(n) if leaf.as_bytes()[n] == b'.' => leaf[..n].to_owned(),
        _ => leaf,
    }
}

/// The ended game waits for its score screen to be left (or a quit).
fn wait_to_leave(shared: &Shared) {
    loop {
        let control = lock(&shared.control);
        if control.quit || control.leave || control.restart {
            break;
        }
        drop(control);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `MultiplayerSettings`' colours (`Multiplayer.ini`), in their order.
fn multiplayer_colours(fs: &mut FileSystem) -> Vec<u32> {
    let mut data = iron_dunes_data::GameData::default();
    let mut bytes = Vec::new();
    if matches!(
        fs.copy(b"Data\\INI\\Multiplayer.ini", &mut bytes),
        Ok(Some(_))
    ) {
        let _ = data.load_ini(&bytes, iron_dunes_formats::ini::LoadType::Overwrite, None);
    }
    data.multiplayer.colors.iter().map(|c| c.color).collect()
}

/// `TheSkirmishGameInfo` once the game has started: `startNewGame`'s
/// `populateRandomSideAndColor` and `populateRandomStartPosition` replaced
/// each random side, colour and start spot in its slots, which is what
/// `restartMissionMenu` starts again from. They are read back from the
/// players the slots became. The restart reseeds with `InitRandom(0)`.
fn resolved_game(
    game: &SkirmishGame,
    frame: &mut LiveFrame<'_, '_>,
    colours: &[u32],
) -> SkirmishGame {
    let mut resolved = game.clone();
    for (index, slot) in resolved.game_info.slots.iter_mut().enumerate() {
        if !slot.is_occupied() {
            continue;
        }
        let key = frame
            .ctx
            .name_keys
            .name_to_key(format!("player{index}").as_bytes());
        let Some(p) = frame.ctx.players.find_player_with_name_key(key) else {
            continue;
        };
        let player = &frame.ctx.players.players[p];
        if let Some(template) = player.template {
            slot.player_template = template as i32;
        }
        slot.start_pos = player.mp_start_index;
        if let Some(c) = colours
            .iter()
            .position(|&c| c | 0xff00_0000 == player.color)
        {
            slot.color = c as i32;
        }
    }
    resolved.game_info.seed = 0;
    resolved
}

fn run_logic(args: &PlayArgs, shared: &Shared, proxy: &EventLoopProxy<()>) -> io::Result<String> {
    let paths = InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    // A user map's own files (`map.ini`, textures) resolve from the user
    // data's `Maps`.
    if let Some(root) = iron_dunes_tools::lan_replay::user_data_dir() {
        fs.set_user_data_root(root);
    }
    let camera = play_camera_defaults(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            map: args.map.clone(),
            seed: args.seed,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: args.faction.clone(),
            difficulty: None,
        },
        computer: Seat {
            faction: args.ai_faction.clone(),
            difficulty: Some(args.difficulty),
        },
    };
    let mut library = ModelLibrary::new();
    let scene = PlayScene::new(&mut fs, &mut library);
    let mut images = ImageLoader::new(&mut fs);
    let anims = Arc::new(anim2d::Library::new(images.animations(&mut fs)));
    let mut loaders = Loaders {
        library,
        images,
        anims,
        difficulty: args.difficulty,
        names: None,
        score_screen: None,
        advice: None,
        scene,
        text: generals::Text::load(&mut fs),
        end_screens: HashMap::new(),
        ammo_place: icons::AmmoPipPlace::load(&mut fs),
        power_bar: None,
        chrome: None,
        replay_selection: args
            .replay
            .as_ref()
            .filter(|_| !args.replay_selects)
            .map(|_| None),
        client_selects: args
            .replay
            .as_ref()
            .filter(|_| args.replay_selects)
            .map(|_| (0, None)),
        defeat_untold: None,
        idle_workers: Vec::new(),
        superweapons: crate::superweapons::Superweapons::new(),
        superweapon_eva: Vec::new(),
        radius_cursors: crate::radius_cursor::load(&mut fs),
        radius_textures: HashMap::new(),
        floating: None,
        floating_frame: None,
        selection_flash: crate::watch3d::play_selection_flash(&mut fs),
        flashes: HashMap::new(),
        was_selected: HashSet::new(),
        campaign: args.campaign.is_some(),
        radar_shroud: radar::RadarShroudState::default(),
        radar_overlay: None,
        slots: Vec::new(),
        building: HashSet::new(),
        ui_watch: Default::default(),
        local_player: None,
        observer: crate::observer::Builder::new(),
        chrome_observer: false,
    };
    *lock(&shared.campaign) = args.campaign.clone();
    if args.campaign.is_some() {
        // The quit menu restarts a mission from its own game.
        *lock(&shared.restart_game) = None;
    }
    let mut audio = PlayAudio::start(
        &paths,
        args.audio,
        args.audio_wav.clone(),
        args.music,
        shared.voices.clone(),
    );
    let mut have_map = false;
    // `IRON_DUNES_UI_DUMP`: the interface state, for comparing clients.
    let mut ui_dump = ui_dump::UiDump::from_env()?;
    let mut radar_watch = (
        crate::audio::eva::Watch::default(),
        crate::audio::eva::Eva::new(Default::default()),
        iron_dunes_data::audio::MiscAudio::default(),
    );
    // A loaded save's logic, loaded at the first frame; or an older save's
    // journal, run to its frame with the client's answers given again.
    let start = game_start(args);
    let saved = args.resume.clone();
    let mut resume = saved
        .as_ref()
        .and_then(|s| s.journal.clone())
        .map(iron_dunes_tools::save_game::Resume::new);
    let journal = resume
        .as_ref()
        .map(iron_dunes_tools::save_game::JournalState::resumed);
    let mut pending_load = saved.as_ref().filter(|s| s.journal.is_none());
    if let Some(r) = &resume {
        eprintln!("load: running the save's journal to frame {}", r.frame());
    }
    let debug_save_load = std::env::var("IRON_DUNES_DEBUG_SAVELOAD")
        .ok()
        .and_then(|f| f.parse::<u32>().ok());
    // The scripts' `TheTacticalView`, and the client updates so far.
    let mut view: Option<Rc<RefCell<script_ui::LogicView>>> = None;
    let mut tick: u64 = 0;
    let mut decided: Option<u32> = None;
    let mut due = Instant::now();
    // The game script's world steps, for this thread to apply.
    let mut world_script: Vec<(u32, world_steps::WorldStep)> = args
        .game_script
        .iter()
        .filter_map(|s| match &s.step {
            ShellStep::World(w) => Some((s.frame, w.clone())),
            _ => None,
        })
        .collect();
    world_script.sort_by_key(|(f, _)| *f);
    // World steps change the logic outside the command stream: a replay or
    // LAN game would desync, so they are local test fixtures only.
    if !world_script.is_empty() && (args.lan.is_some() || args.replay.is_some()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "game-script world steps (place, fire, move, kill, bases) only run in a local game, not a replay or LAN game",
        ));
    }
    let mut world = world_steps::World::default();
    // The shell's game names its computers by their slots; the command
    // line's one computer is named by its difficulty.
    if args.skirmish.is_some() {
        loaders.difficulty = -1;
    }
    // The multiplayer colours, to name each player's resolved colour.
    let colours = if args.skirmish.is_some() {
        multiplayer_colours(&mut fs)
    } else {
        Vec::new()
    };
    // `RecorderClass::stopPlayback`: once the recording's last command is
    // played, `MSG_CLEAR_GAME_DATA` ends the game on its score screen.
    let replay = args.replay.as_ref().and_then(|path| {
        let bytes = std::fs::read(path).ok()?;
        iron_dunes_formats::replay::parse_replay(&bytes).ok()
    });
    let replay_end = replay
        .as_ref()
        .and_then(|r| r.commands.iter().map(|c| c.frame).max());
    // `TheGameInfo`: the recording's, or the shell's skirmish.
    if let Some(info) = replay.as_ref().and_then(|r| r.header.game_info.as_ref()) {
        loaders.slots = info.slots.to_vec();
    } else if let Some(game) = &args.skirmish {
        loaders.slots = game.game_info.slots.to_vec();
    }
    drop(replay);
    let mut on_frame = |frame: &mut LiveFrame<'_, '_>| {
        // `--replay-observer`: playback's local player is `ReplayObserver`.
        if args.replay_observer {
            if let Some(observer) = replay_observer(frame.ctx) {
                frame.human = observer;
            }
        }
        // A LAN desync recovery replaced the logic: rebuild the client's
        // state derived from the old one, as retail's load rebuilds the
        // client from the logic (the drawables come from the logic anew
        // every frame).
        if crate::setup::lan_shell::take_resynced() {
            loaders.scene = PlayScene::new(&mut fs, &mut loaders.library);
            loaders
                .scene
                .load_water_tracks(&mut fs, &mut loaders.library, frame.map_name);
            loaders.flashes.clear();
            loaders.was_selected.clear();
        }
        if !have_map {
            have_map = true;
            if let Some(game) = &args.skirmish {
                *lock(&shared.restart_game) = Some(resolved_game(game, frame, &colours));
            }
            let started = Instant::now();
            let map = build_map(frame, &mut fs, &mut loaders.library, camera);
            loaders
                .scene
                .load_water_tracks(&mut fs, &mut loaders.library, frame.map_name);
            {
                use iron_dunes_tools::load_progress::{stage, update};
                // The terrain and the models it needs are the preload; the
                // start camera comes with them.
                update(stage::POST_PRELOAD_ASSETS);
                update(stage::POST_STARTING_CAMERA);
                update(stage::POST_STARTING_CAMERA_2);
                update(stage::END);
            }
            // The camera the window starts the map with.
            let start = script_ui::ViewPose {
                target: map.start,
                yaw: map.camera[1].to_radians(),
                ground: map.ground,
                height: map.camera[3],
                fx_pitch: 1.0,
            };
            let logic_view = Rc::new(RefCell::new(script_ui::LogicView::new(
                map.grid.clone(),
                camera[4],
                camera[3],
                start,
            )));
            logic_view.borrow_mut().partition_cell = frame.list.partition.cell_size;
            view = Some(logic_view.clone());
            eprintln!(
                "terrain: {} cells ({:.1}s); you are player {}, the computer {}",
                map.mesh.indices.len() / 6,
                started.elapsed().as_secs_f32(),
                frame.human,
                frame.computer
            );
            *lock(&shared.human) = Some(frame.human);
            // The window takes the scripts' client actions, and the view
            // their camera; while an older save's journal runs, its
            // answers are the journal's.
            if args.replay_selects {
                frame.list.selections.client_log = Some(Vec::new());
            }
            if let Some(scripts) = frame.list.scripts.as_mut() {
                scripts.client_actions = Some(Vec::new());
                scripts.view = Some(match &journal {
                    Some(journal) => {
                        let journaled = iron_dunes_tools::save_game::JournalView {
                            inner: ViewHook(logic_view),
                            state: journal.clone(),
                        };
                        ViewHook(Rc::new(RefCell::new(journaled)))
                    }
                    None => ViewHook(logic_view),
                });
            }
            *lock(&shared.no_save_quit) = args.replay.is_some() || args.lan.is_some();
            *lock(&shared.replay_playback) = args.replay.is_some();
            *lock(&shared.save_description) = Some(save_description(
                args,
                &mut fs,
                &loaders.text,
                frame.map_name,
            ));
            if args.audio_wav.is_some() {
                eprintln!("audio: the recording starts at frame {}", frame.ctx.frame);
            }
            // The sounds the human hears: their shroud, their players'
            // filters and their EVA.
            if let Some(audio) = &mut audio {
                audio.set_local_player(Some(frame.human));
            }
            {
                // The roads' textures go up before the roads.
                let mut status = lock(&shared.status);
                status
                    .new_textures
                    .append(&mut loaders.library.new_textures);
                status.map = Some(map);
            }
            let _ = proxy.send_event(());
            due = Instant::now();
        }
        // `GameState::loadGame`: the save's logic loaded into the game just
        // started, which then runs the saved frame next; the window draws
        // the loaded objects from the next frame, and the camera stands
        // where the save's `CHUNK_TacticalView` has it.
        if let Some(save) = pending_load.take() {
            let started_at = frame.ctx.frame;
            iron_dunes_tools::save_game::load_logic(frame, save)?;
            if let (Some(v), Some(tactical)) = (&view, save.view) {
                let [x, y, _] = tactical.position;
                v.borrow_mut().place([x, y], tactical.angle);
            }
            eprintln!(
                "load: loaded at frame {} into the game started at frame {started_at}",
                frame.ctx.frame
            );
            lock(&shared.orders).clear();
            lock(&shared.clicks).clear();
            due = Instant::now();
        }
        if let Some(journal) = &journal {
            journal.frame.set(frame.ctx.frame);
        }
        // An older save runs its journal unpaced and undrawn to its frame.
        if let (Some(r), Some(journal)) = (&mut resume, &journal) {
            if r.replaying(frame.ctx.frame) {
                lock(&shared.orders).clear();
                lock(&shared.clicks).clear();
                r.append(frame.ctx.frame, frame.commands)?;
                journal
                    .journal
                    .borrow_mut()
                    .record(frame.ctx.frame, frame.commands);
                // The window's share of the scripts' actions is not shown.
                let _ = frame
                    .list
                    .scripts
                    .as_mut()
                    .and_then(|s| s.client_actions.as_mut())
                    .map(std::mem::take);
                if let Some(v) = &view {
                    let (list, ctx) = (&*frame.list, &*frame.ctx);
                    let object_at = |id| {
                        list.find(id).map(|i| script_ui::Tracked {
                            pos: list.objects[i].position,
                            orientation: list.objects[i].orientation,
                            flying: iron_dunes_logic::script_engine::is_flying(list, ctx, i)
                                .unwrap_or(false),
                        })
                    };
                    v.borrow_mut().update(None, &object_at);
                }
                if lock(&shared.control).quit {
                    return Ok(false);
                }
                return Ok(true);
            }
            if let Some(diverged) = journal.diverged.get() {
                eprintln!("load: the client's answers diverged at frame {diverged}");
            }
            if let Some(save) = &saved {
                save.verify(frame.list)?;
            }
            eprintln!("load: resumed at frame {}", frame.ctx.frame);
            resume = None;
            due = Instant::now();
        }
        if let Some(at) = debug_save_load {
            let tactical = view.as_ref().map(|v| tactical_view(&v.borrow()));
            if debug_save_load_step(at, frame, shared, &start, tactical, saved.is_some())? {
                return Ok(false);
            }
        }
        let speed = loop {
            // `GameState::saveGame`, from the frame the game is paused on.
            let request = lock(&shared.save_request).take();
            if let Some((file, description)) = request {
                let context = crate::save_play::SaveContext {
                    start: &start,
                    map_name: frame.map_name,
                    map_bytes: frame.map_file,
                    campaign: None,
                };
                let tactical = view.as_ref().map(|v| tactical_view(&v.borrow()));
                let written = crate::save_play::make_save(frame, &context, tactical, &description)
                    .and_then(|save| save.write())
                    .and_then(|bytes| {
                        if let Some(dir) = file.parent() {
                            std::fs::create_dir_all(dir)?;
                        }
                        std::fs::write(&file, bytes)
                    });
                match written {
                    Ok(()) => eprintln!("save: {} at frame {}", file.display(), frame.ctx.frame),
                    Err(error) => eprintln!("save: {}: {error}", file.display()),
                }
            }
            let control = lock(&shared.control);
            if control.quit || control.restart {
                return Ok(false);
            }
            if control.exit {
                break None;
            }
            if !control.paused {
                break Some(control.speed);
            }
            drop(control);
            if let Some(audio) = &mut audio {
                audio.idle();
            }
            std::thread::sleep(Duration::from_millis(5));
            due = Instant::now();
        };
        let replay_over = replay_end.is_some_and(|end| frame.ctx.frame > end);
        let speed = speed.filter(|_| !replay_over);
        let Some(speed) = speed else {
            // `exitQuitMenu`'s `MSG_CLEAR_GAME_DATA` (or a replay's end):
            // `clearGameData` shows the score screen, and the game waits
            // to be left.
            take_academy_client(shared, frame);
            let shot = snapshot(frame, &mut fs, &mut loaders, None, None, true);
            publish(shared, &mut loaders, shot);
            lock(&shared.status).grace_done = true;
            let _ = proxy.send_event(());
            wait_to_leave(shared);
            return Ok(false);
        };
        // Under a time multiplier the logic runs that many frames a drawn
        // one, the limit (`minTime`) on the drawn ones.
        let multiplier = view.as_ref().map_or(1, |v| v.borrow().time_multiplier());
        due += Duration::from_secs_f64(
            1.0 / (f64::from(args.fps.max(1)) * f64::from(speed) * f64::from(multiplier)),
        );
        let now = Instant::now();
        if args.lan.is_some() {
            // The LAN game network paces the frames.
            due = now;
        } else if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(250) {
            due = now - Duration::from_millis(250);
        }
        // The game script's world steps due by this frame.
        while world_script.first().is_some_and(|s| s.0 <= frame.ctx.frame) {
            let (_, step) = world_script.remove(0);
            world.run(frame, &step)?;
        }
        // The window's orders join this frame's command list.
        for message in std::mem::take(&mut *lock(&shared.orders)) {
            frame.commands.append(message);
        }
        // Then the world clicks, evaluated against the state this frame
        // starts from.
        let clicks = std::mem::take(&mut *lock(&shared.clicks));
        let hover = *lock(&shared.hover);
        let (messages, events, hint) =
            context::run_clicks(frame.list, frame.ctx, frame.human, clicks, hover);
        for message in messages {
            frame.commands.append(message);
        }
        if args.debug_kill_enemy == Some(frame.ctx.frame) && args.campaign.is_some() {
            // A mission ends only by its scripts: `DEMO_WIN`'s
            // `debugVictory` runs their `VICTORY`.
            eprintln!("debug: instant win at frame {}", frame.ctx.frame);
            iron_dunes_logic::script_engine::debug_victory(frame.list, frame.ctx)?;
        } else if args.debug_kill_enemy == Some(frame.ctx.frame) {
            // The computers resign as quitting players do: each one's own
            // `MSG_SELF_DESTRUCT(transferAssets = false)`.
            let mut quitting = vec![frame.computer];
            if let Some(game) = &args.skirmish {
                quitting = (0..game.game_info.slots.len())
                    .filter(|&s| s != game.local_slot && game.game_info.slots[s].is_occupied())
                    .filter_map(|s| {
                        let key = frame
                            .ctx
                            .name_keys
                            .name_to_key(format!("player{s}").as_bytes());
                        frame.ctx.players.find_player_with_name_key(key)
                    })
                    .collect();
            }
            for player in quitting {
                let mut m = GameMessage::new(MSG_SELF_DESTRUCT, player as i32);
                m.append_boolean_argument(false);
                eprintln!(
                    "debug: player {player} resigns at frame {}",
                    frame.ctx.frame
                );
                frame.commands.append(m);
            }
        }
        if let Some(journal) = &journal {
            journal
                .journal
                .borrow_mut()
                .record(frame.ctx.frame, frame.commands);
        }
        let actions = frame
            .list
            .scripts
            .as_mut()
            .and_then(|s| s.client_actions.as_mut())
            .map(std::mem::take)
            .unwrap_or_default();
        let (script, sounds) = script_ui::resolve(&actions, frame.list, frame.ctx);
        // The client's update before the logic's: the scripted camera moves.
        tick += 1;
        let pose = view.as_ref().and_then(|v| {
            let (list, ctx) = (&*frame.list, &*frame.ctx);
            let object_at = |id| {
                list.find(id).map(|i| script_ui::Tracked {
                    pos: list.objects[i].position,
                    orientation: list.objects[i].orientation,
                    flying: iron_dunes_logic::script_engine::is_flying(list, ctx, i)
                        .unwrap_or(false),
                })
            };
            v.borrow_mut().update(*lock(&shared.view_pose), &object_at)
        });
        if let Some(audio) = &mut audio {
            audio.script_sounds(&sounds, frame.human);
            for name in loaders.superweapon_eva.drain(..) {
                audio.eva_should_play(name);
            }
            audio.queue_client_fx(&loaders.scene.take_tree_sounds());
            audio.truck_sounds(&loaders.scene.take_truck_sounds());
            audio.frame(frame.list, frame.ctx, frame.human);
            if let Some(v) = &view {
                v.borrow_mut().music = audio.music_status();
            }
        }
        let query = *lock(&shared.placement);
        let aim = *lock(&shared.radius_aim);
        // The player observer shows the looked-at player's view: the
        // snapshot is taken as that player, the bar still the observer's.
        let local = frame.human;
        let observed = *lock(&shared.observed);
        loaders.local_player = observed.map(|_| local);
        if let Some(p) = observed {
            frame.human = p;
        }
        loaders.scene.set_view_region(*lock(&shared.view_region));
        take_academy_client(shared, frame);
        let mut shot = snapshot(frame, &mut fs, &mut loaders, query, aim, false);
        frame.human = local;
        loaders.local_player = None;
        let shakes = std::mem::take(&mut shot.script);
        shot.script = script
            .into_iter()
            .chain(shakes.into_iter().map(|(_, e)| e))
            .map(|e| (tick, e))
            .collect();
        let filter = view
            .as_ref()
            .map_or(Default::default(), |v| v.borrow().filter_draw);
        shot.script_ticks = vec![(tick, frame.ctx.frame, filter)];
        shot.camera = pose;
        // The radar's events come from the logic's state whether or not
        // audio plays (`Object::attemptDamage`, `ProductionUpdate`,
        // `DozerAIUpdate`, `Object::onDie`).
        radar_watch.0.observe(
            frame.list,
            frame.ctx,
            frame.human,
            &mut radar_watch.1,
            &radar_watch.2,
        );
        shot.radar = radar_watch.0.take_radar_events();
        shot.messages = radar_watch.0.take_messages();
        shot.last_radar_event = radar_watch.0.last_radar_event();
        if let Some(dump) = &mut ui_dump {
            dump.frame(frame, &shot, &loaders)?;
        }
        shot.events = events;
        shot.hint = hint;
        shot.tip = lock(&shared.mouseover).and_then(|id| {
            let names = loaders.names.as_deref().unwrap_or_default();
            object_tip(frame.list, frame.ctx, frame.human, id, &loaders.text, names)
        });
        let ended = shot.outcome;
        publish(shared, &mut loaders, shot);
        let _ = proxy.send_event(());
        if args.shot_after == Some(frame.ctx.frame) {
            // `--screenshot-after`: the window draws this frame before the
            // logic goes on.
            while lock(&shared.status).recorded < Some(frame.ctx.frame) {
                if lock(&shared.control).quit {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            due = Instant::now();
        }
        if args.records(frame.ctx.frame) {
            // The window records every frame of the range.
            while lock(&shared.status).recorded < Some(frame.ctx.frame) {
                if lock(&shared.control).quit {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            due = Instant::now();
        }
        if let Some(outcome) = ended {
            // The game is decided. Retail's logic runs on behind the
            // victory message until the score screen; this one runs
            // `END_GRACE` frames more (slow deaths and their sounds), then
            // stops until the window closes.
            let at = *decided.get_or_insert_with(|| {
                eprintln!(
                    "game over at frame {}: {} (alliance decided at frame {})",
                    frame.ctx.frame,
                    outcome.label(),
                    frame.ctx.players.end_frame
                );
                frame.ctx.frame
            });
            // A replay plays on to its recording's end: a multiplayer
            // victory starts no end-game timer (only the scripts' and a CRC
            // mismatch's `startEndGameTimer` do), and `stopPlayback`'s
            // `MSG_CLEAR_GAME_DATA` ends it (`replay_over` above). Retail's
            // score screen after 11-25-57 counts a unit Hulk loses at frame
            // 7873, 147 frames after the game is decided.
            if replay_end.is_some() || frame.ctx.frame < at + END_GRACE {
                return Ok(true);
            }
            lock(&shared.status).grace_done = true;
            let _ = proxy.send_event(());
            wait_to_leave(shared);
            return Ok(false);
        }
        Ok(true)
    };
    {
        use iron_dunes_tools::kaiju::{kaiju_armed, KaijuGame};
        let game = match (
            &args.replay,
            &args.campaign,
            &args.skirmish,
            args.lan.as_deref(),
        ) {
            (Some(_), _, _, _) => KaijuGame::Replay,
            (None, None, Some(_), Some(start)) => KaijuGame::Lan(start.capabilities),
            (None, Some(_), _, _) => KaijuGame::Campaign,
            _ => KaijuGame::Skirmish,
        };
        *lock(&shared.kaiju_armed) = kaiju_armed(game);
    }
    let summary = match (&args.replay, &args.campaign, &args.skirmish) {
        (Some(path), _, _) => run_replay_seat(&paths, path, &mut on_frame),
        (None, None, Some(_)) if args.lan.is_some() => {
            let start = args.lan.as_deref().expect("LAN start");
            crate::setup::lan_shell::run_lan(&paths, start, on_frame)
        }
        (None, Some(game), _) => run_campaign_game(&paths, game, on_frame),
        (None, None, Some(game)) => run_skirmish_game(&paths, game, on_frame),
        (None, None, None) => run_skirmish_with(&paths, &options, &args.game_setup, on_frame),
    };
    if let Some(audio) = audio {
        audio.finish();
    }
    let summary = summary?;
    Ok(format!(
        "map {}; {} frames run{}",
        summary.map_name,
        summary.frames_run,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(frame, e)| format!(
                "; stopped at {frame}: {e}"
            ))
    ))
}

/// `findPlayerWithNameKey("ReplayObserver")`, the key read back rather
/// than made.
fn replay_observer(ctx: &NewObjectContext<'_>) -> Option<usize> {
    ctx.players
        .players
        .iter()
        .take(ctx.players.player_count)
        .position(|p| ctx.name_keys.key_to_name(p.name_key) == Some(&b"ReplayObserver"[..]))
}

/// `--replay`: the recording played as a replay is (`run_replay_file`),
/// its local slot the live seat whose frames `on_frame` sees, the first
/// other occupied slot its computer.
fn run_replay_seat(
    paths: &InstallPaths,
    path: &Path,
    on_frame: &mut dyn FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
) -> io::Result<iron_dunes_tools::headless::ScenarioSummary> {
    run_replay_seat_as(paths, path, None, on_frame)
}

/// [`run_replay_seat`] seen from `slot`'s player when given.
fn run_replay_seat_as(
    paths: &InstallPaths,
    path: &Path,
    slot: Option<usize>,
    on_frame: &mut dyn FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
) -> io::Result<iron_dunes_tools::headless::ScenarioSummary> {
    use iron_dunes_tools::replay::{run_replay_file, LiveSeat, ReplayOptions};
    // `run_replay_file` checks the game options against the loaded
    // stores (`readReplayHeader`), so a mod's extra player templates
    // pass; the header's own parse has the stock sizes.
    let replay = iron_dunes_formats::replay::parse_replay(&std::fs::read(path)?)?;
    let human_slot = match slot {
        Some(slot) => slot,
        None => usize::try_from(replay.header.local_player_index)
            .map_err(|_| io::Error::other("the replay has no local player"))?,
    };
    let computer_slot = replay
        .header
        .game_info
        .as_ref()
        .and_then(|info| {
            (0..info.slots.len()).find(|&s| s != human_slot && info.slots[s].is_occupied())
        })
        .unwrap_or(usize::from(human_slot == 0));
    let mut seat = LiveSeat {
        human_slot,
        computer_slot,
        hook: on_frame,
        recorded: Vec::new(),
    };
    // Through the last record's frame and one more, so `on_frame` sees the
    // frame after it: `readNextFrame` fails once that record is appended,
    // and `stopPlayback`'s `MSG_CLEAR_GAME_DATA` ends the game there.
    let last = replay.commands.iter().map(|c| c.frame).max().unwrap_or(0);
    let options = ReplayOptions {
        frames: Some(last.saturating_add(2)),
        user_data_root: std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
            .map(PathBuf::from)
            .filter(|root| root.join("Maps").is_dir()),
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let summary = run_replay_file(
        paths,
        &replay,
        &options,
        &mut |_, _, _| Ok(true),
        Some(&mut seat),
    )?;
    Ok(iron_dunes_tools::headless::ScenarioSummary {
        map_name: summary.map_name,
        object_count: 0,
        player_count: 0,
        frames_run: summary.frames_run,
        stop: summary.stop,
    })
}

/// The selected objects' waypoint paths and rally lines.
///
/// - `W3DWaypointBuffer::drawWaypoints` in waypoint mode: a unit's line
///   runs from it through its goal path from the current index
///   (`AIFollowPathState`'s), each point with a node.
/// - Otherwise each locally controlled object with an exit interface draws
///   its rally line ([`rally_line::rally_line`]).
fn selection_paths(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    own: &[usize],
) -> (Vec<Vec<Vec3>>, Vec<rally_line::RallyLine>) {
    let ignored = kind_bit("IGNORED_IN_GUI");
    let mut waypoints = Vec::new();
    let mut rallies = Vec::new();
    for &i in own {
        let o = &list.objects[i];
        if ctx.things.templates[o.template].kind_of & ignored != 0 {
            continue;
        }
        if let Some(m) = iron_dunes_logic::pathfind::ai_module(list, i) {
            if let ModuleState::Ai(ai) = &o.modules[m].state {
                if let Some(machine) = &ai.machine {
                    if let AiStateId::FollowPath(f) = &machine.state {
                        let from = f.index.max(0) as usize;
                        if f.index >= 0 && from < machine.goal_path.len() {
                            let mut points = vec![o.position];
                            points.extend(machine.goal_path[from..].iter().copied());
                            waypoints.push(points);
                        }
                    }
                }
            }
        }
        if let Some(rally) = o.modules.iter().find_map(|m| m.rally_point) {
            rallies.extend(rally_line::rally_line(list, ctx, i, rally));
        }
    }
    (waypoints, rallies)
}

/// A line on the ground of thin boxes, `W3DWaypointBuffer`'s colour.
fn path_boxes(out: &mut Vec<BoxInstance>, points: &[Vec3], grid: &HeightGrid, nodes: bool) {
    const COLOUR: [f32; 3] = [0.25, 0.5, 1.0];
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = flat(a, b);
        if length < 0.5 {
            continue;
        }
        // Pieces short enough to follow the ground.
        let pieces = (length / 20.0).ceil().max(1.0) as usize;
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        for k in 0..pieces {
            let t = (k as f32 + 0.5) / pieces as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            out.push(BoxInstance {
                center: [x, y, grid.at(x, y) + 1.0],
                half: [length / pieces as f32 / 2.0, 0.75, 0.3],
                angle,
                colour: COLOUR,
            });
        }
    }
    if nodes {
        for p in points.iter().skip(1) {
            ring(out, [p[0], p[1], grid.at(p[0], p[1])], 4.0, COLOUR);
        }
    }
}

/// The models drawn with the selection's paths: `W3DWaypointBuffer`'s
/// `SCMNode` ("the little hockey puck") at each rally line node and, in
/// waypoint mode, at each waypoint after the unit; and
/// `ControlBar::showRallyPoint`'s `RallyPointMarker` (`SCMRally`, its
/// animation looping) at the rally point, turned downwind
/// (`GameData`'s `DownwindAngle`) in the local player's colour.
#[derive(Debug, Clone, Default)]
pub(crate) struct PathModels {
    rally: (Vec<ModelInstance>, Vec<Rows>),
    waypoint: (Vec<ModelInstance>, Vec<Rows>),
}

/// `GameData.ini`'s `DownwindAngle`.
const DOWNWIND_ANGLE: f32 = -0.785;

fn path_models(
    library: &mut ModelLibrary,
    fs: &mut FileSystem,
    waypoints: &[Vec<Vec3>],
    rallies: &[rally_line::RallyLine],
    marker: Option<(Vec3, [f32; 3], u32)>,
) -> Option<PathModels> {
    let node = library.named_model(fs, b"SCMNode")?;
    let place = |library: &ModelLibrary,
                 out: &mut (Vec<ModelInstance>, Vec<Rows>),
                 model: u32,
                 at: Vec3,
                 angle: f32,
                 house: [f32; 3],
                 anim: Option<(&iron_dunes_formats::w3d_anim::Animation, f32)>| {
        let (s, c) = angle.sin_cos();
        let root: Rows = [
            [c, -s, 0.0, at[0]],
            [s, c, 0.0, at[1]],
            [0.0, 0.0, 1.0, at[2]],
        ];
        let bone_base = out.1.len() as u32;
        library.skeleton(model).pose(&root, anim, &[], &mut out.1);
        out.0.push(ModelInstance {
            model,
            bone_base,
            house,
            opacity: 1.0,
            heat: 0.0,
            heat_only: false,
            tint: [0.0; 3],
            treads: None,
            infantry: false,
        });
    };
    let mut models = PathModels::default();
    for line in rallies {
        for &p in &line.nodes {
            place(library, &mut models.rally, node, p, 0.0, [1.0; 3], None);
        }
    }
    for path in waypoints {
        for &p in path.iter().skip(1) {
            place(library, &mut models.waypoint, node, p, 0.0, [1.0; 3], None);
        }
    }
    if let Some((at, colour, frame)) = marker {
        if let Some(model) = library.named_model(fs, b"SCMRally") {
            let anim = library.animation(fs, b"SCMRally.SCMRally");
            // A looping animation on the logic's clock.
            let pose = anim.map(|a| {
                let a = library.anim(a);
                let frames = a.num_frames.max(1) as f32;
                let at = frame as f32 / 30.0 * a.frame_rate;
                (a, at % frames)
            });
            place(
                library,
                &mut models.rally,
                model,
                at,
                DOWNWIND_ANGLE,
                colour,
                pose,
            );
        }
    }
    Some(models)
}

/// `ControlBar::showRallyPoint`'s marker, drawn as a ring and a post
/// when its model does not load.
fn rally_marker(out: &mut Vec<BoxInstance>, p: Vec3, grid: &HeightGrid) {
    let ground = grid.at(p[0], p[1]);
    ring(out, [p[0], p[1], ground], 6.0, [0.25, 0.5, 1.0]);
    out.push(BoxInstance {
        center: [p[0], p[1], ground + 7.0],
        half: [0.5, 0.5, 7.0],
        angle: 0.0,
        colour: [0.8, 0.85, 1.0],
    });
    out.push(BoxInstance {
        center: [p[0] + 2.5, p[1], ground + 12.0],
        half: [2.5, 0.2, 2.0],
        angle: 0.0,
        colour: [0.25, 0.5, 1.0],
    });
}

/// One line of `InGameUI`'s message area.
#[derive(Debug, Clone)]
struct UiMessage {
    text: String,
    colour: [f32; 3],
    /// The logic frame it came at.
    frame: u32,
}

/// InGameUI.ini's `MessageDelayMS`.
const MESSAGE_DELAY_MS: u32 = 75_000;

/// `MAX_UI_MESSAGES`.
const MAX_UI_MESSAGES: usize = 6;
/// Community `Pathfinder::forceCleanCells`' label and the text it
/// substitutes when the game text has none.
const PATHFINDING_FAILOVER_LABEL: &str = "GUI:PathfindingCrashPrevented";
const PATHFINDING_FAILOVER_TEXT: &str =
    "A pathfinding crash was prevented at frame %u, now switching to the crash fixed pathfinding.";

/// `FETCH_OR_SUBSTITUTE_FORMAT` of the failover's label, its `%u` the
/// frame.
fn failover_message(text: Option<&GameText>, frame: u32) -> String {
    let format = text
        .map(|t| t.fetch(PATHFINDING_FAILOVER_LABEL.as_bytes()))
        .filter(|(_, found)| *found)
        .map_or_else(
            || PATHFINDING_FAILOVER_TEXT.to_owned(),
            |(text, _)| String::from_utf16_lossy(&text),
        );
    format.replacen("%u", &frame.to_string(), 1)
}

/// A message's alpha `age` frames on (`InGameUI::update`): the timeout is
/// `MessageDelayMS / LOGICFRAMES_PER_SECOND / 1000` in integers, 2 frames
/// for the 75000 of InGameUI.ini; after it, each frame takes
/// `REAL_TO_INT(age * 0.01)` off the alpha, until 0 removes the line.
fn message_alpha(age: u32, delay_ms: u32) -> u8 {
    let timeout = delay_ms / 30 / 1000;
    let mut a: i32 = 255;
    for k in (timeout + 1)..=age {
        a -= (k as f32 * 0.01) as i32;
        if a <= 0 {
            return 0;
        }
    }
    a as u8
}

/// Where the camera looks from, as in watch3d.
#[derive(Debug, Clone, Copy)]
struct Camera {
    target: [f32; 2],
    height: f32,
    yaw: f32,
    pitch: f32,
    ground: f32,
    /// `W3DView::m_FXPitch`, the scripts' pitch: under 1 the camera looks
    /// at a point that much of the way down from it; over 1 it comes that
    /// many times closer above the target.
    fx_pitch: f32,
    /// The view's shake: `m_shakeOffset` on the look-at point and the
    /// shakers' `m_shakerAngles`.
    shake: [f32; 2],
    shaker: [f32; 3],
}

impl Camera {
    fn eye(&self) -> Vec3 {
        let mut back = self.height / self.pitch.tan();
        if self.fx_pitch > 1.0 {
            back /= self.fx_pitch;
        }
        let (s, c) = self.yaw.sin_cos();
        [
            self.target[0] + s * back,
            self.target[1] - c * back,
            self.ground + self.height,
        ]
    }

    /// The point looked at: `buildCameraTransform`'s target, raised by an
    /// `m_FXPitch` under 1.
    fn look_at(&self) -> Vec3 {
        let z = if self.fx_pitch <= 1.0 {
            self.ground + self.height - self.height * self.fx_pitch
        } else {
            self.ground
        };
        [self.target[0], self.target[1], z]
    }

    fn view(&self, width: f32, height: f32) -> View {
        let [dx, dy] = self.shake;
        let [ex, ey, ez] = self.eye();
        let [tx, ty, tz] = self.look_at();
        View {
            eye: [ex + dx, ey + dy, ez],
            target: [tx + dx, ty + dy, tz],
            hfov: HFOV_DEGREES.to_radians(),
            width,
            height,
        }
    }

    fn far(&self) -> f32 {
        (self.height * 30.0).max(5000.0)
    }

    /// The tactical view's projection to its own clip space.
    fn tactical_proj(&self, view: &View) -> [f32; 16] {
        let look = crate::view_fx::shaken_view(
            &look_at(view.eye, view.target, [0.0, 0.0, 1.0]),
            self.shaker,
        );
        let proj = perspective(
            view.hfov,
            view.width / view.height.max(1.0),
            2.0,
            self.far(),
        );
        mul(&proj, &look)
    }

    /// The projection to the screen's clip space: the tactical view's
    /// (the 50 degree horizontal field of view over the view's own
    /// aspect, `W3DView::setHeight`), in a viewport of the screen's top
    /// `view.height` rows.
    fn view_proj(&self, view: &View, screen_height: f32) -> [f32; 16] {
        mul(
            &tactical_viewport(view.height, screen_height),
            &self.tactical_proj(view),
        )
    }

    /// The camera's right and up directions in the world, for the
    /// particles' billboards.
    fn axes(&self) -> (Vec3, Vec3) {
        let eye = self.eye();
        let at = self.look_at();
        let f = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
        let l = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt().max(1e-6);
        let f = f.map(|c| c / l);
        let (s, c) = self.yaw.sin_cos();
        let right = [c, s, 0.0];
        let up = [
            right[1] * f[2] - right[2] * f[1],
            right[2] * f[0] - right[0] * f[2],
            right[0] * f[1] - right[1] * f[0],
        ];
        (right, up)
    }

    fn pan(&mut self, right: f32, forward: f32) {
        let (s, c) = self.yaw.sin_cos();
        self.target[0] += c * right - s * forward;
        self.target[1] += s * right + c * forward;
    }
}

/// A ring of thin boxes on the ground around `center`.
fn ring(out: &mut Vec<BoxInstance>, center: Vec3, radius: f32, colour: [f32; 3]) {
    const SEGMENTS: usize = 20;
    let half = radius * std::f32::consts::PI / SEGMENTS as f32 * 1.05;
    for i in 0..SEGMENTS {
        let a = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        out.push(BoxInstance {
            center: [
                center[0] + radius * a.cos(),
                center[1] + radius * a.sin(),
                center[2] + 0.5,
            ],
            half: [half, 0.6, 0.4],
            angle: a + std::f32::consts::FRAC_PI_2,
            colour,
        });
    }
}

impl PickObject {
    /// Where `ray` meets the object: a structure's box, a unit's sphere.
    fn hit(&self, ray: &Ray) -> Option<f32> {
        match self.footprint {
            Some((half, angle)) => ray_box(ray, self.position, half, self.height.max(4.0), angle),
            None => ray_sphere(ray, self.center, self.radius),
        }
    }
}

/// The object `ray` meets first: a unit before any structure. Retail
/// casts the ray at the drawn meshes, so a unit in a building's yard or
/// doorway is picked there; the structure's box would hide it.
fn pick_nearest<'a>(ray: &Ray, candidates: &[&'a PickObject]) -> Option<&'a PickObject> {
    let nearest = |structures: bool| {
        candidates
            .iter()
            .filter(|o| o.footprint.is_some() == structures)
            .filter_map(|o| o.hit(ray).map(|t| (*o, t)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(o, _)| o)
    };
    nearest(false).or_else(|| nearest(true))
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The team a digit key (top row or keypad) names.
/// F1..F8 as a view slot, 0..8.
fn function_key(code: KeyCode) -> Option<usize> {
    use KeyCode::*;
    [F1, F2, F3, F4, F5, F6, F7, F8]
        .iter()
        .position(|f| *f == code)
}

fn digit_key(code: KeyCode) -> Option<usize> {
    use KeyCode::*;
    // `KEY_0`..`KEY_9`; the keypad's are the camera's (`KEY_KP4`...).
    let digits = [
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ];
    digits.iter().position(|d| *d == code)
}

/// A push button of the HUD that can be held down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HudPush {
    /// `ButtonCommandNN`, which acts as it goes down (`ON_MOUSE_DOWN`).
    Command(usize),
    /// A small button of `ControlBar.wnd`'s by name.
    Chrome(&'static str),
    /// `ButtonGeneral`, a shortcut, or a button of the general's
    /// purchase window.
    Generals(generals::Hit),
    /// An observer's player button or its cancel (`ON_MOUSE_DOWN`).
    Observer(observer::Hit),
}

impl HudPush {
    /// Whether it acts as it comes up: `ControlBar.wnd` gives the command
    /// buttons, the idle worker's and the beacon's `ON_MOUSE_DOWN`.
    fn clicks_on_release(self) -> bool {
        match self {
            HudPush::Command(_) => false,
            HudPush::Chrome(name) => !matches!(name, "ButtonIdleWorker" | "ButtonPlaceBeacon"),
            // The shortcuts are `ON_MOUSE_DOWN`; the general's button and
            // the purchase window's are not.
            HudPush::Generals(hit) => !matches!(hit, generals::Hit::Shortcut(_)),
            HudPush::Observer(_) => false,
        }
    }
}

/// A step of `--shell-script`.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellStep {
    Move(f32, f32),
    Click(f32, f32),
    /// The left button goes down at a point and stays down.
    Down(f32, f32),
    /// The left button comes up at a point.
    Up(f32, f32),
    Shot(String),
    /// The tactical view looks at a world point (a game script's camera
    /// move, as a radar click makes it).
    Look(f32, f32),
    /// The tactical view's height, as the mouse wheel sets it: this many
    /// notches out (negative: in), within the wheel's limits.
    Zoom(f32),
    /// A game script's test fixture, which the logic thread applies
    /// ([`world_steps`]); the window passes over it.
    World(world_steps::WorldStep),
    Quit,
}

/// A script line's step after its time: `move X Y`, `click X Y`, `down X
/// Y`, `up X Y`, `shot NAME`, `look X Y` or `quit`, or a world step
/// ([`world_steps::parse`]).
fn script_step(words: &[&str], bad: &dyn Fn() -> String) -> Result<ShellStep, String> {
    if let Some(step) = world_steps::parse(words, bad) {
        return step.map(ShellStep::World);
    }
    let xy = |i: usize| -> Result<f32, String> {
        words.get(i).and_then(|v| v.parse().ok()).ok_or_else(bad)
    };
    Ok(match words.get(1).copied() {
        Some("move") => ShellStep::Move(xy(2)?, xy(3)?),
        Some("click") => ShellStep::Click(xy(2)?, xy(3)?),
        Some("down") => ShellStep::Down(xy(2)?, xy(3)?),
        Some("up") => ShellStep::Up(xy(2)?, xy(3)?),
        Some("shot") => ShellStep::Shot(words.get(2).ok_or_else(bad)?.to_string()),
        Some("look") => ShellStep::Look(xy(2)?, xy(3)?),
        Some("zoom") => ShellStep::Zoom(xy(2)?),
        Some("quit") => ShellStep::Quit,
        _ => return Err(bad()),
    })
}

/// `--shell-script`'s file: `PASS move X Y`, `PASS click X Y`, `PASS
/// down X Y`, `PASS up X Y`, `PASS shot NAME`, `PASS quit` (`#` starts a
/// comment), sorted by pass.
pub fn parse_shell_script(text: &str) -> Result<Vec<(u32, ShellStep)>, String> {
    let mut steps = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let bad = || format!("bad shell script line: {line}");
        let pass: u32 = words[0].parse().map_err(|_| bad())?;
        steps.push((pass, script_step(&words, &bad)?));
    }
    steps.sort_by_key(|(p, _)| *p);
    Ok(steps)
}

/// A step of `--game-script`: at logic frame `frame`, `redraws` redraws
/// on.
#[derive(Debug, Clone, PartialEq)]
pub struct GameStep {
    pub frame: u32,
    pub redraws: u32,
    pub step: ShellStep,
}

/// `--game-script`'s file: `FRAME[+REDRAWS] move X Y`, `... click X Y`,
/// `... shot NAME`, `... quit` (`#` starts a comment), in order.
pub fn parse_game_script(text: &str) -> Result<Vec<GameStep>, String> {
    let mut steps = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let bad = || format!("bad game script line: {line}");
        let (frame, redraws) = match words[0].split_once('+') {
            Some((f, r)) => (f.parse().map_err(|_| bad())?, r.parse().map_err(|_| bad())?),
            None => (words[0].parse().map_err(|_| bad())?, 0),
        };
        let step = script_step(&words, &bad)?;
        steps.push(GameStep {
            frame,
            redraws,
            step,
        });
    }
    Ok(steps)
}

/// `name.png` -> `name-<suffix>.png`.
fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    path.with_file_name(format!("{stem}-{suffix}.png"))
}

/// `text` cut to fit `width` pixels at `scale`, ending in "..." when cut.
fn fit_text(text: &str, width: f32, scale: f32) -> String {
    if crate::hud::HudFrame::text_width(text, scale) <= width {
        return text.to_owned();
    }
    let mut cut: String = text.to_owned();
    while !cut.is_empty() && crate::hud::HudFrame::text_width(&format!("{cut}..."), scale) > width {
        cut.pop();
    }
    format!("{cut}...")
}

/// The port's banner for a game whose logic stopped before it had a
/// result (not in retail, which crashes instead): the reason, the stop
/// report's path and how to leave, across the middle of the screen, so a
/// fullscreen game with no visible title or console still says why it
/// froze.
fn draw_stop_banner(
    frame: &mut crate::hud::HudFrame,
    w: f32,
    h: f32,
    message: &str,
    report: Option<&Path>,
) {
    let scale = 2.0 * h / 800.0;
    let line_h = 14.0 * scale;
    let mut lines = vec![
        "THE GAME HAS STOPPED".to_owned(),
        message.trim_start_matches("error: ").to_owned(),
    ];
    if let Some(path) = report {
        lines.push(format!("Report: {}", path.display()));
        lines.push("Please send it with the game's replay (Replays\\LastReplay.rep).".to_owned());
    }
    lines.push("Press Esc to close the game.".to_owned());
    let top = h * 0.3;
    let tall = line_h * (lines.len() as f32 + 1.0);
    frame.rect(0.0, top, w, tall, [0.4, 0.0, 0.0, 0.9]);
    for (i, line) in lines.iter().enumerate() {
        let line = fit_text(line, w - 40.0 * scale, scale);
        let tw = crate::hud::HudFrame::text_width(&line, scale);
        frame.text(
            (w - tw) / 2.0,
            top + line_h * (i as f32 + 0.75),
            scale,
            &line,
            [1.0, 1.0, 1.0, 1.0],
        );
    }
}

#[cfg(test)]
mod stop_banner_tests {
    use super::fit_text;
    use crate::hud::HudFrame;

    #[test]
    fn a_stop_message_is_cut_to_the_banner_width() {
        assert_eq!(fit_text("short", 1000.0, 1.0), "short");
        let long = "the damage state callback of SomeVeryLongModuleName is not ported ".repeat(8);
        let width = 300.0;
        let cut = fit_text(&long, width, 1.0);
        assert!(cut.ends_with("..."), "{cut}");
        assert!(HudFrame::text_width(&cut, 1.0) <= width, "{cut}");
        assert!(long.starts_with(cut.trim_end_matches("...")));
    }
}

/// Tells the window when the logic thread panics, so it does not wait on
/// a game that will never move again.
struct PanicGuard {
    shared: Arc<Shared>,
    proxy: EventLoopProxy<()>,
}

impl Drop for PanicGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let report = crate::crash::last_report()
                .map(|p| format!("; crash report: {}", p.display()))
                .unwrap_or_default();
            lock(&self.shared.status).finished =
                Some(format!("error: the logic thread panicked{report}"));
            let _ = self.proxy.send_event(());
        }
    }
}

#[derive(Debug, Clone)]
enum Phase {
    /// Waiting to click the starting dozer.
    Select,
    WaitSelected {
        id: ObjectId,
        since: u32,
    },
    Moving {
        id: ObjectId,
        start: Vec3,
        dest: Vec3,
        ordered: u32,
    },
    /// The dozer's bar is up: press the power structure's button.
    PressConstruct {
        dozer: ObjectId,
        since: u32,
    },
    /// In placement: try sites around the dozer until one is legal.
    FindSite {
        dozer: ObjectId,
        plan: usize,
        candidate: usize,
    },
    /// The ghost's screenshot is due; then click.
    ConfirmSite {
        plan: usize,
    },
    Building {
        plan: usize,
        since: u32,
    },
    SelectFactory {
        since: u32,
    },
    Producing {
        factory: ObjectId,
        unit: usize,
        before: usize,
        since: u32,
        shot: bool,
    },
    /// ctrl+1 makes team 1 of the factory, a deselect, 1 recalls it; then a
    /// left click on the radar's middle moves the camera there.
    Teams {
        factory: ObjectId,
        step: u32,
        since: u32,
        report: String,
    },
    /// The screenshot is due; then the result.
    Shot(Result<String, String>),
}

struct Autotest {
    frames: u32,
    phase: Phase,
    computer_start: Option<Vec<(ObjectId, Vec3)>>,
    moved: String,
    money_start: Option<u32>,
    built: String,
    result: Option<Result<String, String>>,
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

/// `ScreenMotionBlurFilter`'s follow modes, counted from the camera's
/// scrolling: `calcDeltaScroll`'s move of the look-at point on the screen
/// since the last update.
#[derive(Debug, Default)]
struct PanBlur {
    count: i32,
    prior: [f32; 2],
    ended: bool,
    last: Option<[f32; 3]>,
}

impl PanBlur {
    /// The filter's quads for a client update.
    fn draw(
        &mut self,
        filter: crate::view_fx::FilterDraw,
        camera: Option<&Camera>,
        view: Option<View>,
    ) -> (crate::screen_filter::ScreenFilter, bool) {
        use crate::screen_filter::{blur_quads, ScreenFilter};
        use crate::view_fx::FilterDraw;
        let at = camera.map(|c| [c.target[0], c.target[1], c.ground]);
        let last = std::mem::replace(&mut self.last, at);
        match filter {
            FilterDraw::None => (ScreenFilter::None, false),
            FilterDraw::Grey { fade, colour } => (ScreenFilter::Grey { fade, colour }, false),
            FilterDraw::Blur {
                count,
                additive,
                skip,
            } => {
                let quads = blur_quads(count, additive, [0.5, 0.5], false);
                (ScreenFilter::Layers { additive, quads }, skip)
            }
            FilterDraw::Pan { factor } => {
                let delta = match (camera, view, last, at) {
                    (Some(c), Some(v), Some(from), Some(to)) => {
                        let vp = c.tactical_proj(&v);
                        match (project(&vp, from), project(&vp, to)) {
                            (Some(a), Some(b)) => [b[0] - a[0], b[1] - a[1]],
                            _ => [0.0; 2],
                        }
                    }
                    _ => [0.0; 2],
                };
                let len = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
                let defaults = crate::view_fx::DEFAULT_PAN_FACTOR as f32;
                let mut count = (len * 200.0 * factor as f32 / defaults) as i32;
                if count < factor / 2 {
                    count = factor / 2;
                }
                if count > factor {
                    count = factor;
                }
                self.count = count;
                self.prior = delta;
                self.ended = false;
                let quads = blur_quads(count, false, [0.5, 0.0], true);
                (
                    ScreenFilter::Layers {
                        additive: false,
                        quads,
                    },
                    false,
                )
            }
            FilterDraw::EndPan if self.ended => (ScreenFilter::None, false),
            FilterDraw::EndPan => {
                let [dx, dy] = self.prior;
                let len = (dx * dx + dy * dy).sqrt();
                let center = if len > 0.0 {
                    [0.5 + 0.5 * (dx / len), 0.5 - 0.5 * (dy / len)]
                } else {
                    [0.5, 0.5]
                };
                self.count -= 1;
                if self.count < 2 {
                    self.ended = true;
                }
                let quads = blur_quads(self.count, false, center, true);
                (
                    ScreenFilter::Layers {
                        additive: false,
                        quads,
                    },
                    false,
                )
            }
        }
    }
}

/// `CameraClass::Project`: a world point's normalized screen position,
/// none outside the frustum.
/// The tactical view's height on a `screen_height` screen: `ShowControlBar`
/// and `ControlBar::setDefaultControlBarConfig` set it to
/// `(Int)(TheDisplay->getHeight() * 0.80f)` while the control bar shows;
/// `HideControlBar` (the letterbox) gives it the whole screen.
fn tactical_height(screen_height: f32, bar_shown: bool) -> f32 {
    if bar_shown {
        (screen_height * 0.80).floor().max(1.0)
    } else {
        screen_height
    }
}

/// `ControlBarParent`'s offset below its default place: none in
/// `CONTROL_BAR_STAGE_DEFAULT`; in `setLowControlBarConfig` its top at
/// `TheDisplay->getHeight() - .1 * TheDisplay->getHeight()` (a double,
/// truncated to the `Int` position).
fn bar_master_dy(chrome: &crate::chrome::Chrome, low: bool, w: f32, h: f32) -> i32 {
    if !low {
        return 0;
    }
    let Some(default_y) = chrome.default_master_y(w, h) else {
        return 0;
    };
    low_master_y(h) - default_y
}

/// `setLowControlBarConfig`'s `pos.y` on a `screen_height` screen.
fn low_master_y(screen_height: f32) -> i32 {
    let height = f64::from(screen_height as i32);
    (height - 0.1 * height) as i32
}

/// `CameraClass::Set_Viewport` of a view `rows` high from the top of a
/// `screen_height` screen: the view's clip y (-1 at its bottom, 1 at its
/// top) to the screen's.
fn tactical_viewport(rows: f32, screen_height: f32) -> [f32; 16] {
    let share = rows / screen_height.max(1.0);
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = share;
    m[13] = 1.0 - share;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

fn project(view_proj: &[f32; 16], p: [f32; 3]) -> Option<[f32; 2]> {
    let m = view_proj;
    let clip = [0, 1, 2, 3].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
    if clip[3] <= 0.0 {
        return None;
    }
    let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
    (ndc[0].abs() <= 1.0 && ndc[1].abs() <= 1.0 && (0.0..=1.0).contains(&ndc[2]))
        .then_some([ndc[0], ndc[1]])
}

impl App {
    /// The scripts' client actions, a client update at a time: the fade,
    /// the update's actions, then the subtitle (`ScriptEngine::update`,
    /// then the client's update); then the scripted camera's last pose.
    fn script_frames(
        &mut self,
        mut events: Vec<(u64, script_ui::ScriptEvent)>,
        ticks: Vec<(u64, u32, crate::view_fx::FilterDraw)>,
        pose: Option<(u64, script_ui::ViewPose)>,
    ) {
        if self.camera.is_none() {
            return;
        }
        let view = self.view();
        let ui = &mut self.script_ui;
        let input_before = ui.input_enabled;
        let text = &self.text;
        let fetch = |label: &[u8]| {
            let (s, found) = text.as_ref()?.fetch(label);
            found.then(|| String::from_utf16_lossy(&s))
        };
        let mut requests = Vec::new();
        events.sort_by_key(|(t, _)| *t);
        let mut queued = events.into_iter().peekable();
        let mut frame = 0;
        for (t, f, filter) in ticks {
            if t <= self.script_tick {
                continue;
            }
            self.screen_filter = self.pan_blur.draw(filter, self.camera.as_ref(), view);
            frame = f;
            ui.begin_frame();
            while let Some((_, event)) = queued.next_if(|(at, _)| *at <= t) {
                Self::shake_event(&mut self.shake, self.camera.as_ref(), &event);
                requests.extend(ui.apply(&event, f, &fetch));
            }
            if ui.end_frame(f) {
                requests.push(script_ui::Request::Typing);
            }
            if let Some(c) = &self.camera {
                self.shake.update(c.eye());
            }
            self.script_tick = t;
        }
        for (_, event) in queued {
            Self::shake_event(&mut self.shake, self.camera.as_ref(), &event);
            requests.extend(ui.apply(&event, frame, &fetch));
        }
        if let Some(c) = &mut self.camera {
            c.shake = self.shake.offset;
            c.shaker = self.shake.angles;
        }
        if let Some((serial, pose)) = pose.filter(|(s, _)| *s > self.pose_serial) {
            self.pose_serial = serial;
            if let Some(camera) = &mut self.camera {
                camera.target = pose.target;
                camera.yaw = pose.yaw;
                camera.ground = pose.ground;
                camera.height = pose.height;
                camera.fx_pitch = pose.fx_pitch;
            }
        }
        if let Some(c) = self.camera {
            *lock(&self.shared.view_pose) = Some((
                self.pose_serial,
                script_ui::ViewPose {
                    target: c.target,
                    yaw: c.yaw,
                    ground: c.ground,
                    height: c.height,
                    fx_pitch: c.fx_pitch,
                },
            ));
        }
        let input = ui.input_enabled;
        if input != input_before {
            // `TheMouse->setVisibility`.
            if let Some(window) = &self.window {
                window.set_cursor_visible(input);
            }
            self.held.clear();
            self.drag = None;
        }
        for request in requests {
            match request {
                script_ui::Request::Message(label) => {
                    self.say(&String::from_utf8_lossy(&label), &[]);
                }
                script_ui::Request::Deselect => {
                    // `deselectAllDrawables`, `clearAttackMoveToMode` and
                    // the placement and command modes.
                    self.select(&[], true);
                    self.attack_armed = false;
                    self.placement = None;
                    self.gui_command = None;
                    self.gui_cursors = None;
                }
                script_ui::Request::Typing => self.ui_sound("MilitarySubtitlesTyping"),
                script_ui::Request::Pause(paused) => lock(&self.shared.control).paused = paused,
            }
        }
    }

    /// `View::shake` (at the view's look-at point when the event has no
    /// epicenter) and `Add_Camera_Shake`.
    fn shake_event(
        shake: &mut crate::view_fx::ViewShake,
        camera: Option<&Camera>,
        event: &script_ui::ScriptEvent,
    ) {
        let Some(c) = camera else {
            return;
        };
        match *event {
            script_ui::ScriptEvent::Shake { at, kind } => {
                shake.shake(at.unwrap_or(c.target), c.target, kind);
            }
            script_ui::ScriptEvent::Shaker {
                at,
                amplitude,
                seconds,
                radius,
            } => shake.add_shaker(at, radius, seconds, amplitude),
            _ => {}
        }
    }

    /// A click closes the popup message, ending its pause.
    fn close_popup(&mut self) -> bool {
        let Some(popup) = self.script_ui.popup.take() else {
            return false;
        };
        if popup.pause {
            lock(&self.shared.control).paused = false;
        }
        true
    }

    /// A finished single player mission's `ButtonContinue`
    /// (`finishSinglePlayerInit`), once its outcome is known.
    fn campaign_continue(&self) -> Option<crate::campaign::Continue> {
        let game = lock(&self.shared.campaign).clone()?;
        let latest = self.latest.as_ref()?;
        let victorious = latest.outcome? == Outcome::Victory;
        Some(crate::campaign::Continue::after(
            &self.campaigns,
            &game,
            victorious,
            latest.rank_points,
        ))
    }

    /// The `ButtonContinue` label, fetched.
    fn continue_label(&self) -> Option<String> {
        let label = self.campaign_continue()?.label()?;
        Some(match &self.text {
            Some(t) => String::from_utf16_lossy(&t.fetch(label).0),
            None => String::from_utf8_lossy(label).into_owned(),
        })
    }

    /// `ButtonContinue`: `startNextCampaignGame` with the next mission, or
    /// the same one again after a defeat. The logic thread starts it once
    /// this game has gone.
    fn continue_campaign(&mut self) {
        let Some(game) = self.campaign_continue().and_then(|c| c.game().cloned()) else {
            return;
        };
        eprintln!(
            "score screen: {} mission {} next",
            String::from_utf8_lossy(&game.campaign),
            game.mission
        );
        *lock(&self.shared.next_campaign) = Some(game.clone());
        lock(&self.shared.control).leave = true;
        self.reset_game_state();
        if let Some(mut setup) = self.parked_setup.take() {
            setup.starting = true;
            setup.campaign_load_screen(&game);
            self.setup = Some(setup);
        }
    }

    fn fail(&mut self, error: io::Error, event_loop: &ActiveEventLoop) {
        self.error = Some(error);
        lock(&self.shared.control).quit = true;
        event_loop.exit();
    }

    /// The tactical view: the screen's width, and its height less the
    /// control bar's while the bar shows.
    fn view(&self) -> Option<View> {
        let (renderer, camera) = (self.renderer.as_ref()?, self.camera.as_ref()?);
        let (w, h) = renderer.size();
        let bar_up = !self.script_ui.control_bar_hidden() && !self.bar_is_low();
        Some(camera.view(w as f32, tactical_height(h.max(1) as f32, bar_up)))
    }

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

    /// A script drives the mouse, not the person.
    fn scripted(&self) -> bool {
        self.autotest.is_some()
            || self.game.is_some()
            || !self.shell_script.is_empty()
            || !self.game_script.is_empty()
    }

    /// The left button goes down (`pressed`) or up over the open menus.
    fn menus_button(&mut self, pressed: bool, event_loop: &ActiveEventLoop) {
        let Some((w, h)) = self.renderer.as_ref().map(|r| r.size()) else {
            return;
        };
        let (w, h) = (w as f32, h as f32);
        let event = if pressed {
            if self.menus.clicks(self.cursor, w, h) {
                self.ui_sound("GUIClick");
            }
            self.menus.mouse_down(self.cursor, w, h)
        } else {
            self.menus.mouse_up(self.cursor, w, h)
        };
        self.menu_event(event, event_loop);
    }

    /// The left button goes down (`pressed`) or up over the shell.
    fn setup_button(&mut self, pressed: bool, event_loop: &ActiveEventLoop) {
        let size = self.renderer.as_ref().map(|r| r.size());
        if let (Some(setup), Some((w, h))) = (&mut self.setup, size) {
            let (w, h) = (w as f32, h as f32);
            let action = if pressed {
                setup.mouse_down(self.cursor, w, h)
            } else {
                setup.mouse_up(self.cursor, w, h)
            };
            self.setup_action(action, event_loop);
        }
    }

    /// The mouse moved over the menus or the shell: a held push button it
    /// left comes up.
    fn track_buttons(&mut self) {
        let Some((w, h)) = self.renderer.as_ref().map(|r| r.size()) else {
            return;
        };
        let (w, h) = (w as f32, h as f32);
        if self.menus.is_open() {
            self.menus.drag(self.cursor, w, h);
        } else if let Some(setup) = self.setup.as_mut().filter(|_| self.camera.is_none()) {
            setup.mouse_moved(self.cursor, w, h);
        }
    }

    /// `--shell-script`'s steps due at this shell redraw: the cursor
    /// moved, a left click (as the window's own goes to the menus or the
    /// shell), a picture saved by the redraw, the end.
    ///
    /// In a game the steps wait for its score screen (a replay's ends on
    /// it), the passes counting its redraws.
    fn shell_script_step(&mut self, event_loop: &ActiveEventLoop) {
        let in_shell = self.setup.is_some() && self.camera.is_none();
        let on_score = self.camera.is_some()
            && self
                .latest
                .as_ref()
                .is_some_and(|l| l.outcome.is_some() || l.exited)
            && lock(&self.shared.status).grace_done;
        if self.shell_script.is_empty() || !(in_shell || on_score) {
            return;
        }
        let starting = self.setup.as_ref().is_some_and(|s| s.starting);
        if !starting {
            self.load_start_pass = None;
        } else if self.load_start_pass.is_none() {
            self.load_start_pass = Some(self.shell_pass);
        }
        // During the load a pass is one of the load screen's updates: none
        // has come yet, so the pass waits.
        if let Some(start) = self.load_start_pass {
            if self.shell_pass + 1 >= start + LOAD_FIRST_UPDATE
                && lock(&self.shared.status).load.events.is_empty()
            {
                return;
            }
        }
        self.shell_pass += 1;
        self.load_take = self.script_load_pass() == Some(ScriptLoad::Update);
        while self
            .shell_script
            .first()
            .is_some_and(|(p, _)| *p <= self.shell_pass)
        {
            let (_, step) = self.shell_script.remove(0);
            let size = self.renderer.as_ref().map(|r| r.size());
            match step {
                ShellStep::Move(x, y) => {
                    self.cursor = [x, y];
                    self.track_buttons();
                }
                ShellStep::Down(x, y) | ShellStep::Up(x, y) => {
                    self.cursor = [x, y];
                    self.track_buttons();
                    let pressed = matches!(step, ShellStep::Down(..));
                    if self.menus.is_open() {
                        self.menus_button(pressed, event_loop);
                    } else {
                        self.setup_button(pressed, event_loop);
                    }
                }
                ShellStep::Click(x, y) if on_score && !self.menus.is_open() => {
                    self.cursor = [x, y];
                    self.score_click(event_loop);
                }
                ShellStep::Click(x, y) => {
                    self.cursor = [x, y];
                    let Some((w, h)) = size else { continue };
                    if self.menus.is_open() {
                        if self.menus.clicks(self.cursor, w as f32, h as f32) {
                            self.ui_sound("GUIClick");
                        }
                        let event = self.menus.click(self.cursor, w as f32, h as f32);
                        self.menu_event(event, event_loop);
                        self.menus.release();
                    } else if self.setup.is_some() {
                        // Retail's script clicks go down here and up
                        // `CLICK_UP_PASSES` later, and a push button acts
                        // on the up (`GBM_SELECTED`).
                        self.track_buttons();
                        self.setup_button(true, event_loop);
                        let up = self.shell_pass + CLICK_UP_PASSES;
                        let at = self.shell_script.partition_point(|(p, _)| *p <= up);
                        self.shell_script.insert(at, (up, ShellStep::Up(x, y)));
                    }
                }
                ShellStep::Shot(name) => {
                    let path = self.screenshot.as_deref().map(|p| suffixed(p, &name));
                    if on_score {
                        self.capture = path;
                    } else {
                        self.shell_capture = path;
                    }
                }
                // The shell has no tactical view, nor a world.
                ShellStep::Look(..) | ShellStep::Zoom(_) | ShellStep::World(_) => {}
                ShellStep::Quit => {
                    lock(&self.shared.control).quit = true;
                }
            }
        }
    }

    /// What a shell script's redraw shows while its start loads, or
    /// `None` outside one. Retail's start goes on for the mouse-up's pass
    /// and one more (the click's up comes `CLICK_UP_PASSES` after its
    /// down), draws black once, then shows each `LoadScreen::update` on
    /// a pass of its own (`ea-LoadScreen.cpp:164-172`); a shot shows the
    /// frame the pass before it drew.
    fn script_load_pass(&self) -> Option<ScriptLoad> {
        let start = self.load_start_pass?;
        let pass = self.shell_pass;
        Some(if pass < start + LOAD_FIRST_UPDATE - 1 {
            ScriptLoad::Shell
        } else if pass == start + LOAD_FIRST_UPDATE - 1 {
            ScriptLoad::Black
        } else {
            ScriptLoad::Update
        })
    }

    /// A left click on the score screen at the cursor: its OK goes back to
    /// the shell, its continue to the next mission. The window's click
    /// and a shell script's both come here.
    fn score_click(&mut self, event_loop: &ActiveEventLoop) {
        let size = self.renderer.as_ref().map(|r| r.size());
        let label = self.continue_label();
        let pressed = match (&self.latest, size) {
            (Some(latest), Some((w, h))) => latest.score_screen.as_deref().and_then(|s| {
                score::button_at(s, self.cursor, w as f32, h as f32, label.as_deref())
                    .map(str::to_owned)
            }),
            _ => None,
        };
        match pressed.as_deref() {
            Some("ButtonOk") => {
                self.ui_sound("GUIClick");
                self.leave_score_screen(event_loop);
            }
            Some("ButtonContinue") => {
                self.ui_sound("GUIClick");
                self.continue_campaign();
            }
            _ => {}
        }
    }

    /// `--game-script`'s steps due at this redraw of a game: once the
    /// logic has drawn a step's frame, its redraws are counted (they go
    /// on while a menu pauses the game), and at the step's count it runs:
    /// the cursor moved, a left click as the window's own goes (to the
    /// menus while they are up, else to the HUD and the world), a picture
    /// saved by this redraw, the end.
    fn game_script_step(&mut self, event_loop: &ActiveEventLoop) {
        if self.camera.is_none() {
            return;
        }
        let frame = self.latest.as_ref().map_or(0, |l| l.frame);
        while let Some(step) = self.game_script.first() {
            if frame < step.frame {
                self.game_redraws = 0;
                return;
            }
            if self.game_redraws < step.redraws {
                self.game_redraws += 1;
                return;
            }
            let step = self.game_script.remove(0);
            self.game_redraws = 0;
            match step.step {
                ShellStep::Move(x, y) => {
                    self.cursor = [x, y];
                    if self.menus.is_open() {
                        self.track_buttons();
                    } else {
                        self.mouse_moved();
                    }
                }
                ShellStep::Down(x, y) | ShellStep::Up(x, y) => {
                    let pressed = matches!(step.step, ShellStep::Down(..));
                    self.cursor = [x, y];
                    if self.menus.is_open() {
                        self.track_buttons();
                        self.menus_button(pressed, event_loop);
                    } else {
                        self.mouse_moved();
                        if pressed {
                            self.left_down();
                        } else {
                            self.left_up();
                        }
                    }
                }
                ShellStep::Click(x, y) => {
                    self.cursor = [x, y];
                    let size = self.renderer.as_ref().map(|r| r.size());
                    if self.menus.is_open() {
                        let Some((w, h)) = size else { continue };
                        if self.menus.clicks(self.cursor, w as f32, h as f32) {
                            self.ui_sound("GUIClick");
                        }
                        let event = self.menus.click(self.cursor, w as f32, h as f32);
                        self.menu_event(event, event_loop);
                        self.menus.release();
                    } else {
                        self.click_at([x, y]);
                    }
                }
                ShellStep::Shot(name) => {
                    let path = self.screenshot.clone().unwrap_or_default();
                    self.capture = Some(suffixed(&path, &name));
                    // One picture a redraw.
                    return;
                }
                ShellStep::Look(x, y) => self.radar_look_at([x, y, 0.0]),
                ShellStep::Zoom(notches) => self.wheel_zoom(-notches),
                // The logic thread's.
                ShellStep::World(_) => {}
                ShellStep::Quit => {
                    lock(&self.shared.control).quit = true;
                    event_loop.exit();
                    return;
                }
            }
        }
    }

    fn send(&self, message: GameMessage) {
        lock(&self.shared.orders).push(message);
    }

    fn message(&self, kind: i32) -> Option<GameMessage> {
        let human = (*lock(&self.shared.human))?;
        Some(GameMessage::new(kind, human as i32))
    }

    /// The ground under pixel `px`.
    fn ground(&self, px: [f32; 2]) -> Option<Vec3> {
        let view = self.view()?;
        let far = self.camera?.far();
        self.grid.intersect(&view.ray(px[0], px[1]), far, 2.0)
    }

    /// The object whose bounds the ray under `px` meets first.
    fn pick(&self, px: [f32; 2]) -> Option<&PickObject> {
        let view = self.view()?;
        let objects = &self.latest.as_ref()?.objects;
        let ray = view.ray(px[0], px[1]);
        let candidates: Vec<&PickObject> =
            objects.iter().filter(|o| o.selectable || o.enemy).collect();
        pick_nearest(&ray, &candidates)
    }

    fn bar(&self) -> Option<&Bar> {
        self.latest.as_ref()?.bar.as_ref()
    }

    /// What the bar has under `px`.
    /// The control bar's small button under `px` (`ControlBar.wnd`'s
    /// `ButtonOptions`, `PopupCommunicator`, `ButtonPlaceBeacon` and
    /// `ButtonIdleWorker`), while the bar shows.
    fn chrome_button(&self, px: [f32; 2]) -> Option<&'static str> {
        let latest = self.latest.as_ref()?;
        if self.script_ui.control_bar_hidden() {
            return None;
        }
        let chrome = latest.chrome.as_ref()?;
        let (w, h) = self.renderer.as_ref()?.size();
        [
            "ButtonOptions",
            "PopupCommunicator",
            "ButtonPlaceBeacon",
            "ButtonIdleWorker",
            "ButtonLarge",
        ]
        .into_iter()
        .find(|name| {
            chrome.rect(name, w as f32, h as f32).is_some_and(|r| {
                px[0] >= r[0] && px[0] < r[0] + r[2] && px[1] >= r[1] && px[1] < r[1] + r[3]
            })
        })
    }

    fn hud_hit(&self, px: [f32; 2]) -> Option<Hit> {
        self.bar()?;
        controlbar::hit(&self.layout, px)
    }

    /// `MSG_CREATE_SELECTED_GROUP(createNewGroup, ids...)`, or
    /// `MSG_DESTROY_SELECTED_GROUP` for a new empty selection.
    fn select(&self, ids: &[ObjectId], new_group: bool) {
        if ids.is_empty() {
            if new_group {
                if let Some(mut m) = self.message(MSG_DESTROY_SELECTED_GROUP) {
                    m.append_boolean_argument(true);
                    self.send(m);
                }
            }
            return;
        }
        if let Some(mut m) = self.message(MSG_CREATE_SELECTED_GROUP) {
            m.append_boolean_argument(new_group);
            for &id in ids {
                m.append_object_id_argument(id);
            }
            self.send(m);
        }
    }

    fn left_click(&mut self, px: [f32; 2]) {
        if self.gui_command.is_some() || self.attack_armed {
            self.summon_clicks.reset();
        }
        if self.gui_command.is_some() {
            // The target of the button's mode; the logic's answer ends the
            // mode when the command went.
            if let Some(click) = self.world_click(px) {
                lock(&self.shared.clicks).push(click);
            }
            return;
        }
        if self.attack_armed {
            self.attack_armed = false;
            if let (Some(p), Some(mut m)) = (self.ground(px), self.message(MSG_DO_ATTACKMOVETO)) {
                m.append_location_argument(p);
                self.send(m);
                self.order_voice(Voice::Move);
            }
            return;
        }
        // `MSG_MOUSE_LEFT_DOUBLE_CLICK`: a mass-selectable unit of the
        // human's picks every one like it on screen.
        let picked = self.pick_selectable(px).map(|o| {
            let mass = o.own && o.is_selectable && !o.structure;
            let candidate = select_rules::Candidate {
                id: o.id,
                relation: o.relation,
                structure: o.structure,
            };
            (
                mass.then_some((o.id, o.template)),
                o.is_selectable.then_some(candidate),
            )
        });
        let double_pick = picked.and_then(|p| p.0);
        let t = self.started.elapsed().as_secs_f64();
        // Not in retail: thirty quick clicks on one spot of bare ground
        // summon the secret unit there, in a game that offers it; the
        // last click does nothing else.
        if picked.is_some() || !*lock(&self.shared.kaiju_armed) {
            self.summon_clicks.reset();
        } else if let Some(at) = self.ground(px) {
            if let Some(spot) = self.summon_clicks.ground_click(t, at) {
                if let Some(human) = *lock(&self.shared.human) {
                    self.send(iron_dunes_tools::kaiju::summon_message(human, spot));
                    return;
                }
            }
        }
        let double = self
            .double_click
            .click(t, px, double_pick.map(|(id, _)| id));
        if let (Some((_, template)), true) = (double_pick, double) {
            let ids = self.on_screen(|o| o.template == template);
            self.select(&ids, !self.shift);
            self.voice(&ids, Voice::Select);
            return;
        }
        // `MSG_MOUSE_LEFT_CLICK` on a point: `addDrawableToList` takes
        // the picked drawable when it is selectable.
        let candidates: Vec<select_rules::Candidate> =
            picked.and_then(|p| p.1).into_iter().collect();
        self.apply_selection(&candidates, true);
    }

    /// The selectable object under `px` (`pickDrawable` with
    /// `getPickTypesForContext`: `PICK_TYPE_SELECTABLE`, and
    /// `PICK_TYPE_FORCEATTACKABLE` in force attack mode).
    fn pick_selectable(&self, px: [f32; 2]) -> Option<&PickObject> {
        let view = self.view()?;
        let objects = &self.latest.as_ref()?.objects;
        let ray = view.ray(px[0], px[1]);
        let candidates: Vec<&PickObject> = objects
            .iter()
            .filter(|o| o.pick_selectable || (self.ctrl && o.force_attackable))
            .collect();
        pick_nearest(&ray, &candidates)
    }

    /// The rest of `MSG_MOUSE_LEFT_CLICK` for the drawables under a click
    /// or in a box: the selection messages, and the unit response of the
    /// human's own (`CommandTranslator` weeds out the others').
    fn apply_selection(&mut self, candidates: &[select_rules::Candidate], point: bool) {
        let (current, all_selected) = {
            let Some(latest) = self.latest.as_ref() else {
                return;
            };
            let current: Vec<(Relation, bool)> = latest
                .selected
                .iter()
                .filter_map(|id| latest.objects.iter().find(|o| o.id == *id))
                .map(|o| (o.relation, o.structure))
                .collect();
            let all = candidates.iter().all(|c| latest.selected.contains(&c.id));
            (current, all)
        };
        let click = select_rules::Click {
            point,
            prefer: self.shift,
        };
        match select_rules::left_click(&current, candidates, click, all_selected) {
            select_rules::Outcome::Pass => {
                if !self.shift {
                    self.select(&[], true);
                }
            }
            select_rules::Outcome::Deselect(ids) => {
                if let Some(mut m) = self.message(MSG_REMOVE_FROM_SELECTED_GROUP) {
                    for id in ids {
                        m.append_object_id_argument(id);
                    }
                    self.send(m);
                }
            }
            select_rules::Outcome::Select { ids, new_group } => {
                // `SelectionTranslator`'s drag: more than one drawable
                // selected is `recordDragSelection`.
                if !point && ids.len() > 1 {
                    lock(&self.shared.academy_client).drag_selections += 1;
                }
                self.select(&ids, new_group);
                let own: Vec<ObjectId> = candidates
                    .iter()
                    .filter(|c| c.relation == Relation::Mine && ids.contains(&c.id))
                    .map(|c| c.id)
                    .collect();
                self.voice(&own, Voice::Select);
            }
        }
    }

    /// The human's selectable objects on screen that `pred` accepts.
    fn on_screen(&self, pred: impl Fn(&PickObject) -> bool) -> Vec<ObjectId> {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return Vec::new();
        };
        latest
            .objects
            .iter()
            .filter(|o| o.own && o.selectable && pred(o))
            .filter(|o| {
                view.project(o.center).is_some_and(|p| {
                    (0.0..view.width).contains(&p[0]) && (0.0..view.height).contains(&p[1])
                })
            })
            .map(|o| o.id)
            .collect()
    }

    /// The unit response for the first of `ids`, through the audio
    /// engine's hook.
    fn voice(&mut self, ids: &[ObjectId], kind: Voice) {
        let Some(voices) = self.voices.as_mut() else {
            return;
        };
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        if let Some(o) = ids
            .iter()
            .find_map(|id| latest.objects.iter().find(|o| o.id == *id))
        {
            voices.play_voice(o.id, o.template, kind);
        }
    }

    /// The selection's response to an order.
    fn order_voice(&mut self, kind: Voice) {
        let selected = self
            .latest
            .as_ref()
            .map(|l| l.selected.clone())
            .unwrap_or_default();
        self.voice(&selected, kind);
    }

    /// A team key: ctrl makes team `n` of the selection, shift adds it to
    /// the selection, the bare digit selects it.
    fn team_key(&mut self, team: usize) {
        let kind = input::team_message(team, self.ctrl, self.shift);
        let Some(mut m) = self.message(kind) else {
            return;
        };
        if self.ctrl {
            for &id in self.latest.as_ref().map_or(&[][..], |l| &l.selected[..]) {
                m.append_object_id_argument(id);
            }
        }
        self.send(m);
    }

    /// ctrl+A: every unit of the human's (not structures).
    fn select_all(&mut self) {
        let ids: Vec<ObjectId> = self.latest.as_ref().map_or_else(Vec::new, |l| {
            l.objects
                .iter()
                .filter(|o| o.own && o.selectable && !o.structure)
                .map(|o| o.id)
                .collect()
        });
        self.select(&ids, true);
        self.voice(&ids, Voice::Select);
    }

    /// The world point under a radar pixel, on the ground.
    /// `InGameUI::handleRadiusCursor`'s position for the pending command:
    /// the radar's world point when the radar is on and the mouse over it,
    /// else the terrain under the mouse.
    fn radius_aim(&self) -> Option<(Pending, [f32; 2])> {
        let (pending, _) = self.gui_command.as_ref()?;
        let latest = self.latest.as_ref()?;
        let radar_on = self.script_ui.radar_shown(latest.has_radar) || latest.radar_forced;
        let p = radar_on
            .then(|| self.radar_point(self.cursor))
            .flatten()
            .or_else(|| self.ground(self.cursor))?;
        Some((*pending, [p[0], p[1]]))
    }

    fn radar_point(&self, px: [f32; 2]) -> Option<Vec3> {
        let panel = self.radar_panel?;
        radar::inside(&panel, px).then(|| {
            let [x, y] = radar::to_world(&panel, self.extent, px);
            [x, y, self.grid.at(x, y)]
        })
    }

    /// The tactical view looks at a radar point (`TheTacticalView->lookAt`).
    /// The mouse wheel's zoom: `notches` in (positive) or out.
    fn wheel_zoom(&mut self, notches: f32) {
        if let Some(camera) = &mut self.camera {
            camera.height = (camera.height / 1.15f32.powf(notches))
                .clamp(self.defaults[2] * 0.25, self.defaults[3] * 8.0);
        }
    }

    fn radar_look_at(&mut self, p: Vec3) {
        if let Some(camera) = &mut self.camera {
            camera.target = [p[0], p[1]];
        }
    }

    /// A left click on the radar. Play orders with the right button, which
    /// is retail's alternate mouse (`m_useAlternateMouse`): `LeftHUDInput`
    /// then always looks at the point on a left click.
    fn radar_left(&mut self, p: Vec3) {
        self.radar_look_at(p);
    }

    /// A right click on the radar (`LeftHUDInput`, alternate mouse): with
    /// nothing selected the view looks there; otherwise the logic thread
    /// evaluates the command (a targeted special power, an attack move or
    /// a plain move).
    fn radar_right(&mut self, p: Vec3) {
        if self.gui_command.is_none() && self.latest.as_ref().is_none_or(|l| l.selected.is_empty())
        {
            self.radar_look_at(p);
            return;
        }
        let attack_move = std::mem::take(&mut self.attack_armed);
        lock(&self.shared.clicks).push(Click {
            target: None,
            pos: p,
            waypoint: false,
            force_attack: false,
            force_move: false,
            attack_move,
            command: self.gui_command.as_ref().map(|(p, _)| *p),
            radar: true,
        });
    }

    /// A drag box: `MSG_MOUSE_LEFT_CLICK` with a region, whose drawables
    /// `iterateDrawablesInRegion` hands `addDrawableToList` (selectable
    /// ones of the pick kinds).
    fn box_select(&mut self, a: [f32; 2], b: [f32; 2]) {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return;
        };
        let inside: Vec<&PickObject> = latest
            .objects
            .iter()
            .filter(|o| o.pick_selectable && o.is_selectable)
            .collect();
        let centers: Vec<Vec3> = inside.iter().map(|o| o.center).collect();
        let candidates: Vec<select_rules::Candidate> = box_select(&view, a, b, &centers)
            .into_iter()
            .map(|i| select_rules::Candidate {
                id: inside[i].id,
                relation: inside[i].relation,
                structure: inside[i].structure,
            })
            .collect();
        self.apply_selection(&candidates, false);
    }

    /// The object under `px` a context command may take: anything
    /// selectable, an enemy's or a structure (a dock, a garrison, a repair
    /// bay).
    fn pick_target(&self, px: [f32; 2]) -> Option<&PickObject> {
        let view = self.view()?;
        let objects = &self.latest.as_ref()?.objects;
        let ray = view.ray(px[0], px[1]);
        let candidates: Vec<&PickObject> = objects
            .iter()
            .filter(|o| o.selectable || o.enemy || o.structure)
            .collect();
        pick_nearest(&ray, &candidates)
    }

    /// A world click at `px` as `CommandTranslator` sees it: the picked
    /// object, the ground under the mouse, the modifiers and the target
    /// mode. The logic thread evaluates it (`evaluateContextCommand`).
    fn world_click(&self, px: [f32; 2]) -> Option<Click> {
        let pos = self.ground(px)?;
        Some(Click {
            target: self.pick_target(px).map(|o| o.id),
            pos,
            waypoint: self.alt,
            force_attack: self.ctrl,
            attack_move: false,
            force_move: false,
            command: self.gui_command.as_ref().map(|(p, _)| *p),
            radar: false,
        })
    }

    /// A right click in the world: the context command (a right click in a
    /// target mode leaves it instead).
    fn right_click(&mut self, px: [f32; 2]) {
        self.attack_armed = false;
        if self.gui_command.take().is_some() {
            return;
        }
        if self.latest.as_ref().is_none_or(|l| l.selected.is_empty()) {
            return;
        }
        if let Some(click) = self.world_click(px) {
            lock(&self.shared.clicks).push(click);
        }
    }

    /// The events of the clicks the logic evaluated: the unit response,
    /// and the end of a target mode.
    fn context_events(&mut self, events: Vec<context::Event>) {
        for event in events {
            if !event.kinds.is_empty() {
                if let Some(voice) = event.hint.voice() {
                    self.order_voice(voice);
                }
            }
            if event.command_done
                && self.gui_command.as_ref().map(|(p, _)| *p) == event.click.command
            {
                self.gui_command = None;
                self.gui_cursors = None;
            }
            self.context_log.push(event);
        }
    }

    /// A CSF string, when the label has one.
    fn csf(&self, label: &[u8]) -> Option<String> {
        if label.is_empty() {
            return None;
        }
        let (text, found) = self.text.as_ref()?.fetch(label);
        found.then(|| String::from_utf16_lossy(&text))
    }

    /// `OCLTimerWindow`: `OCLTimerProgressBar`, then over it
    /// `OCLTimerStaticText` (`HEADERTEMPLATE = "MinorTitle"`, Arial 14
    /// through `adjustFontSize`), left at its 7-pixel margin and centred
    /// down, white with a black drop.
    fn draw_ocl_timer(
        &self,
        frame: &mut HudFrame,
        chrome: &crate::chrome::Chrome,
        timer: &controlbar::OclTimer,
        sw: f32,
        sh: f32,
    ) {
        if let Some(rect) = chrome.rect("OCLTimerProgressBar", sw, sh) {
            controlbar::draw_progress_bar(frame, rect, timer.progress());
        }
        let Some([x, y, _, h]) = chrome.rect("OCLTimerStaticText", sw, sh) else {
            return;
        };
        let format = self
            .csf(b"CONTROLBAR:OCLTimerDesc")
            .unwrap_or_else(|| "%d:%d".into());
        let padded = self
            .csf(b"CONTROLBAR:OCLTimerDescWithPadding")
            .unwrap_or_else(|| "%d:0%d".into());
        let text = timer.text(&format, &padded);
        let scale = crate::font::adjusted_point_scale(14, sw);
        let (tx, ty) = (x + 7.0, y + (h - 7.0 * scale) / 2.0);
        frame.text(tx + 1.0, ty + 1.0, scale, &text, [0.0, 0.0, 0.0, 1.0]);
        frame.text(
            tx,
            ty,
            scale,
            &text,
            [254.0 / 255.0, 254.0 / 255.0, 254.0 / 255.0, 1.0],
        );
    }

    /// `HotKeyManager::executeHotKey`: the first bar button whose name
    /// marks the key, when it is enabled.
    fn hotkey(&mut self, key: &str) {
        let mut chars = key.chars();
        let (Some(key), None) = (chars.next(), chars.next()) else {
            return;
        };
        let key = key.to_ascii_lowercase();
        let Some(bar) = self.bar() else {
            return;
        };
        let index = bar.buttons.iter().position(|b| {
            self.csf(&b.text_label)
                .as_deref()
                .and_then(controlbar::hotkey_of)
                == Some(key)
        });
        if let Some(index) = index {
            // Its click, or the disabled one.
            let enabled = bar.buttons[index].enabled;
            self.ui_sound(if enabled {
                "GUIClick"
            } else {
                "GUIClickDisabled"
            });
            self.press_button(index);
        }
    }

    /// Whether the bar's contents changed since last frame, standing for
    /// `markUIDirty` (selection, rank, purchase points, the selected
    /// object's command set and group, its upgrade cameos, and the logic's
    /// own marks counted in `marks`), so `repopulateBuildTooltipLayout`
    /// runs.
    fn tooltip_ui_dirty(
        last: &mut u64,
        marks: u32,
        selected: &[ObjectId],
        bar: Option<&controlbar::Bar>,
        generals: Option<&generals::Generals>,
    ) -> bool {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        marks.hash(&mut h);
        selected.hash(&mut h);
        // `onPlayerRankChanged`, `onPlayerSciencePurchasePointsChanged`.
        generals.map(|g| (g.rank, g.points)).hash(&mut h);
        if let Some(bar) = bar {
            bar.object.hash(&mut h);
            for b in &bar.buttons {
                (&b.label, b.enabled).hash(&mut h);
            }
            for g in &bar.group {
                g.count.hash(&mut h);
            }
            for c in bar.upgrade_cameos.iter().flatten() {
                c.1.hash(&mut h);
            }
        }
        let key = h.finish();
        std::mem::replace(last, key) != key
    }

    /// The build tooltip of the general's window under the cursor: a
    /// science button of the open purchase window or a special-power
    /// shortcut, with the window's `TOOLTIPDELAY`.
    fn generals_tooltip(
        &self,
        generals: Option<&generals::Generals>,
        chrome: Option<&crate::chrome::Chrome>,
    ) -> Option<(controlbar::TipWindow, i32, controlbar::Tooltip)> {
        let g = generals?;
        let (window, tip) = match generals::hit(&self.generals.layout, self.cursor)? {
            generals::Hit::Science(rank, slot) => (
                controlbar::TipWindow::Science(rank, slot),
                g.purchase
                    .as_ref()?
                    .ranks
                    .get(rank)?
                    .get(slot)?
                    .as_ref()?
                    .tooltip
                    .clone()?,
            ),
            generals::Hit::Shortcut(i) => (
                controlbar::TipWindow::Shortcut(i),
                g.shortcuts.get(i)?.tooltip.clone()?,
            ),
            _ => return None,
        };
        let delay = chrome
            .and_then(|c| c.generals_tooltip_delay(window))
            .unwrap_or(-1);
        Some((window, delay, tip))
    }

    /// `populateBuildTooltipLayout` for the bar's own window under the
    /// cursor ([`controlbar::CHROME_TOOLTIPS`]): its command button's
    /// labels, or the generic window's, `PowerWindow`'s description
    /// formatted with the production and consumption.
    fn chrome_tooltip(
        &self,
        chrome: &crate::chrome::Chrome,
        popup: &controlbar::HelpPopup,
        power: (i32, i32),
        sw: f32,
        sh: f32,
    ) -> Option<(&'static str, controlbar::Tooltip)> {
        let [cx, cy] = self.cursor;
        let (window, ..) = controlbar::CHROME_TOOLTIPS.iter().find(|(name, _)| {
            chrome
                .rect(name, sw, sh)
                .is_some_and(|[x, y, w, h]| cx >= x && cx < x + w && cy >= y && cy < y + h)
        })?;
        let (name, description) = popup.labels_of(window)?;
        let mut description = self.csf(description).unwrap_or_default();
        if *window == "PowerWindow" {
            description = power::description(&description, power);
        }
        Some((
            window,
            controlbar::Tooltip {
                name: self.csf(name).unwrap_or_default(),
                description,
                ..Default::default()
            },
        ))
    }

    /// `populateBuildTooltipLayout` for a button with a `TextLabel`.
    fn tooltip(&self, b: &controlbar::Button) -> Option<controlbar::Tooltip> {
        let name = self.csf(&b.text_label)?;
        let cost = (b.cost > 0).then(|| {
            self.csf(b"TOOLTIP:Cost")
                .unwrap_or_else(|| "Cost: %d".into())
                .replacen("%d", &b.cost.to_string(), 1)
        });
        let mut description = self.csf(&b.description_label).unwrap_or_default();
        // `getRequiresList` of each prerequisite, joined with ", ", as
        // `CONTROLBAR:Requirements` ("Requires: %s") on a line of its own.
        let lists: Vec<String> = b
            .requires
            .iter()
            .map(|parts| {
                parts
                    .iter()
                    .map(|part| match part {
                        controlbar::Require::Name(label) => self
                            .csf(label)
                            .unwrap_or_else(|| String::from_utf8_lossy(label).into_owned()),
                        controlbar::Require::Or => format!(
                            " {} ",
                            self.csf(b"CONTROLBAR:OrRequirement")
                                .unwrap_or_else(|| "or".into())
                        ),
                        controlbar::Require::Break => "\n".into(),
                        controlbar::Require::Promotion => self
                            .csf(b"CONTROLBAR:GeneralsPromotion")
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .collect();
        if !lists.is_empty() {
            let requires = self
                .csf(b"CONTROLBAR:Requirements")
                .unwrap_or_else(|| "Requires: %s".into())
                .replacen("%s", &lists.join(", "), 1);
            if !description.is_empty() {
                description.push('\n');
            }
            description.push_str(&requires);
        }
        Some(controlbar::Tooltip {
            name,
            cost,
            description,
        })
    }

    /// The human's mass-selectable objects (`isMassSelectable`: selectable,
    /// not structures) that are not in `selected`, on screen or across the
    /// map, that `pred` accepts.
    fn gather(
        &self,
        selected: &HashSet<ObjectId>,
        screen: bool,
        pred: impl Fn(&PickObject) -> bool,
    ) -> Vec<ObjectId> {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return Vec::new();
        };
        let mut ids: Vec<ObjectId> = latest
            .objects
            .iter()
            .filter(|o| o.own && o.selectable && !o.structure && !selected.contains(&o.id))
            .filter(|o| pred(o))
            .filter(|o| {
                !screen
                    || view.project(o.center).is_some_and(|p| {
                        (0.0..view.width).contains(&p[0]) && (0.0..view.height).contains(&p[1])
                    })
            })
            .map(|o| o.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Whether the first selected object is a structure, for the
    /// "across map" message.
    fn first_selected_structure(&self) -> bool {
        self.latest.as_ref().is_some_and(|l| {
            l.selected
                .first()
                .and_then(|id| l.objects.iter().find(|o| o.id == *id))
                .is_some_and(|o| o.structure)
        })
    }

    /// `MSG_META_SELECT_MATCHING_UNITS` (E):
    /// `selectUnitsMatchingCurrentSelection`, on screen and then, when
    /// that adds none, across the map.
    fn select_matching(&mut self) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let selected: HashSet<ObjectId> = latest.selected.iter().copied().collect();
        let mut kins: Vec<usize> = latest
            .objects
            .iter()
            .filter(|o| o.own && selected.contains(&o.id))
            .map(|o| o.kin)
            .collect();
        kins.sort_unstable();
        kins.dedup();
        if kins.is_empty() {
            self.say("GUI:NothingSelected", &[]);
            return;
        }
        for screen in [true, false] {
            let ids: Vec<ObjectId> = kins
                .iter()
                .flat_map(|&kin| self.gather(&selected, screen, |o| o.kin == kin))
                .collect();
            if !ids.is_empty() {
                if let Some(mut m) = self.message(MSG_CREATE_SELECTED_GROUP_NO_SOUND) {
                    m.append_boolean_argument(false);
                    for &id in &ids {
                        m.append_object_id_argument(id);
                    }
                    self.send(m);
                }
                let label = if screen {
                    "GUI:SelectedAcrossScreen"
                } else {
                    "GUI:SelectedAcrossMap"
                };
                self.say(label, &[]);
                return;
            }
        }
        if !self.first_selected_structure() {
            self.say("GUI:SelectedAcrossMap", &[]);
        }
    }

    /// `MSG_META_SELECT_ALL` (X): a selection with a dozer, harvester,
    /// `IGNORES_SELECT_ALL` or structure in it goes; then
    /// `selectAllUnitsByType` adds the other units, on screen and then,
    /// when that adds none, across the map.
    fn select_all_units(&mut self) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let mut selected: HashSet<ObjectId> = latest.selected.iter().copied().collect();
        let disqualified = latest
            .objects
            .iter()
            .any(|o| selected.contains(&o.id) && (o.select_all_excluded || o.structure));
        if disqualified {
            self.select(&[], true);
            selected.clear();
        }
        let first_structure = !disqualified && self.first_selected_structure();
        for screen in [true, false] {
            let ids = self.gather(&selected, screen, |o| !o.select_all_excluded);
            if !ids.is_empty() {
                self.select(&ids, selected.is_empty());
                self.voice(&ids, Voice::Select);
                let label = if screen {
                    "GUI:SelectedAcrossScreen"
                } else {
                    "GUI:SelectedAcrossMap"
                };
                self.say(label, &[]);
                return;
            }
        }
        if !first_structure {
            self.say("GUI:SelectedAcrossMap", &[]);
        }
    }

    /// `MSG_META_SELECT_NEXT_UNIT`/`PREV_UNIT` (ctrl+right/left) and the
    /// workers' (ctrl+up/down), over the client's drawable list
    /// (`input::cycle_pick`): the pick is selected alone and looked at;
    /// the next worker with nothing selected also plays its voice.
    fn cycle_selection(&mut self, kind: input::Cycle) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let Some(i) = input::cycle_pick(&latest.drawables, &latest.selected, kind) else {
            return;
        };
        let (id, position) = (latest.drawables[i].id, latest.drawables[i].position);
        let voice = kind == input::Cycle::NextWorker && latest.selected.is_empty();
        self.select(&[id], true);
        if voice {
            self.voice(&[id], Voice::Select);
        }
        self.radar_look_at(position);
    }

    fn toggle_pause(&mut self) {
        let mut control = lock(&self.shared.control);
        control.paused = !control.paused;
    }

    /// In a game the menus can come up over: playing, not yet decided
    /// (`ToggleQuitMenu` refuses while the game is ending).
    fn in_game(&self) -> bool {
        self.camera.is_some() && self.ended.is_none() && !self.exited
    }

    /// What the menus asked for.
    fn menu_event(&mut self, event: Option<crate::menus::Event>, event_loop: &ActiveEventLoop) {
        if self.handle_menu_event(event) {
            event_loop.exit();
        }
    }

    /// [`Self::menu_event`]; true when the program is to end.
    fn handle_menu_event(&mut self, event: Option<crate::menus::Event>) -> bool {
        use crate::menus::Event;
        let Some(event) = event else { return false };
        let mut quit = false;
        match event {
            Event::Pause => {
                // `ToggleQuitMenu`: the arrow cursor, no placement.
                self.placement = None;
                self.drag = None;
                self.held.clear();
                lock(&self.shared.control).paused = true;
            }
            Event::Resume => lock(&self.shared.control).paused = false,
            Event::ExitGame => {
                eprintln!("quit menu: the game is quit for its score screen");
                self.exited = true;
                self.placement = None;
                self.attack_armed = false;
                let mut control = lock(&self.shared.control);
                control.exit = true;
                control.paused = false;
            }
            Event::Restart => {
                eprintln!("quit menu: the game restarts");
                self.restart_game();
            }
            Event::QuitProgram => {
                lock(&self.shared.control).quit = true;
                quit = true;
            }
            Event::ReplayAnswer(yes) => {
                if let Some(setup) = &mut self.setup {
                    setup.answer_replay(yes);
                }
            }
            Event::Save { file, description } => {
                *lock(&self.shared.save_request) = Some((file, description));
            }
            Event::Load(file) => match crate::save_play::load(&file) {
                Ok((start, save)) => {
                    eprintln!("load: {}", file.display());
                    *lock(&self.shared.load_request) = Some((start, Box::new(save)));
                    self.restart_game();
                }
                Err(error) => eprintln!("load: {}: {error}", file.display()),
            },
            Event::SwitchMod(choice) => {
                // Only returns when the restart failed.
                let error = crate::mod_choice::switch_to(choice);
                eprintln!("mod: could not switch: {error}");
            }
            Event::Applied(settings) => {
                eprintln!(
                    "options: scroll {:.2}, music {:.2}, sound {:.2}/{:.2}, voice {:.2}",
                    settings.scroll_factor,
                    settings.volumes.music,
                    settings.volumes.sound,
                    settings.volumes.sound_3d,
                    settings.volumes.speech
                );
                crate::audio::set_volumes(settings.volumes);
            }
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        quit
    }

    /// `IRON_DUNES_DEBUG_MENUS`: a step of the scripted walk through the
    /// game's menus, at most one a redraw, each saved. The first game
    /// opens the quit menu, sets the music volume in the options and
    /// accepts it, then exits to the score screen; the second restarts.
    fn menu_script_step(&mut self) {
        let Some((shell, step)) = self.menu_script else {
            return;
        };
        let frame = self.latest.as_ref().map_or(0, |l| l.frame);
        if self.capture.is_some() || frame < 20 {
            return;
        }
        let opening = step == 0 || step == 4;
        if opening && (!self.in_game() || self.replayed != (step == 4)) {
            return;
        }
        let (shot, event) = match step {
            0 => (Some("quit-menu"), self.menus.toggle_quit_menu()),
            1 => {
                self.menus.press("ButtonOptions");
                self.menus.set_slider("SliderMusicVolume", 30);
                (Some("quit-options"), None)
            }
            2 => {
                let accepted = self.menus.press("ButtonAccept");
                self.handle_menu_event(accepted);
                (Some("quit-exit"), self.menus.press("ButtonExit"))
            }
            3 | 5 => (None, self.menus.press("ButtonYes")),
            4 => {
                let paused = self.menus.toggle_quit_menu();
                self.handle_menu_event(paused);
                (Some("quit-restart"), self.menus.press("ButtonRestart"))
            }
            _ => return,
        };
        self.menu_script = Some((shell, step + 1));
        if let Some(name) = shot {
            self.capture = self.screenshot.as_deref().map(|p| suffixed(p, name));
        }
        self.handle_menu_event(event);
    }

    /// `restartMissionMenu`: the game ends without its score screen and
    /// the same one loads again behind the shell's loading message.
    fn restart_game(&mut self) {
        {
            let mut control = lock(&self.shared.control);
            control.restart = true;
            control.paused = false;
        }
        self.reset_game_state();
        if let Some(mut setup) = self.parked_setup.take() {
            setup.starting = true;
            self.setup = Some(setup);
        }
    }

    /// An interface sound (`AudioEventRTS` with no position).
    fn ui_sound(&mut self, event: &'static str) {
        if let Some(voices) = self.voices.as_mut() {
            voices.play_ui(event);
        }
    }

    /// `MSG_META_SELECT_HERO` (ctrl+H).
    fn select_hero(&mut self) {
        let Some((id, position)) = self.latest.as_ref().and_then(|l| l.hero) else {
            return;
        };
        self.select(&[id], true);
        self.radar_look_at(position);
    }

    /// `InGameUI::selectNextIdleWorker` (the idle worker button): with one
    /// object selected, the idle dozer after it in the list (wrapping),
    /// else the first; its container if it is inside one, and the camera
    /// looks at it.
    fn select_next_idle_worker(&mut self) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let workers = &latest.idle_workers;
        let Some(first) = workers.first() else {
            return;
        };
        let mut next = *first;
        if let [only] = latest.selected[..] {
            if let Some(i) = workers.iter().position(|w| w.id == only) {
                next = workers[(i + 1) % workers.len()];
            }
        }
        self.select(&[next.select], true);
        self.radar_look_at(next.position);
    }

    /// `MSG_META_VIEW_COMMAND_CENTER` (H).
    fn view_command_center(&mut self) {
        if let Some([x, y]) = self.latest.as_ref().and_then(|l| l.home) {
            self.radar_look_at([x, y, 0.0]);
        }
    }

    /// `MSG_META_VIEW_TEAMn` (alt and a digit): the camera on the team's
    /// last live object; team 0 does nothing (`group >= 1`).
    fn view_team(&mut self, team: usize) {
        if team == 0 {
            return;
        }
        if let Some(p) = self.latest.as_ref().and_then(|l| l.team_views[team]) {
            self.radar_look_at(p);
        }
    }

    /// `MSG_META_SAVE_VIEWn` (ctrl+F1..F8).
    fn save_view(&mut self, slot: usize) {
        self.views[slot] = self.camera;
        self.say("GUI:BookmarkXSet", &[&(slot + 1).to_string()]);
    }

    /// `MSG_META_VIEW_VIEWn` (F1..F8); an empty bookmark is the zero
    /// location, which this camera leaves alone.
    fn view_view(&mut self, slot: usize) {
        if let (Some(saved), Some(camera)) = (self.views[slot], &mut self.camera) {
            *camera = saved;
        }
    }

    /// `MSG_META_CAMERA_RESET` (keypad 5) and Home: the default height and
    /// angle over the same point.
    fn reset_camera(&mut self) {
        if let Some(camera) = &mut self.camera {
            camera.height = self.defaults[3];
            camera.yaw = self.defaults[1].to_radians();
        }
    }

    fn stop(&self) {
        if let Some(m) = self.message(MSG_DO_STOP) {
            self.send(m);
        }
    }

    /// A command bar button pressed, as `ControlBar::processCommandUI`
    /// turns it into a message (or the placement mode).
    fn press_button(&mut self, index: usize) {
        let Some(bar) = self.bar().cloned() else {
            return;
        };
        let Some(button) = bar.buttons.get(index) else {
            return;
        };
        if !button.enabled {
            return;
        }
        // `BuildAssistant::canMakeUnit`, as far as the window sees: the
        // queue's room, then the money.
        let money = self.latest.as_ref().map_or(0, |l| l.money);
        let short = button.cost > 0 && button.cost as u32 > money;
        match button.action {
            Action::Build { .. } if bar.queue.len() >= controlbar::MAX_BUILD_QUEUE => {
                self.say("GUI:ProductionQueueFull", &[]);
                return;
            }
            Action::Construct { .. } | Action::Build { .. } if short => {
                self.say("GUI:NotEnoughMoneyToBuild", &[]);
                return;
            }
            Action::Upgrade { .. } if short => {
                self.say("GUI:NotEnoughMoneyToUpgrade", &[]);
                return;
            }
            _ => {}
        }
        match button.action {
            Action::Construct { plan, template_id } => {
                self.placement = Some(Placement::new(
                    plan,
                    template_id,
                    bar.object,
                    button.view_angle,
                ));
                self.mouse_moved();
            }
            Action::Build { template_id, .. } => {
                // `pu->requestUniqueUnitID()`: the client's next id.
                let next = self.production_ids.entry(bar.object).or_insert(0);
                let id = (*next).max(bar.next_production_id);
                *next = id.wrapping_add(1);
                if let Some(mut m) = self.message(MSG_QUEUE_UNIT_CREATE) {
                    m.append_integer_argument(i32::from(template_id));
                    m.append_integer_argument(id as i32);
                    self.send(m);
                }
            }
            Action::Upgrade { key } => {
                if let Some(mut m) = self.message(MSG_QUEUE_UPGRADE) {
                    m.append_object_id_argument(bar.object);
                    m.append_integer_argument(key as i32);
                    self.send(m);
                }
            }
            Action::Sell => {
                if let Some(m) = self.message(MSG_SELL) {
                    self.send(m);
                }
            }
            Action::CancelConstruct => {
                if let Some(m) = self.message(MSG_DOZER_CANCEL_CONSTRUCT) {
                    self.send(m);
                }
            }
            Action::Stop => self.stop(),
            Action::Target { button: b } => {
                // `setGUICommand`: the next left click is the target.
                self.attack_armed = false;
                self.gui_cursors = Some(button.cursors.clone());
                self.gui_command = Some((
                    Pending {
                        button: b,
                        source: bar.object,
                    },
                    button.label.clone(),
                ));
            }
            Action::AttackMove => self.attack_armed = true,
            Action::Other => {}
            Action::SpecialPower { .. }
            | Action::Evacuate
            | Action::Exit { .. }
            | Action::HackInternet
            | Action::ToggleOvercharge
            | Action::SwitchWeapon { .. }
            | Action::FireWeapon { .. } => {
                let Some(human) = *lock(&self.shared.human) else {
                    return;
                };
                if let Some(m) = controlbar::button_message(&button.action, bar.object, human) {
                    self.send(m);
                }
            }
        }
    }

    /// A right click on a queued item: `MSG_CANCEL_UNIT_CREATE` or
    /// `MSG_CANCEL_UPGRADE`.
    fn cancel_queued(&mut self, index: usize) {
        let Some(item) = self.bar().and_then(|b| b.queue.get(index)).cloned() else {
            return;
        };
        let message = match item.upgrade_key {
            Some(key) => self.message(MSG_CANCEL_UPGRADE).map(|mut m| {
                m.append_integer_argument(key as i32);
                m
            }),
            None => self.message(MSG_CANCEL_UNIT_CREATE).map(|mut m| {
                m.append_integer_argument(item.production_id as i32);
                m
            }),
        };
        if let Some(m) = message {
            self.send(m);
        }
    }

    /// The placement follows the mouse; anchored, the mouse turns it.
    fn mouse_moved(&mut self) {
        let cursor = self.cursor;
        // `GWM_MOUSE_LEAVING`: a held button the mouse left comes up.
        if self.hud_pushed.is_some() && self.hud_push_at(cursor) != self.hud_pushed {
            self.hud_pushed = None;
        }
        // The cursor's hint, evaluated by the logic thread.
        let hover = (self.placement.is_none()
            && self.hud_hit(cursor).is_none()
            && self.generals.hit(cursor).is_none()
            && self.radar_point(cursor).is_none())
        .then(|| self.world_click(cursor))
        .flatten();
        *lock(&self.shared.hover) = hover;
        let ground = self.ground(cursor);
        let Some(placement) = &mut self.placement else {
            return;
        };
        match placement.anchor {
            None => placement.at = ground,
            Some(anchor) => {
                if let Some(g) = ground {
                    if flat(g, anchor) > 8.0 {
                        placement.angle = (g[1] - anchor[1]).atan2(g[0] - anchor[0]);
                    }
                }
            }
        }
    }

    /// The placement's latest answer, if it is for the current site.
    fn placement_answer(&self) -> Option<&Answer> {
        let query = self.placement.as_ref()?.query()?;
        self.latest
            .as_ref()?
            .placement
            .as_ref()
            .filter(|a| a.query == query)
    }

    /// `PlaceEventTranslator`'s release: a legal site sends
    /// `MSG_DOZER_CONSTRUCT(templateID, location, angle)` and leaves
    /// placement; an illegal one unhooks the anchor to try again.
    fn place(&mut self) {
        let Some(placement) = self.placement.clone() else {
            return;
        };
        let Some(query) = placement.query() else {
            return;
        };
        let legal = self.placement_answer().is_some_and(|a| a.legal);
        // `canMakeUnit` again: the money may have gone meanwhile.
        let affordable = self.bar().is_some_and(|b| {
            b.object == placement.builder
                && b.buttons.iter().any(|button| {
                    button.enabled
                        && button.action
                            == Action::Construct {
                                plan: placement.plan,
                                template_id: placement.template_id,
                            }
                })
        });
        if !(legal && affordable) {
            if !legal {
                // `displayCantBuildMessage`; the port's legality check
                // gives no reason, so the generic one.
                self.say("GUI:CantBuildThere", &[]);
            }
            if let Some(p) = &mut self.placement {
                p.anchor = None;
            }
            self.mouse_moved();
            return;
        }
        if let Some(mut m) = self.message(MSG_DOZER_CONSTRUCT) {
            m.append_integer_argument(i32::from(placement.template_id));
            m.append_location_argument(query.pos);
            m.append_real_argument(query.angle);
            self.send(m);
        }
        self.placement = None;
    }

    /// `--generals-shot`: from frame 45 the window opens and the first rank
    /// 1 science that can be bought is clicked, as a person would; at the
    /// frame the picture is taken.
    fn generals_shot_step(&mut self) {
        let Some((at, clicked, asked)) = self.generals_shot else {
            return;
        };
        let frame = self.latest.as_ref().map_or(0, |l| l.frame);
        if !clicked && frame >= 45 {
            self.generals.open = true;
            self.generals.star.flash = false;
            let slot = self
                .latest
                .as_ref()
                .and_then(|l| l.generals.as_ref())
                .and_then(|g| g.purchase.as_ref())
                .and_then(|p| {
                    p.ranks[0]
                        .iter()
                        .position(|b| b.as_ref().is_some_and(|b| b.enabled))
                });
            // The layout is the one last drawn: wait for the window.
            if let Some(r) = slot.and_then(|s| self.generals.layout.sciences[0].get(s).copied()) {
                self.click_at([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]);
                self.generals_shot = Some((at, true, asked));
            }
        }
        if !asked && frame >= at {
            self.capture = Some(self.screenshot.clone().unwrap_or_default());
            self.generals_shot = Some((at, true, true));
        }
    }

    /// A press on the general's window or shortcut bar.
    fn press_generals(&mut self, hit: generals::Hit) {
        let Some(human) = *lock(&self.shared.human) else {
            return;
        };
        let g = self.latest.as_ref().and_then(|l| l.generals.as_ref());
        match self.generals.press(g, hit, human) {
            generals::Press::Nothing => {}
            generals::Press::Send(m) => self.send(m),
            generals::Press::Target(pending, label) => {
                self.attack_armed = false;
                self.placement = None;
                self.gui_command = Some((pending, label));
            }
        }
    }

    fn left_down(&mut self) {
        let px = self.cursor;
        if self.ended.is_some() {
            return;
        }
        if let Some(hit) = self.generals.hit(px) {
            // The shortcut buttons' alt sound (`GUIGenShortcutClick`);
            // the general's window's are plain buttons.
            match hit {
                generals::Hit::Shortcut(_) => self.ui_sound("GUIGenShortcutClick"),
                generals::Hit::Window => {}
                _ => self.ui_sound("GUIClick"),
            }
            // A button goes down; `ButtonGeneral` and the purchase
            // window's act as they come up.
            if hit != generals::Hit::Window {
                let push = HudPush::Generals(hit);
                self.hud_pushed = Some(push);
                if push.clicks_on_release() {
                    return;
                }
            }
            self.press_generals(hit);
            return;
        }
        if let Some(view) = self.latest.as_ref().and_then(|l| l.observer.as_ref()) {
            if let Some(hit) = self.observer.hit(px) {
                // `ControlBarObserverSystem`'s `GBM_SELECTED`, as the
                // button goes down.
                self.hud_pushed = Some(HudPush::Observer(hit));
                self.observer.press(hit, view);
                *lock(&self.shared.observed) = self.observer.observed();
                self.ui_sound("GUIClick");
                return;
            }
        }
        if let Some(hit) = self.diplomacy.hit(px) {
            // `DiplomacySystem`'s `ButtonHide`: `HideDiplomacy`.
            if hit == diplomacy::Hit::Hide {
                self.ui_sound("GUIClick");
                self.diplomacy.hide();
            }
            return;
        }
        if let Some(name) = self.chrome_button(px) {
            // `GWM_LEFT_DOWN`: the button goes down with its click; the
            // `ON_MOUSE_DOWN` ones act now, the others as they come up.
            self.ui_sound("GUIClick");
            let push = HudPush::Chrome(name);
            self.hud_pushed = Some(push);
            if !push.clicks_on_release() {
                self.chrome_action(name);
            }
            return;
        }
        if self.placement.is_none() {
            if let Some(p) = self.radar_point(px) {
                // Without a radar the window eats the click (`LeftHUDInput`).
                if self.has_radar() {
                    self.radar_left(p);
                }
                return;
            }
        }
        if let Some(hit) = self.hud_hit(px) {
            if let Hit::Button(i) = hit {
                // `GWM_LEFT_DOWN`'s click, the bar's alt sound
                // (`GUICommandBarClick`), or `winPointInChild`'s disabled
                // click.
                let enabled = self.bar().and_then(|b| b.buttons.get(i)).map(|b| b.enabled);
                match enabled {
                    Some(true) => self.ui_sound("GUICommandBarClick"),
                    Some(false) => self.ui_sound("GUIClickDisabled"),
                    None => {}
                }
                // Held down (shown pushed) until the mouse comes up or
                // leaves it; a disabled window takes no input.
                if enabled == Some(true) {
                    self.hud_pushed = Some(HudPush::Command(i));
                }
                self.press_button(i);
            }
            return;
        }
        if let Some(p) = &mut self.placement {
            p.anchor = p.at;
            return;
        }
        self.drag = Some(px);
    }

    /// `ControlBarSystem`'s `GBM_SELECTED` for the bar's small buttons:
    /// the options one `ToggleQuitMenu`s.
    fn chrome_action(&mut self, name: &str) {
        if name == "ButtonOptions" && self.in_game() {
            let event = self.menus.toggle_quit_menu();
            self.handle_menu_event(event);
        }
        // `ToggleDiplomacy`; `ShowDiplomacy` waits out the quit menu.
        if name == "PopupCommunicator" && self.in_game() && !self.menus.is_open() {
            self.diplomacy.toggle();
        }
        // `ControlBarSystem`'s `buttonLargeID`.
        if name == "ButtonLarge" {
            self.toggle_bar_stage();
        }
        if name == "ButtonIdleWorker" && self.in_game() {
            let event = self.menus.hide_quit_menu();
            self.handle_menu_event(event);
            self.select_next_idle_worker();
        }
    }

    /// The HUD push button under `px`.
    fn hud_push_at(&self, px: [f32; 2]) -> Option<HudPush> {
        if let Some(hit) = self.generals.hit(px) {
            return (hit != generals::Hit::Window).then_some(HudPush::Generals(hit));
        }
        if self.latest.as_ref().is_some_and(|l| l.observer.is_some()) {
            if let Some(hit) = self.observer.hit(px) {
                return Some(HudPush::Observer(hit));
            }
        }
        if let Some(name) = self.chrome_button(px) {
            return Some(HudPush::Chrome(name));
        }
        match self.hud_hit(px) {
            Some(Hit::Button(i)) => Some(HudPush::Command(i)),
            _ => None,
        }
    }

    fn left_up(&mut self) {
        // `GWM_LEFT_UP`: the held button comes up, and one that acts as it
        // comes up does when the mouse is still on it.
        if let Some(push) = self.hud_pushed.take() {
            self.summon_clicks.reset();
            if push.clicks_on_release() && self.hud_push_at(self.cursor) == Some(push) {
                match push {
                    HudPush::Chrome(name) => self.chrome_action(name),
                    HudPush::Generals(hit) => self.press_generals(hit),
                    HudPush::Command(_) | HudPush::Observer(_) => {}
                }
            }
            return;
        }
        if self.placement.as_ref().is_some_and(|p| p.anchor.is_some()) {
            self.summon_clicks.reset();
            self.place();
            return;
        }
        if let Some(start) = self.drag.take() {
            let end = self.cursor;
            if (start[0] - end[0]).abs() + (start[1] - end[1]).abs() <= 6.0 {
                self.left_click(end);
            } else {
                self.summon_clicks.reset();
                self.box_select(start, end);
            }
        }
    }

    fn right_down(&mut self) {
        self.summon_clicks.reset();
        if self.placement.take().is_some() || self.ended.is_some() {
            return;
        }
        let px = self.cursor;
        if self.generals.hit(px).is_some() {
            return;
        }
        if let Some(p) = self.radar_point(px) {
            if self.has_radar() {
                self.radar_right(p);
            }
            return;
        }
        match self.hud_hit(px) {
            Some(Hit::Queue(i)) => {
                // The queue's buttons have no alt sound: `GUIClick`.
                self.ui_sound("GUIClick");
                self.cancel_queued(i);
            }
            Some(_) => {}
            None => self.right_click(px),
        }
    }

    /// Moves the mouse to `px` and clicks there, as a person would.
    fn click_at(&mut self, px: [f32; 2]) {
        self.cursor = px;
        self.mouse_moved();
        self.left_down();
        self.left_up();
    }

    fn screen_point(&self, view: &View, p: Vec3) -> Option<[f32; 2]> {
        let px = view.project(p)?;
        let on_screen = (0.0..view.width).contains(&px[0]) && (30.0..view.height).contains(&px[1]);
        (on_screen && self.hud_hit(px).is_none() && self.radar_point(px).is_none()).then_some(px)
    }

    /// The scripted check: click the dozer and move it; then build the
    /// power structure with it, queue a unit at the command centre, and
    /// check both are made and the money went down.
    fn autotest_step(&mut self) {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return;
        };
        let Some(test) = self.autotest.as_ref() else {
            return;
        };
        if self.capture.is_some() {
            return;
        }
        let frame = latest.frame;
        let mine = |pred: &dyn Fn(&PickObject) -> bool| -> Vec<PickObject> {
            latest
                .objects
                .iter()
                .filter(|o| o.own && pred(o))
                .cloned()
                .collect()
        };
        let money = latest.money;
        let selected = latest.selected.clone();
        let bar = latest.bar.clone();
        let computer = latest.computer.clone();
        let answer = self.placement_answer().cloned();
        let mut click = None;
        let mut right = None;
        let mut press = None;
        let mut hotkey: Option<char> = None;
        let mut capture = None;
        let mut moved = None;
        let mut built = None;
        let mut move_cursor = None;
        let mut team = None;
        let mut deselect = false;
        let mut radar_click: Option<[f32; 2]> = None;
        let mut group: Option<Vec<ObjectId>> = None;
        let mut camera_back = false;
        let next = match test.phase.clone() {
            Phase::Select if frame >= 15 => {
                let unit = mine(&|o| o.selectable && !o.structure)
                    .into_iter()
                    .max_by_key(|o| o.dozer);
                match unit.and_then(|u| self.screen_point(&view, u.center).map(|px| (u, px))) {
                    Some((unit, px)) => {
                        eprintln!(
                            "autotest: clicking {}unit {} at pixel {:.0},{:.0}",
                            if unit.dozer { "dozer " } else { "" },
                            unit.id,
                            px[0],
                            px[1]
                        );
                        click = Some(px);
                        Phase::WaitSelected {
                            id: unit.id,
                            since: frame,
                        }
                    }
                    None => Phase::Shot(Err("no own unit on screen to select".into())),
                }
            }
            Phase::WaitSelected { id, since } => {
                if selected.contains(&id) {
                    let unit = latest.objects.iter().find(|o| o.id == id);
                    // A spot 100 units from the unit on open ground, chosen
                    // in the world and then projected, so that it does not
                    // depend on the camera's height or pitch (a mod's
                    // higher camera put a fixed pixel offset on the
                    // command centre).
                    let target = unit.and_then(|u| {
                        (0..16)
                            .filter_map(|k| {
                                let angle = k as f32 * std::f32::consts::TAU / 16.0;
                                let spot = [
                                    u.position[0] + 100.0 * angle.cos(),
                                    u.position[1] + 100.0 * angle.sin(),
                                    u.position[2],
                                ];
                                let px = view.project(spot)?;
                                let margin = 40.0;
                                if px[0] < margin
                                    || px[1] < margin
                                    || px[0] > view.width - margin
                                    || px[1] > view.height - margin
                                    || self.hud_hit(px).is_some()
                                {
                                    return None;
                                }
                                let clear = latest
                                    .objects
                                    .iter()
                                    .map(|o| flat(o.position, spot))
                                    .fold(f32::INFINITY, f32::min);
                                Some((clear, px))
                            })
                            .max_by(|a, b| a.0.total_cmp(&b.0))
                            .map(|(_, px)| px)
                    });
                    match (unit, target) {
                        (Some(unit), Some(px)) => {
                            eprintln!(
                                "autotest: unit {id} selected at frame {frame}; right-clicking {:.0},{:.0}",
                                px[0], px[1]
                            );
                            right = Some(px);
                            Phase::Moving {
                                id,
                                start: unit.position,
                                dest: self.ground(px).unwrap_or(unit.position),
                                ordered: frame,
                            }
                        }
                        _ => Phase::Shot(Err("no ground beside the unit to click".into())),
                    }
                } else if frame > since + 60 {
                    Phase::Shot(Err(format!("unit {id} was not selected after 60 frames")))
                } else {
                    test.phase.clone()
                }
            }
            Phase::Moving {
                id,
                start,
                dest,
                ordered,
            } if frame >= ordered + test.frames => {
                let now = latest
                    .objects
                    .iter()
                    .find(|o| o.id == id)
                    .map(|o| o.position);
                let distance = now.map_or(0.0, |p| flat(p, start));
                let closer = now.map_or(0.0, |p| flat(start, dest) - flat(p, dest));
                let before = test.computer_start.clone().unwrap_or_default();
                let computer_moved = computer.iter().any(|(cid, p)| {
                    before
                        .iter()
                        .find(|(b, _)| b == cid)
                        .is_none_or(|(_, q)| flat(*p, *q) > 5.0)
                });
                let report = format!(
                    "unit {id} moved {distance:.1} ({closer:.1} closer to the target) in {} frames; computer objects {} -> {}{}",
                    frame - ordered,
                    before.len(),
                    computer.len(),
                    if computer_moved { ", the computer is acting" } else { "" },
                );
                eprintln!("autotest: {report}");
                if distance > 20.0 && closer > 20.0 && computer_moved {
                    moved = Some(report);
                    Phase::PressConstruct {
                        dozer: id,
                        since: frame,
                    }
                } else {
                    Phase::Shot(Err(report))
                }
            }
            Phase::PressConstruct { dozer, since } => {
                let button = bar.as_ref().filter(|b| b.object == dozer).and_then(|b| {
                    b.buttons.iter().position(|button| {
                        button.enabled
                            && button.economy
                            && matches!(button.action, Action::Construct { .. })
                    })
                });
                match (button, bar.as_ref()) {
                    (Some(i), Some(b)) => {
                        let Action::Construct { plan, .. } = b.buttons[i].action else {
                            unreachable!("a construct button");
                        };
                        // A button still waiting for a prerequisite, as
                        // its tooltip says.
                        if let Some(tip) = b
                            .buttons
                            .iter()
                            .find(|x| !x.requires.is_empty())
                            .and_then(|x| self.tooltip(x))
                        {
                            eprintln!(
                                "autotest: tooltip {}: {}",
                                tip.name,
                                tip.description.replace('\n', " / ")
                            );
                        }
                        // By its hotkey when its name marks one that is
                        // its own (`HotKeyManager` keeps the first).
                        let key = self
                            .csf(&b.buttons[i].text_label)
                            .as_deref()
                            .and_then(controlbar::hotkey_of);
                        let first = key.and_then(|key| {
                            b.buttons.iter().position(|o| {
                                self.csf(&o.text_label)
                                    .as_deref()
                                    .and_then(controlbar::hotkey_of)
                                    == Some(key)
                            })
                        });
                        match key {
                            Some(key) if first == Some(i) => {
                                eprintln!(
                                    "autotest: pressing {} (${}) with ${money} by its hotkey {key}",
                                    b.buttons[i].label, b.buttons[i].cost
                                );
                                hotkey = Some(key);
                            }
                            _ => {
                                eprintln!(
                                    "autotest: pressing {} (${}) with ${money}",
                                    b.buttons[i].label, b.buttons[i].cost
                                );
                                press = Some(i);
                            }
                        }
                        Phase::FindSite {
                            dozer,
                            plan,
                            candidate: 0,
                        }
                    }
                    _ if frame > since + 60 => {
                        Phase::Shot(Err("the dozer's bar has no power structure to build".into()))
                    }
                    _ => test.phase.clone(),
                }
            }
            Phase::FindSite {
                dozer,
                plan,
                candidate,
            } => {
                if self.placement.is_none() {
                    Phase::Shot(Err("pressing the button did not start placement".into()))
                } else if candidate >= 48 {
                    Phase::Shot(Err("no legal site found around the dozer".into()))
                } else {
                    // Sites on rings around the dozer, tried in turn.
                    let origin = latest
                        .objects
                        .iter()
                        .find(|o| o.id == dozer)
                        .map(|o| o.position);
                    let ring = 70.0 + (candidate / 12) as f32 * 30.0;
                    let a = (candidate % 12) as f32 / 12.0 * std::f32::consts::TAU;
                    let site = origin.map(|o| [o[0] + ring * a.cos(), o[1] + ring * a.sin(), o[2]]);
                    let px = site.and_then(|s| self.screen_point(&view, s));
                    let current = self.placement.as_ref().and_then(|p| p.at);
                    match (px, answer) {
                        (None, _) => Phase::FindSite {
                            dozer,
                            plan,
                            candidate: candidate + 1,
                        },
                        (Some(px), answer) => {
                            let here = current
                                .is_some_and(|c| self.ground(px).is_some_and(|g| flat(c, g) < 0.5));
                            if !here {
                                move_cursor = Some(px);
                                test.phase.clone()
                            } else if let Some(a) = answer {
                                if a.legal {
                                    eprintln!(
                                        "autotest: site {:.0},{:.0} is legal",
                                        a.query.pos[0], a.query.pos[1]
                                    );
                                    capture =
                                        self.screenshot.as_ref().map(|p| suffixed(p, "ghost"));
                                    Phase::ConfirmSite { plan }
                                } else {
                                    Phase::FindSite {
                                        dozer,
                                        plan,
                                        candidate: candidate + 1,
                                    }
                                }
                            } else {
                                test.phase.clone()
                            }
                        }
                    }
                }
            }
            Phase::ConfirmSite { plan } => {
                click = Some(self.cursor);
                eprintln!("autotest: placing at frame {frame}");
                Phase::Building { plan, since: frame }
            }
            Phase::Building { plan, since } => {
                let site = mine(&|o| o.template == plan);
                if site.iter().any(|o| !o.under_construction) {
                    let report =
                        format!("built structure {} in {} frames", site[0].id, frame - since);
                    eprintln!("autotest: {report}");
                    built = Some(report);
                    Phase::SelectFactory { since: frame }
                } else if frame > since + 3000 {
                    Phase::Shot(Err(format!(
                        "the structure was not finished in 3000 frames ({} placed)",
                        site.len()
                    )))
                } else {
                    test.phase.clone()
                }
            }
            Phase::SelectFactory { since } => {
                let cc = mine(&|o| o.command_center).into_iter().next();
                match (cc, bar.as_ref()) {
                    (Some(cc), Some(b)) if b.object == cc.id => {
                        let unit = b.buttons.iter().position(|button| {
                            button.enabled && matches!(button.action, Action::Build { .. })
                        });
                        match unit {
                            Some(i) => {
                                let Action::Build { unit, .. } = b.buttons[i].action else {
                                    unreachable!("a build button");
                                };
                                eprintln!(
                                    "autotest: queueing {} (${}) at the command centre",
                                    b.buttons[i].label, b.buttons[i].cost
                                );
                                press = Some(i);
                                Phase::Producing {
                                    factory: cc.id,
                                    unit,
                                    before: mine(&|o| o.template == unit).len(),
                                    since: frame,
                                    shot: false,
                                }
                            }
                            None => Phase::Shot(Err("the command centre builds nothing".into())),
                        }
                    }
                    (Some(cc), _) if frame <= since + 90 => {
                        if !selected.contains(&cc.id) {
                            if let Some(px) = self.screen_point(&view, cc.center) {
                                click = Some(px);
                            }
                        }
                        test.phase.clone()
                    }
                    _ => Phase::Shot(Err("could not select the command centre".into())),
                }
            }
            Phase::Producing {
                factory,
                unit,
                before,
                since,
                shot,
            } => {
                let now = mine(&|o| o.template == unit).len();
                let progress = bar
                    .as_ref()
                    .filter(|b| b.object == factory)
                    .and_then(|b| b.queue.first())
                    .map(|q| q.percent);
                if !shot && progress.is_some_and(|p| p > 25.0) {
                    capture = self.screenshot.as_ref().map(|p| suffixed(p, "hud"));
                    // The cursor on the unit's button shows its tooltip.
                    let button = bar.as_ref().and_then(|b| {
                        b.buttons.iter().position(
                            |x| matches!(x.action, Action::Build { unit: u, .. } if u == unit),
                        )
                    });
                    if let Some(r) = button.and_then(|i| self.layout.buttons.get(i)) {
                        move_cursor = Some([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]);
                    }
                    Phase::Producing {
                        factory,
                        unit,
                        before,
                        since,
                        shot: true,
                    }
                } else if shot && progress.is_none() && now > before {
                    // Seen in the queue, gone from it and one more unit:
                    // not a unit some other way made (a GLA stash's free
                    // worker).
                    let start = test.money_start.unwrap_or(0);
                    let report = format!(
                        "{}; {}; unit made in {} frames ({before} -> {now}); money {start} -> {money}",
                        test.moved,
                        test.built,
                        frame - since
                    );
                    eprintln!("autotest: unit made; checking teams and the radar");
                    if money < start {
                        Phase::Teams {
                            factory,
                            step: 0,
                            since: frame,
                            report,
                        }
                    } else {
                        Phase::Shot(Err(report))
                    }
                } else if frame > since + 3000 {
                    Phase::Shot(Err(format!(
                        "the unit was not made in 3000 frames (queue progress {progress:?})"
                    )))
                } else {
                    test.phase.clone()
                }
            }
            Phase::Teams {
                factory,
                step,
                since,
                report,
            } => {
                let advance = |step| Phase::Teams {
                    factory,
                    step,
                    since: frame,
                    report: report.clone(),
                };
                match step {
                    _ if frame > since + 90 => Phase::Shot(Err(format!(
                        "{report}; team/radar step {step} timed out (selected {selected:?})"
                    ))),
                    // ctrl+1 with the command centre selected.
                    0 if selected == [factory] => {
                        team = Some((1, true));
                        advance(1)
                    }
                    // A click on nothing clears the selection.
                    1 => {
                        deselect = true;
                        advance(2)
                    }
                    // 1 selects the team again.
                    2 if selected.is_empty() => {
                        team = Some((1, false));
                        advance(3)
                    }
                    3 if selected == [factory] => {
                        eprintln!("autotest: team 1 made and recalled at frame {frame}");
                        radar_click = Some(self.extent.map(|e| e / 2.0));
                        advance(4)
                    }
                    4 => {
                        let target = self.camera.map(|c| c.target).unwrap_or_default();
                        let centre = self.extent.map(|e| e / 2.0);
                        let off = (target[0] - centre[0]).hypot(target[1] - centre[1]);
                        let stayed = self
                            .autotest_camera
                            .is_some_and(|c| (target[0] - c[0]).hypot(target[1] - c[1]) < 1.0);
                        if !latest.has_radar && stayed {
                            // Without a radar the click is eaten
                            // (`LeftHUDInput`).
                            eprintln!("autotest: no radar yet, and the radar click was eaten");
                            capture = self.screenshot.as_ref().map(|p| suffixed(p, "radar"));
                            advance(5)
                        } else if latest.has_radar && off < 2.0 * MAP_XY_FACTOR {
                            eprintln!(
                                "autotest: a radar click moved the camera to the map's middle"
                            );
                            capture = self.screenshot.as_ref().map(|p| suffixed(p, "radar"));
                            advance(5)
                        } else {
                            Phase::Shot(Err(format!(
                                "{report}; the radar click left the camera {off:.0} from the middle"
                            )))
                        }
                    }
                    // Back at the base, a right click on open ground sets
                    // the command centre's rally point.
                    5 => {
                        camera_back = true;
                        advance(11)
                    }
                    11 => {
                        let (w, h) = self.renderer.as_ref().map_or((0, 0), |r| r.size());
                        right = Some([w as f32 * 0.72, h as f32 * 0.3]);
                        advance(6)
                    }
                    6 if !latest.rallies.is_empty() => {
                        eprintln!(
                            "autotest: rally point set; a dozer tries the command centre's site"
                        );
                        capture = self.screenshot.as_ref().map(|p| suffixed(p, "rally"));
                        advance(10)
                    }
                    10 => {
                        group = Some(mine(&|o| o.dozer).iter().map(|o| o.id).take(1).collect());
                        advance(7)
                    }
                    // Placement on the command centre is refused, with
                    // `displayCantBuildMessage`'s line.
                    7 if self.placement.is_none() => {
                        press = bar.as_ref().and_then(|b| {
                            b.buttons.iter().position(|button| {
                                button.enabled && matches!(button.action, Action::Construct { .. })
                            })
                        });
                        test.phase.clone()
                    }
                    7 => {
                        click = mine(&|o| o.id == factory)
                            .first()
                            .and_then(|cc| self.screen_point(&view, cc.position));
                        advance(8)
                    }
                    8 if self.messages.is_empty() => test.phase.clone(),
                    // Cancel the placement; select every unit.
                    8 => {
                        let (w, h) = self.renderer.as_ref().map_or((0, 0), |r| r.size());
                        right = Some([w as f32 * 0.72, h as f32 * 0.3]);
                        group = Some(
                            mine(&|o| o.selectable && !o.structure)
                                .iter()
                                .map(|o| o.id)
                                .collect(),
                        );
                        advance(9)
                    }
                    9 if selected.len() > 1
                        && bar.as_ref().is_some_and(|b| !b.group.is_empty()) =>
                    {
                        let header = bar.as_ref().map(|b| {
                            b.group
                                .iter()
                                .map(|g| format!("{} {}", g.count, g.label))
                                .collect::<Vec<_>>()
                                .join(", ")
                        });
                        Phase::Shot(Ok(format!(
                            "{report}; team 1 made with ctrl+1 and recalled with 1; radar click {}; \
                             rally line drawn; message \"{}\"; {} selected ({})",
                            if latest.has_radar {
                                "moved the camera"
                            } else {
                                "eaten without a radar"
                            },
                            self.messages.first().map_or("", |m| m.text.as_str()),
                            selected.len(),
                            header.unwrap_or_default()
                        )))
                    }
                    _ => test.phase.clone(),
                }
            }
            other => other,
        };
        if let Some(test) = self.autotest.as_mut() {
            if test.computer_start.is_none() && frame >= 15 {
                test.computer_start = Some(computer);
            }
            if test.money_start.is_none() && frame >= 15 {
                test.money_start = Some(money);
            }
            if let Some(m) = moved {
                test.moved = m;
            }
            if let Some(b) = built {
                test.built = b;
            }
            test.phase = next;
            if matches!(test.phase, Phase::Shot(_)) {
                capture = Some(self.screenshot.clone().unwrap_or_default());
            }
        }
        if let Some(px) = move_cursor {
            self.cursor = px;
            self.mouse_moved();
        }
        if let Some(key) = hotkey {
            // The key's release, as the window hears it.
            self.hotkey(&key.to_string());
        }
        if let Some(i) = press {
            // Through the same hit test a mouse click uses.
            if let Some(r) = self.layout.buttons.get(i).copied() {
                self.click_at([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]);
            }
        }
        if let Some(px) = click {
            self.click_at(px);
        }
        if let Some(px) = right {
            self.cursor = px;
            self.right_down();
        }
        if let Some((n, ctrl)) = team {
            // As the keyboard handler does with the modifier held.
            self.ctrl = ctrl;
            self.team_key(n);
            self.ctrl = false;
        }
        if deselect {
            self.select(&[], true);
        }
        if let Some(ids) = group {
            self.select(&ids, true);
        }
        if let (Some(world), Some(panel)) = (radar_click, self.radar_panel) {
            self.autotest_camera = self.camera.map(|c| c.target);
            self.click_at(radar::to_panel(&panel, self.extent, world));
        }
        if camera_back {
            if let (Some(camera), Some(target)) = (&mut self.camera, self.autotest_camera) {
                camera.target = target;
            }
        }
        self.capture = capture;
    }

    fn update_title(&mut self) {
        let (Some(window), Some(latest)) = (&self.window, &self.latest) else {
            return;
        };
        let paused = lock(&self.shared.control).paused;
        let seconds = latest.frame / 30;
        let title = format!(
            "Iron Dunes - skirmish - {}:{:02} - {} selected{}{}{}",
            seconds / 60,
            seconds % 60,
            latest.selected.len(),
            if self.attack_armed {
                " - attack-move: click a target"
            } else {
                ""
            },
            if self.placement.is_some() {
                " - placing: click to build, wheel turns, right click cancels"
            } else {
                ""
            },
            match self.ended {
                Some(outcome) => format!(" - {}", outcome.label()),
                None if self.stopped.is_some() =>
                    " - the game has stopped (see the terminal)".into(),
                None if paused => " - paused".into(),
                None => String::new(),
            },
        );
        if self.title.as_ref() != Some(&title) {
            window.set_title(&title);
            self.title = Some(title);
        }
    }

    /// The frame's boxes plus the drag box and the rally markers, and the
    /// waypoint and rally lines, which draw over the scene
    /// (`W3DWaypointBuffer`'s additive, `PASS_ALWAYS` line).
    fn overlay_boxes(&self) -> (Vec<BoxInstance>, Vec<BoxInstance>) {
        let Some(latest) = &self.latest else {
            return (Vec::new(), Vec::new());
        };
        let mut boxes = latest.drawn.boxes.clone();
        let mut lines = Vec::new();
        // Waypoint mode while Alt is held, else the rally lines; the marker
        // shows for a single selected object (`populateCommand`).
        let rings = latest.path_models.is_none();
        if self.alt {
            for path in &latest.waypoints {
                path_boxes(&mut lines, path, &self.grid, false);
                for p in path.iter().skip(1).filter(|_| rings) {
                    ring(
                        &mut boxes,
                        [p[0], p[1], self.grid.at(p[0], p[1])],
                        4.0,
                        [0.25, 0.5, 1.0],
                    );
                }
            }
        } else {
            for line in &latest.rallies {
                path_boxes(&mut lines, &line.points, &self.grid, false);
                for p in line.nodes.iter().filter(|_| rings) {
                    ring(
                        &mut boxes,
                        [p[0], p[1], self.grid.at(p[0], p[1])],
                        4.0,
                        [0.25, 0.5, 1.0],
                    );
                }
            }
            if rings && latest.selected.len() == 1 {
                if let Some(end) = latest.rallies.first().and_then(|l| l.points.last()) {
                    rally_marker(&mut boxes, *end, &self.grid);
                }
            }
        }
        // Retail marks a selected object with its health bar
        // (`Drawable::drawIconUI`) and no ring on the ground.
        if let Some(a) = self.drag {
            let b = self.cursor;
            if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 6.0 {
                let corners = [a, [b[0], a[1]], b, [a[0], b[1]], a];
                for edge in corners.windows(2) {
                    for i in 0..24 {
                        let t = i as f32 / 24.0;
                        let px = [
                            edge[0][0] + (edge[1][0] - edge[0][0]) * t,
                            edge[0][1] + (edge[1][1] - edge[0][1]) * t,
                        ];
                        if let Some(p) = self.ground(px) {
                            boxes.push(BoxInstance {
                                center: [p[0], p[1], p[2] + 0.5],
                                half: [1.2, 1.2, 0.5],
                                angle: 0.0,
                                colour: [0.85, 1.0, 0.85],
                            });
                        }
                    }
                }
            }
        }
        (boxes, lines)
    }

    /// The HUD: resources, health bars, the placement footprint and the
    /// command bar.
    fn hud_frame(&mut self, view: &View, view_proj: &[f32; 16], srgb: bool) -> HudFrame {
        // The HUD covers the screen; the tactical view only its top rows
        // while the control bar shows. Below the view's viewport nothing
        // 3D is drawn: the cleared back buffer shows under the bar.
        let screen_wh = self.screen_size();
        let mut frame = HudFrame::new(screen_wh[0], screen_wh[1], srgb);
        if view.height < screen_wh[1] {
            frame.rect(
                0.0,
                view.height,
                screen_wh[0],
                screen_wh[1] - view.height,
                [0.0, 0.0, 0.0, 1.0],
            );
        }
        // `InGameUI::m_mousedOverDrawableID`: the object under the cursor
        // while the left button is up and no window is under it
        // (`SelectionTranslator`'s `MSG_MOUSEOVER_DRAWABLE_HINT`).
        let over_window = controlbar::hit(&self.layout, self.cursor).is_some()
            || self.generals.hit(self.cursor).is_some()
            || self.radar_point(self.cursor).is_some();
        let inside = self.cursor_inside || self.scripted();
        let moused_over = (inside && self.drag.is_none() && !over_window)
            .then(|| {
                self.pick_target(self.cursor)
                    .filter(|o| o.has_health)
                    .map(|o| o.id)
            })
            .flatten();
        *lock(&self.shared.mouseover) = moused_over;
        let now_ms = self.started.elapsed().as_millis() as u64;
        let moved = std::mem::take(&mut self.mouse_moved_since_draw);
        self.tip_timer
            .update(&self.tip_style, now_ms, moved, moused_over);
        // `getZoom` over the camera offset `initHeightForMap` sets. Retail's
        // health bars at the default view are `getHealthBoxDimensions`'s
        // full width (a ranger's 40 pixels over the start at 1024x768, not
        // 40 / 1.34), so the offset is the ground level plus
        // `MaxCameraHeight`: the eye, at the offset times the zoom, sits
        // where the default height puts it either way.
        let zoom = self
            .camera
            .map_or(1.0, |c| icons::zoom(c.ground, c.height, self.defaults[3]));
        let construct_format = self
            .csf(b"CONTROLBAR:UnderConstructionDesc")
            .unwrap_or_else(|| "Building: %.0f%%".into());
        let power_name = self
            .csf(b"CONTROLBAR:Power")
            .unwrap_or_else(|| "Power".into());
        let power_format = self
            .csf(b"CONTROLBAR:PowerDescription")
            .unwrap_or_else(|| "Current Power: %d \\n Required Power: %d".into());
        let Some(latest) = &self.latest else {
            return frame;
        };
        // The scripts' fade covers the 3D view, under the interface.
        self.script_ui
            .draw_fade(&mut frame, screen_wh[0], screen_wh[1]);
        if let Some(answer) = self.placement_answer() {
            let [r, g, b] = placement::tint(answer.legal);
            frame.world_quad(view_proj, answer.footprint, [r, g, b, 0.35]);
        }
        // `Anim2DCollection::update` (in `GameClient::update`, before the
        // drawing) steps every icon instance.
        self.icons.update(latest.frame);
        // `Drawable::drawIconUI` for each drawn object: the human sees
        // its own and what is not fogged.
        for o in latest.objects.iter().filter(|o| o.own || o.on_radar) {
            let center = o
                .health_box
                .and_then(|_| view.project(o.health_box_at))
                .map(icons::screen_pixel);
            // `drawHealthBar`: only for the selected and the moused-over.
            if let (Some(center), Some(width)) = (center, o.health_box) {
                let shown = latest.selected.contains(&o.id) || moused_over == Some(o.id);
                if shown && o.has_health && !o.force_attackable {
                    let region = icons::health_region(center, width, zoom);
                    let state = icons::BarState {
                        ratio: o.health,
                        blue: o.bar_blue,
                        damage_state: o.damage_state,
                    };
                    icons::draw_health_bar(&mut frame, region, state);
                }
            }
            // `drawConstructPercent`: `Building: n%` on a site being built.
            if let (Some(percent), false) = (o.construction, o.sold) {
                if let Some(px) = view.project(o.geometry_center) {
                    let text = icons::construct_text(&construct_format, percent);
                    // `DrawableCaptionFont`: Arial 10, adjusted.
                    let scale = crate::font::adjusted_point_scale(10, screen_wh[0]);
                    icons::draw_construct_percent(
                        &mut frame,
                        icons::screen_pixel(px),
                        &text,
                        scale,
                    );
                }
            }
            // The icons below draw only on the living (and `health_box`
            // is `None` for `KINDOF_IGNORED_IN_GUI`).
            if !o.has_health {
                continue;
            }
            let Some(width) = o.health_box else {
                continue;
            };
            // `drawHealing`, `drawBombed`, `drawEnthusiastic` and
            // `drawDisabled`: the region is missing off screen.
            let region = center.map(|c| icons::health_region(c, width, zoom));
            self.icons.draw_object(
                &mut frame,
                &latest.anims,
                o.id,
                &o.icon,
                region,
                latest.frame,
            );
            // `drawAmmo`: the human's selected or moused-over object,
            // its pips from the bar's left end.
            let shown = latest.selected.contains(&o.id) || moused_over == Some(o.id);
            if let (true, true, Some(region), Some(ammo)) = (shown, o.own, region, o.ammo) {
                if let Some(at) = view.project(o.ammo_at) {
                    icons::draw_ammo(
                        &mut frame,
                        &latest.ammo_icons,
                        region,
                        icons::screen_pixel(at)[1],
                        o.ammo_offset,
                        ammo,
                    );
                }
            }
            // `drawContained`, after `drawAmmo` and for the same objects.
            if let (true, true, Some(region), Some(pips)) = (shown, o.own, region, o.contained) {
                if let Some(at) = view.project(o.contained_at) {
                    icons::draw_contained(
                        &mut frame,
                        &latest.pip_icons,
                        region,
                        icons::screen_pixel(at)[1],
                        o.contained_offset,
                        pips,
                    );
                }
            }
            if let Some(center) = center {
                let origin = icons::veterancy_origin(center, width, zoom);
                icons::draw_veterancy(&mut frame, &latest.veterancy_icons, o.veterancy, origin);
            }
        }
        // A destroyed drawable's icons go with it.
        let alive: HashSet<ObjectId> = latest.objects.iter().map(|o| o.id).collect();
        self.icons.retain(&alive);
        // The message area (`InGameUI::draw`): oldest at the top, from
        // `MessagePosition`, a black drop shadow at the line's alpha.
        let now = latest.frame;
        self.messages
            .retain(|m| message_alpha(now.saturating_sub(m.frame), MESSAGE_DELAY_MS) > 0);
        // `MessagePosition` is the top of the line's cell; Arial 10's
        // capitals start 3 pixels below it (retail 1.04 at 1024x768: the
        // tops at y 13). `MessageBold`: a second stroke a pixel right.
        let mut y = 10.0 + 3.0;
        for m in self.messages.iter().rev() {
            let a = f32::from(message_alpha(now.saturating_sub(m.frame), MESSAGE_DELAY_MS)) / 255.0;
            for dx in [0.0, 1.0] {
                frame.text(11.0 + dx, y + 1.0, 1.5, &m.text, [0.0, 0.0, 0.0, a]);
            }
            for dx in [0.0, 1.0] {
                frame.text(
                    10.0 + dx,
                    y,
                    1.5,
                    &m.text,
                    [m.colour[0], m.colour[1], m.colour[2], a],
                );
            }
            y += 14.0;
        }
        // `doLetterBoxMode`'s `HideControlBar`: the bar, its radar and the
        // general's button go.
        let bar_shown = !self.script_ui.control_bar_hidden();
        if !bar_shown {
            // `ShowControlBar` brings it back in its default stage.
            self.bar_low = None;
        }
        let bar_low = self.bar_is_low();
        let chrome = latest.chrome.clone().filter(|_| bar_shown);
        let [sw, sh] = screen_wh;
        // `ControlBarParent`'s place, which every bar window follows.
        let bar_dy = chrome
            .as_ref()
            .map_or(0, |c| bar_master_dy(c, bar_low, sw, sh));
        if let Some(c) = &chrome {
            c.set_master_dy(bar_dy);
        }
        // `WIN_STATE_HILITED`: the HUD button the mouse is on, while no
        // menu holds the mouse.
        let hovering = (self.cursor_inside || self.scripted()) && !self.menus.is_open();
        let hud_hover = hovering.then(|| self.hud_push_at(self.cursor)).flatten();
        let bar_hover = hovering.then(|| self.hud_hit(self.cursor)).flatten();
        let pushed = self.hud_pushed;
        let command_pushed = match pushed {
            Some(HudPush::Command(i)) => Some(i),
            _ => None,
        };
        if let Some(chrome) = &chrome {
            // `ControlBar.wnd` in its windows' order: the scheme's
            // background parts, the command buttons, the radar, the
            // experience bar, the right HUD, the small buttons, the
            // foreground parts, then the general's button, the money, the
            // power window and the bar's toggle.
            chrome.draw_background(&mut frame, sw, sh);
            self.layout = match &latest.bar {
                Some(bar) => {
                    let layout = controlbar::layout_in(bar, chrome, sw, sh);
                    controlbar::draw_in(
                        &mut frame,
                        bar,
                        &layout,
                        chrome,
                        bar_hover,
                        command_pushed,
                    );
                    if let Some(timer) = &bar.ocl_timer {
                        self.draw_ocl_timer(&mut frame, chrome, timer, sw, sh);
                    }
                    layout
                }
                None => Layout {
                    panel: chrome.rect("ControlBarParent", sw, sh).unwrap_or_default(),
                    ..Layout::default()
                },
            };
            // `CB_CONTEXT_OBSERVER_LIST` and the info window.
            if let Some(view) = &latest.observer {
                self.observer.pressed = match pushed {
                    Some(HudPush::Observer(hit)) => Some(hit),
                    _ => None,
                };
                self.observer
                    .draw(&mut frame, chrome, view, sw, sh, self.cursor);
                // `winSetTooltip`: a player button names its player.
                if let Some(name) = self.observer.tooltip(self.cursor, view) {
                    let [cx, cy] = self.cursor;
                    controlbar::draw_text_tip(&mut frame, [cx, cy + 20.0], name, "", sw);
                }
            }
        } else {
            if bar_shown {
                controlbar::draw_resources(&mut frame, screen_wh[0], latest.money);
            }
            self.layout = match latest.bar.as_ref().filter(|_| bar_shown) {
                Some(bar) => {
                    let layout = controlbar::layout(bar, screen_wh[0], screen_wh[1]);
                    let hover = controlbar::hit(&layout, self.cursor);
                    controlbar::draw(&mut frame, bar, &layout, hover);
                    layout
                }
                None => Layout::default(),
            };
        }
        // The radar.
        let radar_area = chrome.as_ref().and_then(|c| c.radar_area(sw, sh));
        let panel = match radar_area {
            Some(area) => crate::chrome::radar_fit(area, self.extent),
            None => radar::panel(self.extent, screen_wh[1]),
        };
        let corners = self
            .camera
            .map(|c| radar::view_corners(view, c.ground, c.far().min(4000.0)));
        let radar_on = self.script_ui.radar_shown(latest.has_radar) || latest.radar_forced;
        if let (Some([x, y, w, h]), true) = (radar_area, radar_on) {
            // `W3DRadar::draw`'s black bars beside the map.
            frame.rect(x, y, w, h, [0.0, 0.0, 0.0, 1.0]);
        }
        if bar_shown {
            radar::draw(
                &mut frame,
                &panel,
                self.extent,
                corners,
                radar_on,
                self.radar_shroud.as_ref(),
                chrome.is_none(),
                &self.radar_events,
                latest.frame,
            );
            self.radar_panel = Some(panel);
        } else {
            self.radar_panel = None;
        }
        if let Some(chrome) = &chrome {
            // `GeneralsExp` precedes `ExpBarForeground` in ControlBar.wnd.
            if let Some(g) = latest.generals.as_ref().filter(|g| g.active) {
                chrome.draw_gen_exp(&mut frame, sw, sh, g.progress);
            }
            chrome.draw_exp_bar(&mut frame, sw, sh);
            // The observer's bar shows only the portrait
            // (`setPortraitByObject`).
            let observed = latest.observer_portrait.as_ref();
            let selected = latest.bar.is_some() || observed.is_some();
            let queued = latest.bar.as_ref().is_some_and(|b| !b.queue.is_empty());
            // A factory with a queue shows it (`ProductionQueueWindow`,
            // drawn with the buttons) over the right HUD's own image, with
            // `WinUnitSelected` hidden.
            let portrait = match &latest.bar {
                Some(b) => b.portrait.as_ref(),
                None => observed.and_then(|p| p.image.as_ref()),
            };
            let overlay = match &latest.bar {
                Some(b) => b.portrait_overlay.as_ref(),
                None => observed.and_then(|p| p.overlay.as_ref()),
            };
            chrome.draw_right_hud(&mut frame, sw, sh, selected && !queued, portrait, overlay);
            let cameos = match &latest.bar {
                Some(b) => Some(&b.upgrade_cameos),
                None => observed.map(|p| &p.upgrade_cameos),
            };
            if let Some(cameos) = cameos.filter(|_| selected && !queued) {
                controlbar::draw_upgrade_cameos(&mut frame, cameos, chrome, sw, sh);
            }
            if let Some(bar) = &latest.bar {
                controlbar::draw_queue_in(&mut frame, bar, &self.layout, Some(chrome), bar_hover);
            }
            // The small buttons' hilite and selection.
            let is =
                |p: Option<HudPush>, name: &str| matches!(p, Some(HudPush::Chrome(n)) if n == name);
            let look =
                |name: &str| crate::chrome::Look::enabled(is(hud_hover, name), is(pushed, name));
            chrome.draw_side_buttons(
                &mut frame,
                sw,
                sh,
                !latest.idle_workers.is_empty(),
                latest.observer.is_some(),
                &look,
            );
            chrome.draw_foreground(&mut frame, sw, sh);
            let general_lit = latest
                .generals
                .as_ref()
                .is_some_and(|g| self.generals.star.update(g.rank, g.points, latest.frame));
            // `onPlayerRankChanged` and `onPlayerSciencePurchasePointsChanged`:
            // `setGroup("ControlBarArrow")` while the input is enabled.
            let handler = self
                .transitions
                .get_or_insert_with(|| chrome.transitions.clone());
            handler.arrow = chrome.arrow_source(sw, sh);
            if std::mem::take(&mut self.generals.star.arrow)
                && self.script_ui.input_enabled
                && latest.observer.is_none()
            {
                handler.set_group("ControlBarArrow", false);
            }
            // `GadgetButtonSetHiliteImage`: the button shows
            // `GeneralButtonHightlited` while the mouse is over it, and
            // `GeneralButtonPushed` while it is held.
            let [cx, cy] = self.cursor;
            let on = |name: &str| {
                hovering
                    && chrome
                        .rect(name, sw, sh)
                        .is_some_and(|[x, y, w, h]| cx >= x && cx < x + w && cy >= y && cy < y + h)
            };
            let general_hover = latest
                .generals
                .as_ref()
                .is_some_and(|g| g.purchase.is_some())
                && on("ButtonGeneral");
            // `setControlBarSchemeByPlayer`: the observer's bar disables
            // the general's button (`winEnable(FALSE)`).
            let general_enabled = latest.observer.is_none();
            let top_look = |name: &str| match name {
                "ButtonGeneral" => crate::chrome::Look {
                    enabled: general_enabled,
                    ..crate::chrome::Look::enabled(
                        general_hover,
                        pushed == Some(HudPush::Generals(generals::Hit::Toggle)),
                    )
                },
                _ => crate::chrome::Look::enabled(on(name), false),
            };
            chrome.draw_top_buttons(&mut frame, sw, sh, general_lit, bar_low, &top_look);
            // `MoneyDisplay`: `GUI:ControlBarMoneyDisplay` centred in the
            // window, white with a black drop.
            if let Some([x, y, w, h]) = chrome.rect("MoneyDisplay", sw, sh) {
                let format = self
                    .csf(b"GUI:ControlBarMoneyDisplay")
                    .unwrap_or_else(|| "$ %d".into());
                // `InGameUI::update`'s `moneyPlayer`: the observer's
                // look-at player; with none the display is not set.
                let money = match &latest.observer {
                    Some(view) => self.observer.money(view),
                    None => Some(latest.money),
                };
                let text =
                    money.map_or_else(String::new, |m| format.replacen("%d", &m.to_string(), 1));
                // The window's `HEADERTEMPLATE = "LabelSmall"`: Arial 8,
                // through `adjustFontSize`.
                let scale = crate::font::adjusted_point_scale(8, sw);
                let tw = HudFrame::text_width(&text, scale);
                let (tx, ty) = (x + (w - tw) / 2.0, y + (h - 7.0 * scale) / 2.0);
                frame.text(tx + 1.0, ty + 1.0, scale, &text, [0.0, 0.0, 0.0, 1.0]);
                frame.text(
                    tx,
                    ty,
                    scale,
                    &text,
                    [254.0 / 255.0, 254.0 / 255.0, 254.0 / 255.0, 1.0],
                );
            }
        }
        // `W3DPowerDraw`: the scheme's `PowerWindow`, its `PowerBarUL`/`LR`
        // scaled to the display (`ControlBarScheme::init`). Without the
        // bar's frame a dark box stands in for the art under it, left out
        // with no power at all (a GLA player's bar shows nothing).
        if let Some(bar) = latest.power_bar.as_ref().filter(|_| bar_shown) {
            let (mut pos, size) = bar.window([screen_wh[0], screen_wh[1]]);
            // `PowerWindow` is a child of `ControlBarParent`.
            pos[1] += bar_dy;
            let [x, y, w, h] = [pos[0], pos[1], size[0], size[1]].map(|v| v as f32);
            if latest.power != (0, 0) && chrome.is_none() {
                frame.rect(x - 2.0, y - 2.0, w + 4.0, h + 4.0, [0.05, 0.06, 0.08, 0.8]);
                frame.rect(x, y, w, h, [0.0, 0.0, 0.0, 0.9]);
            }
            power::draw(&mut frame, bar, pos, size, latest.power);
            // The `PowerWindow` tooltip: `CONTROLBAR:Power` and its
            // description, formatted with the production and consumption.
            let c = self.cursor;
            // With the bar's chrome, the build tooltip layout shows it.
            let inside = c[0] >= x && c[0] < x + w && c[1] >= y - 2.0 && c[1] < y + h + 2.0;
            if inside && chrome.is_none() {
                let description = power::description(&power_format, latest.power);
                controlbar::draw_text_tip(
                    &mut frame,
                    [x, y + h + 6.0],
                    &power_name,
                    &description,
                    screen_wh[0],
                );
            }
        }
        // `commandButtonTooltip`: the hovered button's popup, else the
        // bar's own windows' (`ControlBar::init`'s), in the build tooltip
        // layout when the bar has one. The general's purchase window and
        // shortcut buttons lie over the bar, so theirs come first. The
        // layout is drawn after the general's windows, over them.
        let popup = chrome.as_deref().and_then(|c| c.help_popup.as_ref());
        let generals_tip = if bar_shown && popup.is_some() {
            self.generals_tooltip(latest.generals.as_ref(), chrome.as_deref())
        } else {
            None
        };
        let mut build_tip: Option<(Option<usize>, controlbar::Tooltip)> = None;
        if let Some(bar) = latest.bar.as_ref().filter(|_| bar_shown) {
            let button = match controlbar::hit(&self.layout, self.cursor) {
                Some(Hit::Button(i)) => bar
                    .buttons
                    .get(i)
                    .and_then(|b| self.tooltip(b))
                    .map(|tip| (i, tip)),
                _ => None,
            };
            let chrome_tip = || {
                let (c, p) = chrome.as_deref().zip(popup)?;
                hovering
                    .then(|| self.chrome_tooltip(c, p, latest.power, sw, sh))
                    .flatten()
            };
            // `showBuildTooltipLayout`'s wait, by the window's
            // `TOOLTIPDELAY` (the command buttons' 1, the money's and
            // power's 100, the others' -1).
            let delay = |name: &str, fallback: i32| {
                chrome
                    .as_deref()
                    .and_then(|c| c.tooltip_delay(name))
                    .unwrap_or(fallback)
            };
            let (under, tip) = match (generals_tip.clone(), button) {
                (Some((window, delay, tip)), _) => (Some((window, delay)), Some((None, tip))),
                (None, Some((i, tip))) => (
                    Some((
                        controlbar::TipWindow::Button(i),
                        delay(&format!("ButtonCommand{:02}", i + 1), 1),
                    )),
                    Some((Some(i), tip)),
                ),
                (None, None) => match popup.and(chrome_tip()) {
                    Some((name, tip)) => (
                        Some((controlbar::TipWindow::Chrome(name), delay(name, -1))),
                        Some((None, tip)),
                    ),
                    None => (None, None),
                },
            };
            let under = under.map(|(w, d)| (w, d, controlbar::is_push_button(w)));
            let replay = *lock(&self.shared.replay_playback);
            let dirty = Self::tooltip_ui_dirty(
                &mut self.tooltip_ui,
                self.ui_marks,
                &latest.selected,
                Some(bar),
                latest.generals.as_ref(),
            );
            let now = self.tooltip_clock.elapsed().as_millis() as u32;
            if self.tooltip_wait.frame(under, replay, dirty, now) {
                build_tip = tip;
            }
        } else {
            let dirty = Self::tooltip_ui_dirty(
                &mut self.tooltip_ui,
                self.ui_marks,
                &latest.selected,
                None,
                latest.generals.as_ref(),
            );
            let now = self.tooltip_clock.elapsed().as_millis() as u32;
            let replay = *lock(&self.shared.replay_playback);
            let under = generals_tip
                .as_ref()
                .map(|(w, d, _)| (*w, *d, controlbar::is_push_button(*w)));
            if self.tooltip_wait.frame(under, replay, dirty, now) {
                build_tip = generals_tip.map(|(_, _, tip)| (None, tip));
            }
        }
        if let Some(window) = chrome.as_deref().and_then(|c| c.diplomacy.as_ref()) {
            let multiplayer = !latest.diplomacy.is_empty();
            self.diplomacy.draw(
                &mut frame,
                window,
                &latest.diplomacy,
                multiplayer,
                screen_wh[0],
                screen_wh[1],
                self.cursor,
            );
        }
        if bar_shown {
            self.generals.pressed = match pushed {
                Some(HudPush::Generals(hit)) => Some(hit),
                _ => None,
            };
            self.generals.draw(
                &mut frame,
                latest.generals.as_ref(),
                screen_wh[0],
                screen_wh[1],
                self.cursor,
                chrome.as_deref(),
            );
        }
        match (build_tip, popup) {
            (Some((_, tip)), Some(p)) => p.draw(&mut frame, &tip, sw, sh, bar_dy as f32),
            (Some((Some(i), tip)), None) => {
                controlbar::draw_tooltip(&mut frame, &self.layout, i, &tip, screen_wh[0])
            }
            _ => {}
        }
        // Retail shows the hint and a button's mode with the cursor alone
        // (`InGameUI::updateCursor`), never as text beside it.
        let input = self.script_ui.input_enabled;
        // `Mouse::drawTooltip` for the moused-over object.
        if let Some(tip) = latest.tip.as_ref().filter(|t| Some(t.id) == moused_over) {
            if self.placement.is_none() && input {
                self.tip_timer.draw(
                    &mut frame,
                    &self.tip_style,
                    tip,
                    self.cursor,
                    [screen_wh[0], screen_wh[1]],
                    now_ms,
                );
            }
        }
        // `InGameUI::draw`'s military subtitle and named timers, the
        // popup, then the display's letterbox over them.
        self.script_ui.draw_text(
            &mut frame,
            screen_wh[0],
            screen_wh[1],
            latest.frame,
            &latest.counters,
        );
        // `drawFloatingText`.
        crate::world_text::draw_labels(&mut frame, &latest.floating, view_proj, screen_wh);
        // `postDraw`'s superweapon timers, unless a script hid them.
        if self.script_ui.show_superweapons() {
            crate::superweapons::draw(&mut frame, &latest.superweapons, screen_wh[0], screen_wh[1]);
        }
        self.script_ui
            .draw_popup(&mut frame, screen_wh[0], screen_wh[1]);
        self.script_ui
            .draw_letterbox(&mut frame, screen_wh[0], screen_wh[1]);
        // `TheTransitionHandler`: updated with the window manager, each
        // draw of a script's run, else 30 a second; drawn over the
        // windows.
        let per_draw = self.scripted();
        if let Some(h) = self.transitions.as_mut() {
            let steps = if per_draw {
                1
            } else {
                let now = Instant::now();
                let (at, owed) = self.transition_clock.unwrap_or((now, 0.0));
                let owed = owed + (now - at).as_secs_f32() * 30.0;
                let steps = owed.floor().min(4.0);
                self.transition_clock = Some((now, (owed - steps).min(1.0)));
                steps as usize
            };
            for _ in 0..steps {
                h.update();
            }
            h.draw_arrows(&mut frame);
        }
        let score_shown =
            (latest.outcome.is_some() || latest.exited) && lock(&self.shared.status).grace_done;
        if !score_shown {
            self.score_reveal = None;
        }
        if let (true, Some(screen)) = (score_shown, latest.score_screen.as_deref()) {
            let label = self.continue_label();
            // `ScoreScreenShow` moves a window manager update at a time:
            // each draw of a script's run, else 30 a second.
            let per_draw = self.scripted();
            let (f, clock) = self.score_reveal.get_or_insert((0, None));
            if per_draw {
                *f += 1;
            } else {
                let now = Instant::now();
                let (at, owed) = clock.unwrap_or((now, 1.0));
                let owed = owed + (now - at).as_secs_f32() * 30.0;
                let steps = owed.floor().min(4.0);
                *clock = Some((now, owed - steps));
                *f += steps as i32;
            }
            let reveal = *f;
            score::draw(
                &mut frame,
                screen,
                &latest.scores,
                &latest.advice,
                screen_wh[0],
                screen_wh[1],
                label.as_deref(),
                Some(reveal),
            );
        } else if let Some(outcome) = latest.outcome {
            endgame::draw(
                &mut frame,
                outcome,
                latest.end_screen.as_deref(),
                screen_wh[0],
                screen_wh[1],
                latest.frame / 30,
            );
        }
        // The quit menu, the options and their message boxes over it all.
        self.menus
            .draw(&mut frame, screen_wh[0], screen_wh[1], self.cursor);
        frame
    }

    /// A redraw, timed for the scripted game's report.
    fn redraw(&mut self) -> io::Result<()> {
        let begun = Instant::now();
        self.blend_models(begun);
        let result = self.draw_frame();
        let took = begun.elapsed().as_secs_f32();
        let playing = self.latest.as_ref().is_some_and(|l| l.frame > 60);
        if let (Some(game), true) = (&mut self.game, playing) {
            game.redraws += 1;
            game.redraw_total += took;
            game.redraw_worst = game.redraw_worst.max(took);
            game.redraw_slow += u32::from(took > 1.0 / 30.0);
            game.blended = self.interp.blended_draws;
        }
        result
    }

    /// Uploads the posed models' bones blended between the last two logic
    /// frames for this draw ([`crate::interpolate`]), or the newest frame's
    /// once the blend has reached it.
    fn blend_models(&mut self, now: Instant) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        match self.interp.blend(now) {
            Some(mut palette) => {
                palette.extend(self.ghost_bones.iter().copied());
                self.blended_last = renderer.set_bones(&palette);
            }
            None if self.blended_last => {
                if let Some(latest) = &self.latest {
                    let mut palette = latest.drawn.palette.clone();
                    palette.extend(self.ghost_bones.iter().copied());
                    renderer.set_bones(&palette);
                }
                self.blended_last = false;
            }
            None => {}
        }
    }

    /// The setup screen, alone in the window. A scripted run saves it as
    /// `<screenshot>-setup.png` and starts with its defaults.
    fn draw_setup(&mut self) -> io::Result<()> {
        let load_pass = self.script_load_pass();
        let load_take = std::mem::take(&mut self.load_take);
        let (Some(renderer), Some(hud), Some(setup)) =
            (&mut self.renderer, self.hud.clone(), &mut self.setup)
        else {
            return Ok(());
        };
        // The load screen's updates first, so the textures they bring are
        // added for this draw.
        {
            let mut status = lock(&self.shared.status);
            // A shell script's load screen draws one update a pass, as
            // retail's `LoadScreen::update` services the OS and draws
            // ([`Self::script_load_pass`]); else all that came.
            let updates = match load_pass {
                Some(ScriptLoad::Update) if load_take => status.load.pop(),
                Some(_) => Vec::new(),
                None => status.load.events.drain(..).collect(),
            };
            drop(status);
            for update in updates {
                match update {
                    LoadUpdate::Resolved(game) => setup.resolve_load_screen(&game),
                    LoadUpdate::Progress(percent) => setup.set_load_progress(percent),
                }
            }
        }
        for (id, texture) in setup
            .take_hud_textures()
            .into_iter()
            .chain(self.menus.take_hud_textures())
        {
            hud.add_texture(id, &texture);
        }
        if let Some(picture) = setup.preview_texture() {
            hud.add_texture(crate::setup::PREVIEW_TEXTURE, &picture);
        }
        // `IRON_DUNES_DEBUG_MENUS`: the main menu's options, then its quit
        // box, each saved, before the walk goes on.
        let menu_shot = match self.menu_script {
            Some((step, game)) if self.setup_shot == 0 && !self.replayed && step < 3 => {
                self.menus.close();
                self.menu_script = Some((step + 1, game));
                match step {
                    0 => {
                        self.menus.open_options();
                        Some("menu-options")
                    }
                    1 => self.menus.confirm_quit().then_some("menu-quit"),
                    _ => None,
                }
            }
            _ => None,
        };
        let (w, h) = renderer.size();
        let mut frame = HudFrame::new(w as f32, h as f32, hud.srgb());
        let menus_up = self.menus.is_open();
        let cursor = if menus_up { [-1.0, -1.0] } else { self.cursor };
        setup.draw(&mut frame, w as f32, h as f32, cursor);
        if load_pass == Some(ScriptLoad::Black) {
            // `startNewGame` hides the shell and draws with
            // `m_loadScreenRender` before the load screen's first update.
            frame.rect(0.0, 0.0, w as f32, h as f32, [0.0, 0.0, 0.0, 1.0]);
        }
        lock(&self.shared.shell_sounds).append(&mut setup.sounds);
        // The LAN lobby polls each shell tick, and keeps the shell drawing.
        if let Some(crate::setup::Action::Start(choice)) = setup.lan_tick() {
            *lock(&self.shared.setup) = Some(*choice);
        }
        if setup.in_lan() {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        self.menus.draw(&mut frame, w as f32, h as f32, self.cursor);
        *lock(&hud.frame) = frame;
        let scripted = self.autotest.is_some() || self.game.is_some() || self.end_check;
        const SHOTS: [&str; 3] = ["setup", "setup-options", "setup-maps"];
        let stage = usize::from(self.setup_shot);
        let walk = self
            .campaign_walk
            .clone()
            .filter(|_| scripted && !self.replayed && menu_shot.is_none());
        let name = menu_shot.or_else(|| {
            if walk.is_some() {
                // The load screen is saved once.
                if setup.starting {
                    return (self.setup_shot == 0).then_some("setup-loading");
                }
                return Some(setup.shot_name());
            }
            (scripted && stage < SHOTS.len() && !setup.starting && !self.replayed)
                .then(|| SHOTS[stage])
        });
        let capture = self.shell_capture.take().or_else(|| {
            name.and_then(|name| self.screenshot.as_deref().map(|p| suffixed(p, name)))
        });
        renderer.set_screen_filter(Default::default(), false);
        let shot = renderer.draw(&IDENTITY, capture.is_some())?;
        if let (Some((width, height, pixels)), Some(path)) = (shot, capture) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let image = Image {
                width,
                height,
                pixels,
            };
            std::fs::write(&path, image.to_png())?;
            eprintln!("screenshot written to {}", path.display());
        }
        if menu_shot.is_some() {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            return Ok(());
        }
        if let Some((campaign, difficulty, general)) = walk {
            if setup.starting {
                self.setup_shot = 1;
            } else {
                if let Some(crate::setup::Action::Start(choice)) =
                    setup.script_campaign_step(&campaign, difficulty, general)
                {
                    if let Some(game) = &choice.campaign {
                        eprintln!(
                            "setup: starting {} mission {}",
                            String::from_utf8_lossy(&game.campaign),
                            game.mission + 1
                        );
                    }
                    *lock(&self.shared.setup) = Some(*choice);
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            return Ok(());
        }
        if scripted && stage + 1 < SHOTS.len() && !self.replayed {
            self.setup_shot += 1;
            if stage == 0 {
                setup.script_seats();
            }
            setup.screen = if stage == 0 {
                crate::setup::Screen::Options
            } else {
                crate::setup::Screen::MapSelect
            };
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        } else if scripted && !setup.starting {
            self.setup_shot = SHOTS.len() as u8;
            setup.screen = crate::setup::Screen::Options;
            if let Some(crate::setup::Action::Start(choice)) = setup.start() {
                eprintln!(
                    "setup: starting {}",
                    String::from_utf8_lossy(&choice.game.game_info.map)
                );
                *lock(&self.shared.setup) = Some(*choice);
            }
        }
        Ok(())
    }

    /// The score screen is up: the game is decided and its grace run.
    fn score_shown(&self) -> bool {
        (self.ended.is_some() || self.exited)
            && lock(&self.shared.status).grace_done
            && self
                .latest
                .as_ref()
                .is_some_and(|l| l.score_screen.is_some())
    }

    /// The score screen's `ButtonOk`: back to the shell's main menu
    /// (`TheShell->showShell`) for the next game, or out without a shell.
    fn leave_score_screen(&mut self, event_loop: &ActiveEventLoop) {
        if !self.back_to_shell() {
            lock(&self.shared.control).quit = true;
            event_loop.exit();
        }
    }

    /// The finished game ends and the shell's main menu is back; false
    /// without a shell.
    fn back_to_shell(&mut self) -> bool {
        let Some(mut setup) = self.parked_setup.take() else {
            return false;
        };
        lock(&self.shared.control).leave = true;
        self.reset_game_state();
        setup.back_to_menu();
        self.setup = Some(setup);
        if let Some(window) = &self.window {
            window.set_title("Iron Dunes - skirmish");
            window.request_redraw();
        }
        true
    }

    /// The finished game's state, window and shared, goes with it.
    fn reset_game_state(&mut self) {
        *lock(&self.shared.status) = Status::default();
        // The next game's library numbers its textures and models from 0.
        if let Some(renderer) = &mut self.renderer {
            renderer.forget_game_assets();
        }
        lock(&self.shared.orders).clear();
        lock(&self.shared.clicks).clear();
        *lock(&self.shared.human) = None;
        *lock(&self.shared.placement) = None;
        *lock(&self.shared.hover) = None;
        *lock(&self.shared.mouseover) = None;
        self.camera = None;
        self.grid = HeightGrid::default();
        self.latest = None;
        self.drag = None;
        self.attack_armed = false;
        self.placement = None;
        self.layout = Layout::default();
        self.production_ids.clear();
        self.held.clear();
        self.title = None;
        self.stopped = None;
        self.stop_report = None;
        self.messages.clear();
        self.radar_events.clear();
        self.diplomacy.hide();
        self.defeat_told.clear();
        self.tip_timer = mouse_tip::Timer::default();
        self.icons = anim2d::Icons::default();
        self.scrolling = None;
        self.capture = None;
        self.radar_panel = None;
        self.bar_low = None;
        self.radar_shroud = None;
        self.ended = None;
        self.end_captured = false;
        self.gui_command = None;
        self.gui_cursors = None;
        self.context_log.clear();
        self.generals = generals::Ui::default();
        self.views = [None; 8];
        self.autotest_camera = None;
        self.exited = false;
        self.menus.close();
        self.script_ui = script_ui::ScriptUi::default();
        self.script_tick = 0;
        self.pose_serial = 0;
        *lock(&self.shared.view_pose) = None;
        *lock(&self.shared.view_region) = None;
        if let Some(window) = &self.window {
            window.set_cursor_visible(true);
        }
    }

    fn setup_action(&mut self, action: Option<crate::setup::Action>, event_loop: &ActiveEventLoop) {
        match action {
            Some(crate::setup::Action::Start(choice)) => {
                *lock(&self.shared.setup) = Some(*choice);
            }
            Some(crate::setup::Action::Quit) => {
                // Without the message box's layout the exit is at once.
                if !self.menus.confirm_quit() {
                    lock(&self.shared.control).quit = true;
                    event_loop.exit();
                }
            }
            Some(crate::setup::Action::Options) => self.menus.open_options(),
            // `MessageBoxYesNo` over the replay list; the banner without
            // the layout.
            Some(crate::setup::Action::AskReplay { delete }) => {
                if !self.menus.confirm_replay(delete) {
                    if let Some(setup) = &mut self.setup {
                        setup.replay_question();
                    }
                }
            }
            // The main menu's `SaveLoad.wnd`: the logic thread, waiting in
            // the shell, resumes the saved game.
            Some(crate::setup::Action::Load(file)) => match crate::save_play::load(&file) {
                Ok((start, save)) => {
                    eprintln!("load: {}", file.display());
                    *lock(&self.shared.load_request) = Some((start, Box::new(save)));
                    if let Some(setup) = &mut self.setup {
                        setup.starting = true;
                    }
                }
                Err(error) => eprintln!("load: {}: {error}", file.display()),
            },
            // `ReplayMenu.wnd`'s load: the logic thread, waiting in the
            // shell, plays the replay back.
            Some(crate::setup::Action::Replay(file)) => {
                eprintln!("replay: {}", file.display());
                *lock(&self.shared.replay_request) = Some(file);
            }
            None => {}
        }
    }

    fn draw_frame(&mut self) -> io::Result<()> {
        if self.setup.is_some() {
            if self.camera.is_none() {
                return self.draw_setup();
            }
            self.parked_setup = self.setup.take();
        }
        self.menu_script_step();
        if self.setup.is_some() {
            // The scripted restart is loading the game again.
            return Ok(());
        }
        let dt = self.last_redraw.elapsed().as_secs_f32().min(0.1);
        self.last_redraw = Instant::now();
        *lock(&self.shared.radius_aim) = self.radius_aim();
        // Save and load while the game can be saved and takes input.
        self.menus.save_description = lock(&self.shared.save_description)
            .clone()
            .filter(|_| self.in_game() && self.script_ui.input_enabled);
        self.menus.set_no_save(*lock(&self.shared.no_save_quit));
        let menus_up = self.menus.is_open();
        let edge = match (
            &self.renderer,
            !self.scripted()
                && !self.capture_run
                && !self.end_check
                && !menus_up
                && self.script_ui.input_enabled,
        ) {
            (Some(renderer), true) => {
                let (w, h) = renderer.size();
                input::edge_scroll(self.cursor, [w as f32, h as f32], self.cursor_inside)
            }
            _ => [0.0, 0.0],
        };
        let scroll_scale = self.menus.scroll_scale();
        if let Some(camera) = &mut self.camera {
            // The options' scroll speed scales the keyboard and edge
            // scroll.
            let rate = camera.height * 1.5 * dt * scroll_scale;
            let held = |k: &str| self.held.contains(k);
            let (mut right, mut forward) = (edge[0] * rate, edge[1] * rate);
            if held("left") {
                right -= rate;
            }
            if held("right") {
                right += rate;
            }
            if held("up") {
                forward += rate;
            }
            if held("down") {
                forward -= rate;
            }
            camera.pan(right, forward);
            // `InGameUI::isScrolling`, on the screen (y down).
            self.scrolling = (right != 0.0 || forward != 0.0).then_some([right, -forward]);
            // `InGameUI::update`'s keyboard camera, per 30 Hz frame:
            // `KeyboardCameraRotateSpeed` radians, `View::zoomIn` 10 units.
            let frames = 30.0 * dt;
            if held("kp4") && !held("kp6") {
                camera.yaw -= KEYBOARD_CAMERA_ROTATE_SPEED * frames;
            }
            if held("kp6") && !held("kp4") {
                camera.yaw += KEYBOARD_CAMERA_ROTATE_SPEED * frames;
            }
            let zoom = match (held("kp8"), held("kp2")) {
                (true, false) => -10.0,
                (false, true) => 10.0,
                _ => 0.0,
            };
            if zoom != 0.0 {
                camera.height = (camera.height + zoom * frames)
                    .clamp(self.defaults[2] * 0.25, self.defaults[3] * 8.0);
            }
        }
        *lock(&self.shared.placement) = self.placement.as_ref().and_then(Placement::query);
        let (boxes, lines) = self.overlay_boxes();
        let (Some(view), Some(camera)) = (self.view(), self.camera) else {
            return Ok(());
        };
        let view_proj = camera.view_proj(&view, self.screen_size()[1]);
        self.update_cursor();
        crate::audio::set_camera(
            [camera.target[0], camera.target[1], camera.ground],
            camera.eye(),
        );
        if let Some(hud) = self.hud.clone() {
            for (id, texture) in self.menus.take_hud_textures() {
                hud.add_texture(id, &texture);
            }
            let mut frame = self.hud_frame(&view, &view_proj, hud.srgb());
            if let Some(renderer) = &self.renderer {
                let (w, h) = renderer.size();
                crate::setup::lan_shell::draw_overlay(&mut frame, w as f32, h as f32);
                if let Some(message) = &self.stopped {
                    draw_stop_banner(
                        &mut frame,
                        w as f32,
                        h as f32,
                        message,
                        self.stop_report.as_deref(),
                    );
                }
            }
            if let Some(path) = crate::setup::lan_shell::lan_overlay::take_shot() {
                self.capture = Some(path);
            }
            *lock(&hud.frame) = frame;
        }
        let capture = self.capture.clone();
        // `--record`: each logic frame of the ranges once.
        let record = self.latest.as_ref().map(|l| l.frame).filter(|&frame| {
            self.recorder.as_ref().is_some_and(|r| r.last < Some(frame))
                && (self.record_frames.is_empty()
                    || self
                        .record_frames
                        .iter()
                        .any(|&(a, b)| (a..=b).contains(&frame)))
        });
        let Some(renderer) = &mut self.renderer else {
            return Ok(());
        };
        renderer.set_boxes_with_top(&boxes, &lines);
        let (right, up) = camera.axes();
        renderer.set_camera_axes(right, up);
        let (filter, skip) = self.screen_filter.clone();
        renderer.set_screen_filter(filter, skip);
        let shot = renderer.draw(&view_proj, capture.is_some() || record.is_some())?;
        if let (Some(frame), Some((width, height, pixels)), Some(recorder)) =
            (record, &shot, &mut self.recorder)
        {
            recorder.write(*width, *height, pixels)?;
            recorder.last = Some(frame);
            lock(&self.shared.status).recorded = Some(frame);
        }
        if let (Some((width, height, pixels)), Some(path)) = (shot, capture) {
            self.capture = None;
            if !path.as_os_str().is_empty() {
                let image = Image {
                    width,
                    height,
                    pixels,
                };
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&path, image.to_png())?;
                eprintln!("screenshot written to {}", path.display());
            }
            if let Some(test) = &mut self.autotest {
                if let Phase::Shot(result) = &test.phase {
                    test.result = Some(result.clone());
                    lock(&self.shared.control).quit = true;
                }
            }
            if self.end_check && (self.ended.is_some() || self.exited) {
                // A mission's score screen continues to the next mission,
                // which is played to its end.
                let next = self.campaign_continue().and_then(|c| c.game().cloned());
                if !self.replayed && next.is_some() {
                    self.replayed = true;
                    eprintln!("debug: the score screen continues");
                    self.continue_campaign();
                    return Ok(());
                }
                // Under the shell the first game's score screen goes back to
                // the main menu and a second game is played to its end.
                if !self.replayed && self.parked_setup.is_some() {
                    self.replayed = true;
                    eprintln!("debug: back to the main menu for a second game");
                    self.back_to_shell();
                    return Ok(());
                }
                lock(&self.shared.control).quit = true;
            }
            if self.game.as_ref().is_some_and(|g| g.end_shot) {
                lock(&self.shared.control).quit = true;
            }
            if self.generals_shot.is_some_and(|(_, _, asked)| asked) {
                lock(&self.shared.control).quit = true;
            }
            if let Some((at, true)) = self.frame_shot {
                lock(&self.shared.status).recorded = Some(at);
                lock(&self.shared.control).quit = true;
            }
        }
        Ok(())
    }

    fn key_name(key: &Key) -> Option<String> {
        Some(match key {
            Key::Named(NamedKey::ArrowLeft) => "left".into(),
            Key::Named(NamedKey::ArrowRight) => "right".into(),
            Key::Named(NamedKey::ArrowUp) => "up".into(),
            Key::Named(NamedKey::ArrowDown) => "down".into(),
            Key::Character(c) => c.to_lowercase(),
            _ => return None,
        })
    }

    fn key_pressed(&mut self, key: &Key, code: Option<KeyCode>, event_loop: &ActiveEventLoop) {
        let (ctrl, plain) = (
            self.ctrl && !self.shift && !self.alt,
            !(self.ctrl || self.shift || self.alt),
        );
        // Not in retail: a LAN game's network panel (F11, which
        // `CommandMap.ini` leaves unbound).
        if code == Some(crate::setup::lan_shell::lan_overlay::TOGGLE_KEY) && plain {
            crate::setup::lan_shell::lan_overlay::toggle();
            return;
        }
        if self.ended.is_none() {
            // `CommandMap.ini`'s keys (`MetaEventTranslator`), on the way
            // down.
            if let Some(slot) = code.and_then(function_key) {
                if ctrl {
                    self.save_view(slot);
                } else if plain {
                    self.view_view(slot);
                }
                return;
            }
            if code == Some(KeyCode::Numpad5) && plain {
                self.reset_camera();
                return;
            }
            let named = match key {
                Key::Named(NamedKey::ArrowRight) if ctrl => Some(input::Cycle::NextUnit),
                Key::Named(NamedKey::ArrowLeft) if ctrl => Some(input::Cycle::PrevUnit),
                Key::Named(NamedKey::ArrowUp) if ctrl => Some(input::Cycle::NextWorker),
                Key::Named(NamedKey::ArrowDown) if ctrl => Some(input::Cycle::PrevWorker),
                _ => None,
            };
            if let Some(kind) = named {
                self.cycle_selection(kind);
                return;
            }
            // `VIEW_LAST_RADAR_EVENT`: `TheRadar->getLastEventLoc`, radar
            // or not.
            if matches!(key, Key::Named(NamedKey::Space)) && plain {
                if let Some([x, y]) = self.latest.as_ref().and_then(|l| l.last_radar_event) {
                    self.radar_look_at([x, y, 0.0]);
                }
                return;
            }
            if let Key::Character(c) = key {
                match (c.to_lowercase().as_str(), ctrl, plain) {
                    ("e", _, true) => return self.select_matching(),
                    ("x", _, true) => return self.select_all_units(),
                    ("s", _, true) => return self.stop(),
                    ("h", _, true) => return self.view_command_center(),
                    ("h", true, _) => return self.select_hero(),
                    _ => {}
                }
            }
        }
        match key {
            Key::Named(NamedKey::Escape) => {
                if self.placement.is_some() {
                    self.placement = None;
                } else if self.gui_command.is_some() {
                    self.gui_command = None;
                    self.gui_cursors = None;
                } else if self.attack_armed {
                    self.attack_armed = false;
                } else if self.parked_setup.is_some() && self.score_shown() {
                    self.leave_score_screen(event_loop);
                } else if self.stopped.is_some() {
                    // The logic is gone: its quit menu could not end the
                    // game, so Escape closes the program, as the banner says.
                    lock(&self.shared.control).quit = true;
                    event_loop.exit();
                } else if self.in_game() {
                    // `TOGGLE_QUIT_MENU`.
                    let event = self.menus.toggle_quit_menu();
                    self.menu_event(event, event_loop);
                } else if self.score_shown() || self.stopped.is_some() {
                    lock(&self.shared.control).quit = true;
                    event_loop.exit();
                }
            }
            // The port's pause (retail's skirmish has none): Pause or P.
            Key::Named(NamedKey::Pause) => self.toggle_pause(),
            Key::Character(c) if c.eq_ignore_ascii_case("p") => self.toggle_pause(),
            Key::Named(NamedKey::Home) => self.reset_camera(),
            _ => {}
        }
    }
}

/// Keep the mouse inside the window while fullscreen, so the edge scroll
/// works on a second monitor's border too (retail clips the cursor to its
/// window). Not every platform can: the request is best effort.
fn confine_cursor(window: &Window, confine: bool) {
    let mode = if confine {
        CursorGrabMode::Confined
    } else {
        CursorGrabMode::None
    };
    if let Err(e) = window.set_cursor_grab(mode) {
        if confine {
            eprintln!("display: the mouse cannot be confined here ({e})");
        }
    }
}

impl ApplicationHandler for App {
    fn exiting(&mut self, _: &ActiveEventLoop) {
        // The HUD's device handles go with the renderer, before the
        // surface's window.
        self.hud = None;
        self.renderer = None;
        self.window = None;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Iron Dunes - skirmish")
            .with_inner_size(
                crate::setup::lan_shell::lan_auto::window_size()
                    .map_or(LogicalSize::new(1280.0, 800.0), |(w, h)| {
                        LogicalSize::new(f64::from(w), f64::from(h))
                    }),
            );
        let attributes = match self.size {
            Some([w, h]) => attributes
                .with_inner_size(winit::dpi::PhysicalSize::new(w, h))
                .with_resizable(false),
            None => attributes,
        };
        // Retail runs fullscreen unless started with `-win`
        // ([`crate::display_mode`]): borderless on the current monitor,
        // over the taskbar. Scripted and fixed-size runs keep a window.
        let fullscreen = self.size.is_none()
            && !self.scripted()
            && crate::setup::lan_shell::lan_auto::window_size().is_none()
            && !crate::display_mode::windowed_at_startup();
        let attributes = if fullscreen {
            attributes.with_fullscreen(Some(Fullscreen::Borderless(None)))
        } else {
            attributes
        };
        let made = (|| -> io::Result<(Arc<Window>, Renderer)> {
            let window = Arc::new(
                event_loop
                    .create_window(attributes)
                    .map_err(|e| io::Error::other(e.to_string()))?,
            );
            let renderer = Renderer::new(window.clone())?;
            Ok((window, renderer))
        })();
        match made {
            Ok((window, mut renderer)) => {
                let (device, queue, format) = renderer.gpu();
                let hud = Arc::new(Hud::new(device, queue, format));
                renderer.set_overlay(Box::new(HudOverlay(hud.clone())));
                window.request_redraw();
                for (name, art) in &self.cursor_art {
                    let made: Vec<Vec<CustomCursor>> = art
                        .iter()
                        .map(|a| {
                            a.frames
                                .iter()
                                .filter_map(|f| {
                                    CustomCursor::from_rgba(
                                        f.rgba.clone(),
                                        f.width,
                                        f.height,
                                        f.hotspot.0.min(f.width.saturating_sub(1)),
                                        f.hotspot.1.min(f.height.saturating_sub(1)),
                                    )
                                    .ok()
                                    .map(|source| event_loop.create_custom_cursor(source))
                                })
                                .collect()
                        })
                        .collect();
                    self.cursors.insert(name.clone(), made);
                }
                confine_cursor(&window, fullscreen);
                self.window = Some(window);
                self.renderer = Some(renderer);
                self.hud = Some(hud);
            }
            Err(error) => self.fail(error, event_loop),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        let (map, latest, finished, new_textures, new_models, new_hud_textures) = {
            let mut status = lock(&self.shared.status);
            // A shell script's load screen shows every update before the
            // game comes up.
            let hold = self.load_start_pass.is_some() && !status.load.events.is_empty();
            (
                if hold { None } else { status.map.take() },
                if hold { None } else { status.latest.take() },
                status.finished.clone(),
                std::mem::take(&mut status.new_textures),
                std::mem::take(&mut status.new_models),
                std::mem::take(&mut status.new_hud_textures),
            )
        };
        if let Some(renderer) = &mut self.renderer {
            for (id, texture) in &new_textures {
                renderer.add_texture(*id, texture);
            }
            for (id, model) in &new_models {
                renderer.add_model(*id, model);
            }
        }
        if let Some(hud) = &self.hud {
            for (id, texture) in &new_hud_textures {
                hud.add_texture(*id, texture);
            }
        }
        if let (Some(map), Some(renderer)) = (map, &mut self.renderer) {
            renderer.set_map(&map.mesh, &map.atlas, &map.water);
            renderer.set_water(
                &map.standing_water.0,
                map.standing_water.1,
                map.standing_water.2,
            );
            renderer.set_water_sparkles(map.standing_water.3);
            renderer.set_object_lights(map.lights);
            renderer.set_roads(&map.roads);
            self.defaults = map.camera;
            self.camera = Some(Camera {
                target: map.start,
                ground: map.ground,
                height: map.camera[3],
                yaw: map.camera[1].to_radians(),
                pitch: map.camera[0].to_radians(),
                fx_pitch: 1.0,
                shake: [0.0; 2],
                shaker: [0.0; 3],
            });
            self.shake = crate::view_fx::ViewShake::new(map.shake);
            self.grid = map.grid;
            self.extent = map.extent;
            self.snow = map.snow;
            if let Some(hud) = &self.hud {
                hud.add_texture(radar::TEXTURE, &map.radar);
            }
        }
        if let Some(mut latest) = latest {
            let events = std::mem::take(&mut latest.events);
            let built = std::mem::take(&mut latest.built);
            self.ui_marks = self
                .ui_marks
                .wrapping_add(std::mem::take(&mut latest.ui_marks));
            let messages = std::mem::take(&mut latest.messages);
            let radar = std::mem::take(&mut latest.radar);
            let script = std::mem::take(&mut latest.script);
            let ticks = std::mem::take(&mut latest.script_ticks);
            let pose = latest.camera.take();
            self.latest = Some(latest);
            let now = self.latest.as_ref().map_or(0, |l| l.frame);
            for (name, _) in built {
                self.say("DOZER:ConstructionComplete", &[&name]);
            }
            for note in messages {
                match note {
                    // `ProductionUpdate::update`: `UPGRADE:UpgradeComplete`
                    // with the upgrade's display name.
                    crate::audio::eva::UiNote::Upgrade(label) => {
                        let name = match &self.text {
                            Some(t) => String::from_utf16_lossy(&t.fetch(&label).0),
                            None => String::from_utf8_lossy(&label).into_owned(),
                        };
                        self.say("UPGRADE:UpgradeComplete", &[&name]);
                    }
                    crate::audio::eva::UiNote::Label(label) => self.say(label, &[]),
                    // Community `Pathfinder::forceCleanCells`:
                    // `FETCH_OR_SUBSTITUTE_FORMAT` of the label, with the
                    // frame for its `%u`.
                    crate::audio::eva::UiNote::PathfindingFailover(frame) => {
                        let text = failover_message(self.text.as_ref(), frame);
                        self.say_text(text);
                    }
                }
            }
            for (kind, at) in radar {
                if let Some(colours) = kind.colours() {
                    let event = radar::Event::new(at, self.extent, now, 4.0, colours);
                    self.radar_events.push(event);
                }
            }
            // `MAX_RADAR_EVENTS`; `Radar::update` retires the dead ones.
            self.radar_events.retain(|e| e.active(now));
            let over = self.radar_events.len().saturating_sub(64);
            self.radar_events.drain(..over);
            self.context_events(events);
            self.script_frames(script, ticks, pose);
            // The view this frame is drawn with, for the logic thread's
            // client effects.
            *lock(&self.shared.view_region) = self.view().map(|v| v.axis_aligned_region());
            let snow_view = self.snow.as_ref().and(self.view());
            // The ghost's models join the frame's while placing.
            let ghost = self
                .placement_answer()
                .map(|a| (a.models.clone(), a.palette.clone()));
            if let (Some(renderer), Some(latest)) = (&mut self.renderer, &self.latest) {
                let drawn = &latest.drawn;
                // The path models (waypoint mode's while Alt is held, else
                // the rally lines'), then the ghost's, after the frame's.
                let paths = latest
                    .path_models
                    .as_ref()
                    .map(|p| if self.alt { &p.waypoint } else { &p.rally })
                    .filter(|(m, _)| !m.is_empty());
                let ghost = ghost.filter(|(m, _)| !m.is_empty());
                if paths.is_some() || ghost.is_some() {
                    let mut models = drawn.models.clone();
                    let mut palette = drawn.palette.clone();
                    for (extra, bones) in paths.into_iter().chain(ghost.as_ref()) {
                        let base = palette.len() as u32;
                        models.extend(extra.iter().map(|m| ModelInstance {
                            bone_base: m.bone_base + base,
                            ..*m
                        }));
                        palette.extend(bones.iter().copied());
                    }
                    renderer.set_models(&models, &palette);
                } else {
                    renderer.set_models(&drawn.models, &drawn.palette);
                }
                match ghost {
                    Some((_, bones)) => self.ghost_bones = bones,
                    None => self.ghost_bones.clear(),
                }
                self.interp.snapshot(
                    latest.frame,
                    &drawn.models,
                    &drawn.owners,
                    &drawn.palette,
                    Instant::now(),
                );
                self.blended_last = false;
                match (&self.snow, snow_view) {
                    (Some(snow), Some(view)) => {
                        // `W3DSnowManager::render`, after the particles.
                        let tan_y = (view.hfov / 2.0).tan() / (view.width / view.height.max(1.0));
                        self.snow_sprites.clear();
                        self.snow_sprites.extend_from_slice(&drawn.sprites);
                        snow.flakes(
                            latest.frame,
                            view.eye,
                            view.height,
                            tan_y,
                            &mut self.snow_sprites,
                        );
                        renderer.set_sprites(&self.snow_sprites);
                    }
                    _ => renderer.set_sprites(&drawn.sprites),
                }
                renderer.set_ribbons(&drawn.ribbons);
                renderer.set_decals(&drawn.decals, &drawn.streaks);
                renderer.set_water_tracks(&drawn.water_tracks);
                renderer.step_water();
                renderer.set_shadows(&drawn.casters);
                renderer.set_logic_frame(latest.frame);
                // The debugging look at the shore sees through the shroud.
                let shroud = drawn.shroud.width > 0
                    && std::env::var_os("IRON_DUNES_DEBUG_LOOK_AT_WATER").is_none();
                renderer.set_shroud(shroud.then_some(&drawn.shroud));
            }
            // The radar's shroud texture, when the shroud has changed.
            if let (Some(hud), Some(latest)) = (&self.hud, &self.latest) {
                hud.add_texture(radar::OVERLAY_TEXTURE, &latest.radar_overlay);
                if self.radar_shroud.as_ref() != Some(&latest.radar_shroud) {
                    hud.add_texture(radar::SHROUD_TEXTURE, &latest.radar_shroud.texture());
                    self.radar_shroud = Some(latest.radar_shroud.clone());
                }
            }
            // A placement whose builder is gone ends.
            if let (Some(p), Some(latest)) = (&self.placement, &self.latest) {
                if !latest.objects.iter().any(|o| o.id == p.builder) {
                    self.placement = None;
                }
            }
            // `VictoryConditions::update`: each player's defeat is told once
            // (after frame 1).
            let defeated = self
                .latest
                .as_ref()
                .filter(|l| l.frame > 1)
                .map(|l| l.defeated.clone())
                .unwrap_or_default();
            for (i, name) in defeated {
                if self.defeat_told.insert(i) {
                    self.say("GUI:PlayerHasBeenDefeated", &[&name]);
                }
            }
            let outcome = self.latest.as_ref().and_then(|l| l.outcome);
            if let (Some(outcome), None) = (outcome, self.ended) {
                self.ended = Some(outcome);
                // `populatePlayerInfo`'s skirmish record.
                let frame = self.latest.as_ref().map_or(0, |l| l.frame);
                if let Some(setup) = &mut self.setup {
                    setup.record_skirmish(outcome == Outcome::Victory, frame);
                }
                self.placement = None;
                self.attack_armed = false;
                eprintln!("the game is over: {}", outcome.label());
            }
            if self.ended.is_none() {
                self.autotest_step();
            }
            self.game_step();
        } else if self.ended.is_some() && lock(&self.shared.status).grace_done {
            // The grace's end comes without a snapshot when the window
            // took the last one first (always so under `--record`); the
            // scripted game only looks at its end then.
            self.game_step();
        }
        self.generals_shot_step();
        if let Some((at, false)) = self.frame_shot {
            if self.latest.as_ref().is_some_and(|l| l.frame >= at) {
                self.capture = Some(self.screenshot.clone().unwrap_or_default());
                self.frame_shot = Some((at, true));
            }
        }
        // `--lan-auto`: out once the game waits on its score screen.
        let ended = (self.ended.is_some() || self.exited) && lock(&self.shared.status).grace_done;
        if crate::setup::lan_shell::lan_auto::should_leave(ended) {
            lock(&self.shared.control).leave = true;
        }
        if crate::setup::lan_shell::lan_auto::should_quit() {
            lock(&self.shared.control).quit = true;
            event_loop.exit();
            return;
        }
        // `--debug-kill-enemy` saves the picture once the logic has run
        // its grace frames.
        if self.end_check
            && !self.end_captured
            && (self.ended.is_some() || self.exited)
            && lock(&self.shared.status).grace_done
        {
            self.end_captured = true;
            let path = self.screenshot.clone().unwrap_or_default();
            // The continued mission's picture keeps the first one's.
            let continued = self.replayed && lock(&self.shared.campaign).is_some();
            self.capture = Some(if continued {
                suffixed(&path, "next")
            } else {
                path
            });
        }
        if let (Some(message), Some(game)) = (&finished, &mut self.game) {
            // The logic stopped under the scripted game: that is its end.
            if game.done.is_none() {
                let frame = self.latest.as_ref().map_or(0, |l| l.frame);
                game.done = Some(game.report(frame, &format!("the logic stopped ({message})")));
                game.end_shot = true;
                self.capture = Some(
                    self.screenshot
                        .as_ref()
                        .map(|p| suffixed(p, "end"))
                        .unwrap_or_default(),
                );
            }
        }
        if let Some(message) = finished {
            if self.ended.is_none() && self.stopped.is_none() {
                // The logic is gone before a result: say so, as the picture
                // would otherwise just freeze.
                eprintln!("the game has stopped: {message}");
                self.stopped = Some(message.clone());
                // A logic error (not a panic, which has its crash report)
                // in a game being played: write a stop report and say
                // where, on screen too ([`draw_stop_banner`]).
                if self.camera.is_some()
                    && message.starts_with("error:")
                    && !message.contains("panicked")
                {
                    let frame = self.latest.as_ref().map_or(0, |l| l.frame);
                    self.stop_report = crate::crash::write_stop_report(&message, frame);
                    if let Some(path) = &self.stop_report {
                        eprintln!(
                            "A stop report was written to {}; please send it with the game's \
                             replay.",
                            path.display()
                        );
                    }
                }
            }
            if self.autotest.as_ref().is_some_and(|t| t.result.is_none()) {
                self.fail(
                    io::Error::other(format!("the game ended before the autotest: {message}")),
                    event_loop,
                );
                return;
            }
            if self.end_check && self.ended.is_none() {
                self.fail(
                    io::Error::other(format!(
                        "the logic stopped before the game ended: {message}"
                    )),
                    event_loop,
                );
                return;
            }
        }
        self.update_title();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                lock(&self.shared.control).quit = true;
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                self.shell_script_step(event_loop);
                self.game_script_step(event_loop);
                if let Err(error) = self.redraw() {
                    self.fail(error, event_loop);
                    return;
                }
                if crate::setup::lan_shell::lan_auto::should_quit() {
                    // `--lan-auto`: the game's report is written.
                    lock(&self.shared.control).quit = true;
                }
                if lock(&self.shared.control).quit {
                    event_loop.exit();
                    return;
                }
                self.update_title();
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.shift = modifiers.state().shift_key();
                self.ctrl = modifiers.state().control_key();
                // `BEGIN_WAYPOINTS`/`END_WAYPOINTS` are Alt down and up
                // (`CommandMap.ini`).
                self.alt = modifiers.state().alt_key();
                self.mouse_moved();
            }
            WindowEvent::CursorEntered { .. } => self.cursor_inside = true,
            WindowEvent::CursorLeft { .. } => self.cursor_inside = false,
            // Alt-tab away frees the mouse; coming back confines it again
            // while fullscreen.
            WindowEvent::Focused(focused) => {
                if let Some(window) = &self.window {
                    confine_cursor(window, focused && window.fullscreen().is_some());
                }
            }
            // Alt+Enter: fullscreen or a window, remembered for the next run.
            WindowEvent::KeyboardInput { event, .. }
                if self.alt
                    && event.state == ElementState::Pressed
                    && matches!(event.logical_key, Key::Named(NamedKey::Enter)) =>
            {
                if !event.repeat {
                    self.toggle_fullscreen();
                }
            }
            // The autotest drives the mouse itself.
            WindowEvent::CursorMoved { position, .. } if !self.scripted() => {
                self.cursor_inside = true;
                self.cursor = [position.x as f32, position.y as f32];
                self.mouse_moved_since_draw = true;
                if self.menus.is_open() {
                    if let Some((w, h)) = self.renderer.as_ref().map(|r| r.size()) {
                        self.menus.drag(self.cursor, w as f32, h as f32);
                    }
                    return;
                }
                if self.camera.is_none() {
                    let size = self.renderer.as_ref().map(|r| r.size());
                    if let (Some(setup), Some((w, h))) = (&mut self.setup, size) {
                        setup.mouse_moved(self.cursor, w as f32, h as f32);
                    }
                }
                self.mouse_moved();
            }
            // The menus are modal: they take the mouse and the keys.
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if self.menus.is_open() && !self.scripted() => {
                self.menus_button(state == ElementState::Pressed, event_loop);
            }
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }
                if self.menus.is_open() => {}
            WindowEvent::KeyboardInput { event, .. } if self.menus.is_open() => {
                let escape = matches!(event.logical_key, Key::Named(NamedKey::Escape));
                let enter = matches!(event.logical_key, Key::Named(NamedKey::Enter));
                if escape && event.state == ElementState::Pressed && !event.repeat {
                    let in_game = self.in_game();
                    let event = self.menus.escape(in_game);
                    self.menu_event(event, event_loop);
                } else if enter && event.state == ElementState::Pressed {
                    let event = self.menus.enter();
                    self.menu_event(event, event_loop);
                } else if event.state == ElementState::Pressed {
                    if matches!(event.logical_key, Key::Named(NamedKey::Backspace)) {
                        self.menus.type_text("\u{8}");
                    } else if let Some(text) = &event.text {
                        self.menus.type_text(text);
                    }
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if self.setup.is_some() && self.camera.is_none() && !self.scripted() => {
                self.setup_button(state == ElementState::Pressed, event_loop);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.setup.is_some() && self.camera.is_none() && !self.scripted() => {
                let size = self.renderer.as_ref().map(|r| r.size());
                if let (Some(setup), Some((w, h))) = (&mut self.setup, size) {
                    setup.right_click(self.cursor, w as f32, h as f32);
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.score_shown() && !self.scripted() => self.score_click(event_loop),
            WindowEvent::MouseWheel { delta, .. }
                if self.setup.is_some() && self.camera.is_none() =>
            {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                let h = self.renderer.as_ref().map_or(800, |r| r.size().1);
                if let Some(setup) = &mut self.setup {
                    setup.wheel(notches, h as f32);
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if self.setup.is_some() && self.camera.is_none() =>
            {
                if event.state != ElementState::Pressed {
                    return;
                }
                let h = self.renderer.as_ref().map_or(800, |r| r.size().1) as f32;
                let Some(setup) = &mut self.setup else { return };
                // A LAN lobby's chat entry takes the typing.
                if setup.lan_key(&event.logical_key, event.text.as_deref()) {
                    return;
                }
                let action = match &event.logical_key {
                    Key::Named(NamedKey::ArrowUp) => {
                        setup.step(-1, h);
                        None
                    }
                    Key::Named(NamedKey::ArrowDown) => {
                        setup.step(1, h);
                        None
                    }
                    Key::Named(NamedKey::Enter) if !setup.starting => setup.enter(),
                    Key::Named(NamedKey::Escape) if !setup.starting => setup.escape(),
                    _ => None,
                };
                self.setup_action(action, event_loop);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } if self.script_ui.popup.is_some() => {
                self.close_popup();
            }
            // `doDisableInput`: the scripts have the game.
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }
                if !self.script_ui.input_enabled && self.in_game() => {}
            WindowEvent::MouseInput { state, button, .. } if !self.scripted() => {
                match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) => self.left_down(),
                    (MouseButton::Left, ElementState::Released) => self.left_up(),
                    (MouseButton::Right, ElementState::Pressed) => self.right_down(),
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                if let Some(p) = &mut self.placement {
                    p.angle += notches * 15f32.to_radians();
                } else {
                    self.wheel_zoom(notches);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                // A LAN game's chat line takes its keys first.
                let pressed = event.state == ElementState::Pressed;
                if crate::setup::lan_shell::game_chat_key(
                    &event.logical_key,
                    event.text.as_deref(),
                    pressed,
                ) {
                    return;
                }
                let escape = matches!(event.logical_key, Key::Named(NamedKey::Escape));
                if !self.script_ui.input_enabled && self.in_game() && !escape {
                    return;
                }
                let code = match event.physical_key {
                    PhysicalKey::Code(code) => Some(code),
                    PhysicalKey::Unidentified(_) => None,
                };
                // The keypad's camera keys by position, whatever NumLock.
                let name = match code {
                    Some(KeyCode::Numpad2) => Some("kp2".to_owned()),
                    Some(KeyCode::Numpad4) => Some("kp4".to_owned()),
                    Some(KeyCode::Numpad6) => Some("kp6".to_owned()),
                    Some(KeyCode::Numpad8) => Some("kp8".to_owned()),
                    _ => Self::key_name(&event.logical_key),
                };
                match event.state {
                    ElementState::Pressed => {
                        // The arrows scroll unless ctrl makes them
                        // `SELECT_NEXT_UNIT` and the rest.
                        let arrow =
                            matches!(name.as_deref(), Some("left" | "right" | "up" | "down"));
                        if let Some(name) = name {
                            if !(arrow && self.ctrl) {
                                self.held.insert(name);
                            }
                        }
                        if event.repeat {
                            return;
                        }
                        // Team digits and ctrl+A go by the key's position,
                        // so shift and ctrl do not change what they are.
                        if let Some(team) = code.and_then(digit_key) {
                            if self.ended.is_none() {
                                if self.alt {
                                    self.view_team(team);
                                } else {
                                    self.team_key(team);
                                }
                            }
                        } else if self.ctrl && code == Some(KeyCode::KeyA) {
                            if self.ended.is_none() {
                                self.select_all();
                            }
                        } else {
                            self.key_pressed(&event.logical_key, code, event_loop);
                        }
                    }
                    ElementState::Released => {
                        if let Some(name) = name {
                            self.held.remove(&name);
                        }
                        // `HotKeyTranslator`: a key up with no modifiers
                        // presses the bar button its letter marks.
                        if let Key::Character(c) = &event.logical_key {
                            if !(self.ctrl || self.shift || self.alt) && self.ended.is_none() {
                                self.hotkey(c);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn play(args: PlayArgs) -> io::Result<()> {
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| io::Error::other(format!("opening the display: {e}")))?;
    let proxy = event_loop.create_proxy();
    let shared = Arc::new(Shared {
        control: Mutex::new(Control {
            paused: false,
            quit: false,
            leave: false,
            exit: false,
            restart: false,
            speed: args.speed,
        }),
        status: Mutex::new(Status::default()),
        orders: Mutex::new(Vec::new()),
        kaiju_armed: Mutex::new(false),
        academy_client: Mutex::new(AcademyClient::default()),
        human: Mutex::new(None),
        observed: Mutex::new(None),
        placement: Mutex::new(None),
        voices: VoiceQueue::default(),
        clicks: Mutex::new(Vec::new()),
        hover: Mutex::new(None),
        mouseover: Mutex::new(None),
        radius_aim: Mutex::new(None),
        setup: Mutex::new(None),
        restart_game: Mutex::new(None),
        campaign: Mutex::new(None),
        next_campaign: Mutex::new(None),
        view_pose: Mutex::new(None),
        view_region: Mutex::new(None),
        shell_sounds: Mutex::new(Vec::new()),
        save_description: Mutex::new(None),
        no_save_quit: Mutex::new(false),
        replay_playback: Mutex::new(false),
        save_request: Mutex::new(None),
        load_request: Mutex::new(None),
        debug_crcs: Mutex::new(Vec::new()),
        replay_request: Mutex::new(None),
    });
    let autotest = args.autotest.map(|frames| Autotest {
        frames,
        phase: Phase::Select,
        computer_start: None,
        moved: String::new(),
        money_start: None,
        built: String::new(),
        result: None,
    });
    let game = args
        .game_test
        .map(|limit| game::GameTest::new(limit, args.speed));
    // The client's own data: strings and cursors.
    let (text, cursor_art, tip_style) =
        match InstallPaths::from_env().and_then(|p| p.open_file_system()) {
            Ok(mut fs) => {
                let text = crate::generals::game_text(&mut fs);
                let style = mouse_tip::Style::load(&mut fs);
                (text, cursor::load(&mut fs), style)
            }
            Err(_) => (
                None,
                HashMap::new(),
                mouse_tip::Style::of(&iron_dunes_data::mouse::Mouse::new(true)),
            ),
        };
    eprintln!("cursors: {} from Mouse.ini", cursor_art.len());
    let setup = args.setup.then(|| {
        let fs = InstallPaths::from_env()
            .and_then(|p| p.open_file_system())
            .ok();
        let setup = crate::setup::Setup::new(
            fs,
            text.as_ref(),
            args.map.as_deref(),
            &args.faction,
            &args.ai_faction,
            args.difficulty,
            args.seed,
        )
        .with_opponents(args.opponents)
        .with_transitions_per_draw(!args.shell_script.is_empty());
        if args.setup_flags {
            setup
        } else {
            setup.with_retail_defaults().with_skirmish_preferences()
        }
    });
    // The menus and the saved options, whose volumes the game's audio
    // starts at.
    let menus = {
        let mut fs = InstallPaths::from_env()
            .and_then(|p| p.open_file_system())
            .ok();
        crate::menus::Menus::new(fs.as_mut())
    };
    crate::audio::set_volumes(menus.settings.volumes);
    let campaigns = InstallPaths::from_env()
        .and_then(|p| p.open_file_system())
        .map(|mut fs| crate::campaign::Campaigns::load(&mut fs))
        .unwrap_or_default();
    // A challenge campaign without --general plays as the general whose
    // campaign it is.
    let mut args = args;
    if let Some(game) = &mut args.campaign {
        let challenge = campaigns
            .manager
            .find(&game.campaign)
            .is_some_and(|c| c.is_challenge_campaign);
        if challenge && game.general.is_none() {
            game.general = campaigns
                .generals
                .position
                .iter()
                .position(|p| p.campaign.eq_ignore_ascii_case(&game.campaign));
        }
    }
    let screenshot = args.screenshot.clone();
    let (record, record_frames) = (args.record.clone(), args.record_frames.clone());
    let end_check = args.debug_kill_enemy.is_some();
    let campaign_walk = std::env::var("IRON_DUNES_DEBUG_CAMPAIGN")
        .ok()
        .filter(|_| end_check && args.setup)
        .map(|walk| {
            let (campaign, general) = walk.split_once(':').unwrap_or((&walk, "0"));
            (
                campaign.to_owned(),
                args.difficulty,
                general.parse().unwrap_or(0),
            )
        });
    let generals_shot = args.generals_shot;
    let shell_script = args.shell_script.clone();
    let game_script = args.game_script.clone();
    let (shot_after, size) = (args.shot_after, args.size);
    let capture_run = args.replay.is_some() && shot_after.is_some();
    // Draw-rate interpolation: off for scripted, captured and recorded
    // runs, whose pictures are of exact logic frames.
    let interpolate = crate::interpolate::wanted(
        args.autotest.is_some()
            || args.game_test.is_some()
            || !args.shell_script.is_empty()
            || !args.game_script.is_empty()
            || capture_run
            || args.screenshot.is_some()
            || args.record.is_some(),
        args.no_interpolate,
    );
    let args_autotest = args.autotest.is_some();
    let args_audio = args.audio || args.audio_wav.is_some();
    let args_observe_player = args.observe_player;
    let worker = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("logic".into())
            .stack_size(256 << 20)
            .spawn(move || {
                let _guard = PanicGuard {
                    shared: shared.clone(),
                    proxy: proxy.clone(),
                };
                // The starts on this thread tell the load screen how far
                // they are.
                {
                    let shared = shared.clone();
                    let proxy = proxy.clone();
                    iron_dunes_tools::load_progress::set_listener(Some(Box::new(move |event| {
                        use iron_dunes_tools::load_progress::LoadEvent;
                        let mut status = lock(&shared.status);
                        match event {
                            LoadEvent::Progress(_) | LoadEvent::Resolved(_) => {
                                status.load.push(event)
                            }
                        }
                        drop(status);
                        let _ = proxy.send_event(());
                    })));
                }
                let mut args = args;
                if !args.setup {
                    // The quit menu's restart plays the command line's game
                    // again.
                    let result = loop {
                        let result = run_chain(&mut args, &shared, &proxy);
                        if result.is_err() || !take_restart(&shared) {
                            break result;
                        }
                    };
                    let message = match &result {
                        Ok(summary) => summary.clone(),
                        Err(error) => format!("error: {error}"),
                    };
                    lock(&shared.status).finished = Some(message);
                    let _ = proxy.send_event(());
                    return result;
                }
                // The shell: each start runs a game, and leaving its score
                // screen comes back for the next.
                let mut played = Vec::new();
                let result = loop {
                    // `restartMissionMenu`: the same game again, as its
                    // start resolved it.
                    if take_restart(&shared) {
                        let game = lock(&shared.restart_game).take();
                        if let Some(game) = game {
                            args.campaign = None;
                            args.lan = None;
                            args.skirmish = Some(Box::new(game));
                            match run_chain(&mut args, &shared, &proxy) {
                                Ok(summary) => played.push(summary),
                                Err(error) => break Err(error),
                            }
                            if lock(&shared.control).quit {
                                break Ok(played.join("\n"));
                            }
                            continue;
                        }
                    }
                    // The shell's sounds play while it waits.
                    let mut shell_audio = InstallPaths::from_env()
                        .ok()
                        .and_then(|paths| ShellAudio::start(&paths, args.audio));
                    let mut loaded = None;
                    let mut replay = None;
                    let choice = loop {
                        if lock(&shared.control).quit {
                            break None;
                        }
                        if let Some(load) = lock(&shared.load_request).take() {
                            loaded = Some(load);
                            break None;
                        }
                        if let Some(file) = lock(&shared.replay_request).take() {
                            replay = Some(file);
                            break None;
                        }
                        let sounds = std::mem::take(&mut *lock(&shared.shell_sounds));
                        if let Some(audio) = &mut shell_audio {
                            audio.play(sounds);
                        }
                        if let Some(choice) = lock(&shared.setup).take() {
                            break Some(choice);
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    };
                    if let Some(audio) = shell_audio {
                        audio.finish();
                    }
                    lock(&shared.shell_sounds).clear();
                    if let Some(file) = replay {
                        // `playbackFile` from the shell: the recording's
                        // game, seen as retail plays one back
                        // (`ReplayObserver`).
                        let observer = args.replay_observer;
                        args.campaign = None;
                        args.lan = None;
                        args.skirmish = None;
                        args.replay = Some(file);
                        args.replay_observer = true;
                        let result = run_chain(&mut args, &shared, &proxy);
                        args.replay = None;
                        args.replay_observer = observer;
                        match result {
                            Ok(summary) => played.push(summary),
                            Err(error) => break Err(error),
                        }
                        let mut control = lock(&shared.control);
                        if control.quit {
                            drop(control);
                            break Ok(played.join("\n"));
                        }
                        control.leave = false;
                        control.paused = false;
                        control.exit = false;
                        continue;
                    }
                    if let Some((start, save)) = loaded {
                        // `loadGame` from the shell: the saved game's
                        // start, resumed.
                        start_game(&mut args, start);
                        args.resume = Some(save);
                        match run_chain(&mut args, &shared, &proxy) {
                            Ok(summary) => played.push(summary),
                            Err(error) => break Err(error),
                        }
                        let mut control = lock(&shared.control);
                        if control.quit {
                            drop(control);
                            break Ok(played.join("\n"));
                        }
                        control.leave = false;
                        control.paused = false;
                        control.exit = false;
                        continue;
                    }
                    let Some(choice) = choice else {
                        break Ok(if played.is_empty() {
                            "left the setup screen".to_owned()
                        } else {
                            played.join("\n")
                        });
                    };
                    args.map =
                        Some(String::from_utf8_lossy(&choice.game.game_info.map).into_owned());
                    args.fps = choice.fps;
                    args.campaign = choice.campaign;
                    args.lan = choice.lan;
                    args.skirmish = Some(Box::new(choice.game));
                    match run_chain(&mut args, &shared, &proxy) {
                        Ok(summary) => played.push(summary),
                        Err(error) => break Err(error),
                    }
                    let mut control = lock(&shared.control);
                    if control.quit {
                        drop(control);
                        break Ok(played.join("\n"));
                    }
                    // `TheShell->showShell`: the window has gone back to
                    // the menu (or a restart follows).
                    control.leave = false;
                    control.paused = false;
                    control.exit = false;
                };
                let message = match &result {
                    Ok(summary) => summary.clone(),
                    Err(error) => format!("error: {error}"),
                };
                lock(&shared.status).finished = Some(message);
                let _ = proxy.send_event(());
                result
            })?
    };
    let mut app = App {
        menus,
        exited: false,
        menu_script: (end_check && std::env::var_os("IRON_DUNES_DEBUG_MENUS").is_some())
            .then_some((0, 0)),
        campaign_walk,
        shared: shared.clone(),
        window: None,
        renderer: None,
        hud: None,
        camera: None,
        snow: None,
        snow_sprites: Vec::new(),
        defaults: [37.5, 0.0, 120.0, 310.0, 232.0],
        grid: HeightGrid::default(),
        latest: None,
        cursor: [0.0, 0.0],
        drag: None,
        shift: false,
        attack_armed: false,
        placement: None,
        layout: Layout::default(),
        production_ids: HashMap::new(),
        held: HashSet::new(),
        last_redraw: Instant::now(),
        title: None,
        error: None,
        autotest,
        stopped: None,
        stop_report: None,
        messages: Vec::new(),
        text,
        defeat_told: HashSet::new(),
        cursor_art,
        tip_style,
        tip_timer: mouse_tip::Timer::default(),
        icons: anim2d::Icons::default(),
        mouse_moved_since_draw: false,
        hud_pushed: None,
        cursors: HashMap::new(),
        cursor_shown: None,
        gui_cursors: None,
        scrolling: None,
        game,
        screenshot,
        capture: None,
        ctrl: false,
        cursor_inside: false,
        capture_run,
        double_click: DoubleClick::default(),
        summon_clicks: crate::input::SummonClicks::default(),
        started: Instant::now(),
        extent: [1.0, 1.0],
        radar_panel: None,
        bar_low: None,
        radar_shroud: None,
        // The audio engine (`audio/*`) plugs in here; the autotest logs
        // the calls.
        voices: if args_audio {
            Some(Box::new(shared.voices.clone()))
        } else if args_autotest {
            Some(Box::new(VoiceEcho::default()))
        } else {
            None
        },
        end_check,
        autotest_camera: None,
        ended: None,
        end_captured: false,
        gui_command: None,
        alt: false,
        context_log: Vec::new(),
        generals: generals::Ui::default(),
        tooltip_wait: controlbar::TooltipWait::default(),
        tooltip_clock: Instant::now(),
        tooltip_ui: 0,
        ui_marks: 0,
        transitions: None,
        transition_clock: None,
        diplomacy: diplomacy::Ui::default(),
        observer: observer::Ui::new(args_observe_player),
        radar_events: Vec::new(),
        generals_shot: generals_shot.map(|at| (at, false, false)),
        frame_shot: shot_after.map(|at| (at, false)),
        size,
        setup,
        parked_setup: None,
        setup_shot: 0,
        shell_script,
        shell_pass: 0,
        load_start_pass: None,
        load_take: false,
        game_script,
        game_redraws: 0,
        shell_capture: None,
        score_reveal: None,
        replayed: false,
        views: [None; 8],
        recorder: record.map(crate::watch3d::Recorder::new),
        record_frames,
        campaigns,
        script_ui: script_ui::ScriptUi::default(),
        script_tick: 0,
        pose_serial: 0,
        shake: crate::view_fx::ViewShake::new(Default::default()),
        screen_filter: Default::default(),
        pan_blur: PanBlur::default(),
        interp: crate::interpolate::Interpolator::new(interpolate),
        ghost_bones: Vec::new(),
        blended_last: false,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| io::Error::other(e.to_string()))?;
    lock(&shared.control).quit = true;
    if let Some(recorder) = &mut app.recorder {
        recorder.finish()?;
    }
    let logic = worker
        .join()
        .map_err(|_| io::Error::other("the logic thread panicked"))?;
    if let Some(error) = app.error {
        return Err(error);
    }
    eprintln!("{}", logic?);
    if end_check {
        return match app.ended {
            Some(Outcome::Victory) => {
                eprintln!("debug: the game ended in VICTORY");
                Ok(())
            }
            other => Err(io::Error::other(format!(
                "debug: expected VICTORY, the game ended with {other:?}"
            ))),
        };
    }
    if let Some(game) = app.game {
        return match game.done {
            Some(report) => {
                eprintln!("game-test finished: {report}");
                Ok(())
            }
            None => Err(io::Error::other("game-test: quit before the game ended")),
        };
    }
    match app.autotest.map(|t| t.result) {
        None => Ok(()),
        Some(Some(Ok(report))) => {
            eprintln!("autotest passed: {report}");
            Ok(())
        }
        Some(Some(Err(report))) => Err(io::Error::other(format!("autotest failed: {report}"))),
        Some(None) => Err(io::Error::other("autotest failed: quit before it finished")),
    }
}

#[cfg(test)]
mod hud_push_tests {
    use super::{parse_game_script, parse_shell_script, HudPush, ShellStep};
    use crate::{generals, observer};

    #[test]
    fn only_the_on_mouse_down_hud_buttons_act_as_they_go_down() {
        assert!(!HudPush::Command(0).clicks_on_release());
        assert!(!HudPush::Chrome("ButtonIdleWorker").clicks_on_release());
        assert!(!HudPush::Chrome("ButtonPlaceBeacon").clicks_on_release());
        assert!(HudPush::Chrome("ButtonOptions").clicks_on_release());
        assert!(HudPush::Chrome("PopupCommunicator").clicks_on_release());
        assert!(HudPush::Generals(generals::Hit::Toggle).clicks_on_release());
        assert!(HudPush::Generals(generals::Hit::Science(0, 1)).clicks_on_release());
        assert!(HudPush::Generals(generals::Hit::Exit).clicks_on_release());
        assert!(!HudPush::Generals(generals::Hit::Shortcut(2)).clicks_on_release());
        assert!(!HudPush::Observer(observer::Hit::Player(0)).clicks_on_release());
    }

    #[test]
    fn scripts_hold_and_let_go_of_the_button() {
        let steps = parse_shell_script("5 down 10 20\n6 up 11 21").unwrap();
        assert_eq!(steps[0], (5, ShellStep::Down(10.0, 20.0)));
        assert_eq!(steps[1], (6, ShellStep::Up(11.0, 21.0)));
        let steps = parse_game_script("90+2 down 1 2").unwrap();
        assert_eq!(steps[0].step, ShellStep::Down(1.0, 2.0));
        assert_eq!(steps[0].redraws, 2);
        let steps = parse_game_script("13620 look 258 1230.5").unwrap();
        assert_eq!(steps[0].step, ShellStep::Look(258.0, 1230.5));
    }
}

#[cfg(test)]
mod load_queue_tests {
    use super::{LoadQueue, LoadUpdate};
    use iron_dunes_formats::game_info::GameInfo;
    use iron_dunes_tools::load_progress::{stage, LoadEvent};

    fn shown(q: &mut LoadQueue) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            let draw = q.pop();
            if draw.is_empty() {
                return out;
            }
            out.push(
                draw.iter()
                    .map(|u| match u {
                        LoadUpdate::Resolved(_) => "init".to_owned(),
                        LoadUpdate::Progress(p) => p.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("+"),
            );
        }
    }

    #[test]
    fn the_load_screen_inits_and_starts_before_the_map_loads_it_reports() {
        let game = GameInfo::default();
        let mut q = LoadQueue::default();
        q.push(LoadEvent::Progress(stage::POST_PARTICLE_INI_LOAD));
        q.push(LoadEvent::Progress(stage::POST_LOAD_MAP));
        assert!(q.events.is_empty(), "nothing shows before the resolve");
        q.push(LoadEvent::Resolved(&game));
        q.push(LoadEvent::Progress(stage::SIDE_POPULATION));
        // `init` comes with `update(LOAD_PROGRESS_START)`, then each update
        // is a draw of its own.
        assert_eq!(shown(&mut q), ["init+0", "1", "2", "3"]);
        // The next start begins afresh.
        q.push(LoadEvent::Progress(stage::POST_PARTICLE_INI_LOAD));
        q.push(LoadEvent::Resolved(&game));
        assert_eq!(shown(&mut q), ["init+0", "1"]);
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

#[cfg(test)]
mod failover_message_tests {
    #[test]
    fn without_the_label_the_substitute_text_takes_the_frame() {
        assert_eq!(
            super::failover_message(None, 29129),
            "A pathfinding crash was prevented at frame 29129, now switching to the crash fixed pathfinding."
        );
    }
}
