//! `watch3d`: the replay in 3D. A worker thread runs the logic at 30
//! frames a second times the speed; on its first frame it cuts the map's
//! terrain tiles and builds the terrain mesh, and on each drawn frame it
//! hands the window the objects as boxes. The window draws them with wgpu
//! under a `W3DView`-like camera (`CameraPitch`, `CameraYaw`,
//! `MaxCameraHeight` from `GameData.ini`, a 50 degree horizontal field of
//! view).

use crate::animate::{turret_angles, turret_captures, Animator};
use crate::effects::{model_root, Effects};
use crate::models::{Model, ModelInstance, ModelLibrary, Rows, Shown, TextureData};
use crate::particles::{Shader as ParticleShader, Sprite};
use crate::render3d::{
    look_at, mul, perspective, BoxInstance, Decal, ObjectLights, Renderer, Shroud, Streak,
};
use crate::terrain3d::{build_mesh, Atlas, Mesh, Tiles};
use crate::visuals::VisualTextures;
use crate::world_text::{
    construct_labels, draw_icon_marks, draw_labels, FloatingTexts, IconArt, IconMark, WorldLabel,
};
use iron_dunes_data::thing::{GEOMETRY_NAMES, KIND_OF_NAMES};
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::art::{condition_bit, model_condition};
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_logic::player::PlayerType;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::replay::{run_replay_observed, ReplayOptions};
use iron_dunes_viewer::{player_rgb, Image, MAP_XY_FACTOR};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

pub struct Watch3dArgs {
    pub replay: PathBuf,
    pub from: u32,
    pub speed: f32,
    /// The camera's starting height, `MaxCameraHeight` by default.
    pub height: Option<f32>,
    pub screenshot_after: Option<u32>,
    pub screenshot: Option<PathBuf>,
    /// Where the camera looks first, in world units; with --retail-view,
    /// the point a radar click had the view look at (`W3DView::lookAt`),
    /// with the zoom settled there.
    pub at: Option<[f32; 2]>,
    /// With --retail-view, the camera pivot's height for `at` (`--at
    /// X,Y,Z`): the screenshot oracle (a GeneralsGameCode build) logs its
    /// view's `m_pos`, whose `lookAt` re-pivots on `getHeightAroundPos`
    /// at the new point, where retail 1.04 keeps the start's ground level.
    pub pivot: Option<f32>,
    /// A video of every frame from `from` to `until`, through ffmpeg.
    pub record: Option<PathBuf>,
    /// The last frame run.
    pub until: Option<u32>,
    /// Whose shroud is drawn: the first human player by default.
    pub player: Option<usize>,
    /// Play the game's sounds (`--audio`), and record them (`--audio-wav`).
    pub audio: bool,
    pub audio_wav: Option<PathBuf>,
    /// `--retail-view`: the camera a retail replay starts with (the
    /// recorder's start position, the default angle, pitch and zoom) and
    /// the replay observer's unshrouded view, for screenshot comparison.
    pub retail_view: bool,
    /// `--size WxH`: the window's size in physical pixels.
    pub size: Option<[u32; 2]>,
    /// `--oracle-clock`: animations step by the screenshot oracle's sync
    /// time (33.3 ms a frame) instead of retail's 33 ms, for comparisons
    /// with its shots (`animate::Animator::oracle_clock`).
    pub oracle_clock: bool,
}

/// The camera's settings from `GameData`, in degrees and world units.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CameraDefaults {
    pub(crate) pitch: f32,
    yaw: f32,
    min_height: f32,
    pub(crate) max_height: f32,
    /// `CameraHeight`: the height `W3DView` measures its zoom against.
    height: f32,
}

/// What the window needs once: the terrain, the camera and the map's size.
struct MapData {
    mesh: Mesh,
    atlas: Atlas,
    water: Vec<[f32; 3]>,
    /// The textured standing water ([`play_standing_water`]).
    standing_water: StandingWater,
    camera: CameraDefaults,
    /// Where the camera starts: the first player's command centre, or the
    /// map's middle.
    start: [f32; 2],
    /// The terrain's height there, which the camera looks at.
    ground: f32,
    /// The camera's height above `ground`, if not `MaxCameraHeight`.
    height: Option<f32>,
    /// The tactical view's share of the window's height.
    view_height: f32,
    lights: ObjectLights,
    /// The map's roads, a decal per road type in drawing order.
    roads: Vec<crate::render3d::Decal>,
    /// The `Anim2D` icon templates, `SCVeter1` to `SCVeter3` and the HUD
    /// textures they are in.
    anims: Arc<crate::anim2d::Library>,
    veterancy: [Option<crate::icons::Icon>; 3],
    hud_textures: Vec<(u32, crate::hud::HudTexture)>,
    /// The map's snow or rain, if it has any.
    snow: Option<crate::snow::Snow>,
}

struct Control {
    paused: bool,
    speed: f32,
    steps: u32,
    quit: bool,
}

/// A frame for the window.
#[derive(Default)]
struct DrawnFrame {
    frame: u32,
    boxes: Vec<BoxInstance>,
    models: Vec<ModelInstance>,
    /// The model instances' bone palette.
    palette: Vec<Rows>,
    /// Each model instance's object.
    owners: Vec<usize>,
    sprites: Vec<Sprite>,
    /// The streak particle systems.
    ribbons: Vec<crate::streak_line::Ribbon>,
    shroud: Shroud,
    /// The terrain's scorches and tracks and the decal shadows; the volume
    /// shadows' triangles; tracers, streams and lasers.
    decals: Vec<Decal>,
    casters: Vec<[f32; 3]>,
    streaks: Vec<Streak>,
    /// The shoreline waves' quads.
    water_tracks: Vec<Decal>,
    /// The construction percents and the floating text.
    labels: Vec<WorldLabel>,
    /// The living drawables' icons.
    marks: Vec<IconMark>,
}

/// What [`frame_extras`] adds to a frame: decals, shadow volumes, streaks
/// and the object that draws each streak (none for a tracer).
type FrameExtras = (
    Vec<Decal>,
    Vec<[f32; 3]>,
    Vec<Streak>,
    Vec<Option<ObjectId>>,
);

/// What a frame draws besides its objects, as `PlayScene::draw` and the
/// replay's worker both lay it: the scorches and tracks, each drawn
/// model's shadow (`models` and their `owners`, posed in `palette`), and
/// the weapons' bands.
#[allow(clippy::too_many_arguments)]
fn frame_extras(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    effects: &Effects,
    textures: &VisualTextures,
    models: &[ModelInstance],
    owners: &[usize],
    palette: &[Rows],
) -> FrameExtras {
    let (shadows, casters) = crate::visuals::shadows(list, ctx, models, owners, textures, library);
    let casters = crate::shadow::volumes(ctx, &casters, library, palette);
    // The terrain's scorches and tracks, then the decal shadows.
    let mut decals = Vec::new();
    if let Some(terrain) = ctx.terrain {
        let shade = crate::decals::terrain_shade(terrain.height_map);
        decals.extend(crate::decals::scorch_decal(
            &effects.scorches,
            terrain.height_map,
            crate::decals::scorch_shade(terrain.height_map),
            effects.scorch_texture.flatten(),
        ));
        for track in effects.tracks.values().chain(&effects.fading_tracks) {
            decals.extend(track.decal(shade));
        }
    }
    decals.extend(shadows);
    // The streaks, and the object that draws each (tracers have none).
    let mut streaks = Vec::new();
    crate::visuals::tracer_streaks(&effects.tracers, &mut streaks);
    let mut streak_owners = vec![None; streaks.len()];
    crate::visuals::stream_streaks(
        list,
        ctx,
        textures,
        ctx.frame,
        &mut streaks,
        &mut streak_owners,
    );
    crate::visuals::laser_streaks(
        effects.all_lasers(),
        ctx,
        ctx.frame,
        &mut streaks,
        &mut streak_owners,
    );
    (decals, casters, streaks, streak_owners)
}

/// Drops the streaks whose drawing object is not `shown` (tracers, which
/// have no object, stay).
fn hide_streaks(
    streaks: &mut Vec<crate::render3d::Streak>,
    owners: &mut Vec<Option<ObjectId>>,
    shown: impl Fn(ObjectId) -> bool,
) {
    let mut keep = owners.iter().map(|o| o.is_none_or(&shown));
    streaks.retain(|_| keep.next().unwrap_or(true));
    owners.retain(|o| o.is_none_or(&shown));
}

#[derive(Default)]
struct Status {
    map: Option<MapData>,
    latest: Option<DrawnFrame>,
    /// Models and textures loaded since the window last took them.
    new_models: Vec<(u32, Model)>,
    new_textures: Vec<(u32, TextureData)>,
    finished: Option<String>,
    /// The last frame the window recorded.
    recorded: Option<u32>,
    /// A frame the window is done with, for its memory.
    spare: Option<DrawnFrame>,
}

/// `--record`: frames piped to ffmpeg as raw RGB (also `play --record`).
pub(crate) struct Recorder {
    path: PathBuf,
    child: Option<std::process::Child>,
    size: (usize, usize),
    /// The last frame written.
    pub(crate) last: Option<u32>,
}

impl Recorder {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            child: None,
            size: (0, 0),
            last: None,
        }
    }

    pub(crate) fn write(&mut self, width: usize, height: usize, rgb: &[u8]) -> io::Result<()> {
        use std::io::Write;
        if self.child.is_none() {
            self.size = (width, height);
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let child = std::process::Command::new("ffmpeg")
                .args([
                    "-y",
                    "-loglevel",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                ])
                .args(["-s", &format!("{width}x{height}"), "-r", "30", "-i", "-"])
                .args(["-c:v", "libx264", "-preset", "medium", "-crf", "20"])
                .args([
                    "-pix_fmt",
                    "yuv420p",
                    "-vf",
                    "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                ])
                .arg(&self.path)
                .stdin(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| io::Error::other(format!("starting ffmpeg: {e}")))?;
            self.child = Some(child);
        }
        if (width, height) != self.size {
            return Err(io::Error::other("the window changed size while recording"));
        }
        let stdin = self
            .child
            .as_mut()
            .and_then(|c| c.stdin.as_mut())
            .ok_or_else(|| io::Error::other("ffmpeg's input closed"))?;
        stdin.write_all(rgb)
    }

    /// Closes ffmpeg's input and waits for it to write the file.
    pub(crate) fn finish(&mut self) -> io::Result<()> {
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        drop(child.stdin.take());
        let status = child.wait()?;
        if !status.success() {
            return Err(io::Error::other(format!("ffmpeg failed: {status}")));
        }
        eprintln!(
            "recorded up to frame {} to {}",
            self.last.unwrap_or(0),
            self.path.display()
        );
        Ok(())
    }
}

struct Shared {
    control: Mutex<Control>,
    status: Mutex<Status>,
    /// The window's view region (`Camera::view_region`) at its last
    /// redraw, for the logic thread's effects.
    view: Mutex<Option<[f32; 4]>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// What the client reads from `GameData` besides the camera.
#[derive(Debug, Clone)]
pub(crate) struct ClientData {
    /// `ClearAlpha`, `FogAlpha` and `ShroudAlpha`.
    shroud_levels: [u8; 3],
    pub(crate) particle_scale: f32,
    /// `SelectionFlashSaturationFactor` and `SelectionFlashHouseColor`.
    selection_flash: (f32, bool),
    /// The automatic body fire and smoke systems.
    pub(crate) body_auto: crate::effects::BodyAutoSystems,
    /// `InfantryLight<time>Scale`, by time of day (index 0 unused).
    infantry_light_scale: [f32; 5],
}

/// `GameData`'s camera fields from `Data\INI\Default\GameData.ini` and
/// `Data\INI\GameData.ini`; the retail values if they cannot be read.
pub(crate) fn camera_defaults(fs: &mut FileSystem) -> (CameraDefaults, ClientData) {
    let mut data = iron_dunes_data::GameData::default();
    let mut loaded = false;
    for name in [
        &b"Data\\INI\\Default\\GameData.ini"[..],
        b"Data\\INI\\GameData.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_)))
            && data.load_ini(&bytes, LoadType::Overwrite, None).is_ok()
        {
            loaded = true;
        }
    }
    let g = &data.global_data;
    let client = ClientData {
        shroud_levels: [g.clear_alpha, g.fog_alpha, g.shroud_alpha],
        particle_scale: g.particle_scale,
        selection_flash: (
            g.selection_flash_saturation_factor,
            g.selection_flash_house_color,
        ),
        body_auto: crate::effects::BodyAutoSystems::of(g),
        infantry_light_scale: g.infantry_light_scale,
    };
    if !loaded || g.camera_pitch <= 0.0 || g.max_camera_height <= 0.0 {
        let camera = CameraDefaults {
            pitch: 37.5,
            yaw: 0.0,
            min_height: 120.0,
            max_height: 310.0,
            height: 232.0,
        };
        let client = ClientData {
            shroud_levels: [255, 127, 0],
            particle_scale: 1.0,
            selection_flash: (0.5, false),
            body_auto: crate::effects::BodyAutoSystems::of(g),
            infantry_light_scale: [0.0, 1.5, 1.5, 1.5, 1.5],
        };
        return (camera, client);
    }
    let camera = CameraDefaults {
        pitch: g.camera_pitch,
        yaw: g.camera_yaw,
        min_height: g.min_camera_height,
        max_height: g.max_camera_height,
        height: g.camera_height,
    };
    (camera, client)
}

/// The camera `GameLogic::startNewGame` sets up for a replay, as
/// `W3DView` builds it: `lookAt` the recorder's `Player_<n>_Start`
/// waypoint, then `initHeightForMap` (the ground level there, at most 120,
/// and `m_cameraOffset` from `CameraHeight` and the default pitch), and
/// the default zoom, whose height is the highest of five terrain samples
/// 40 apart (`getHeightAroundPos`) plus `MaxCameraHeight`.
/// `buildCameraTransform` scales the offset by `1 - groundLevel / z`, so
/// the eye stands that height minus the ground level above the ground
/// level, behind the target by it over the pitch's tangent.
pub(crate) struct RetailView {
    pub(crate) target: [f32; 2],
    pub(crate) ground: f32,
    pub(crate) height: f32,
}

pub(crate) fn retail_start_view(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    local_slot: i32,
    camera: CameraDefaults,
    look_at: Option<[f32; 2]>,
) -> Option<RetailView> {
    let terrain = ctx.terrain?;
    // `startNewGame` looks at the recorder's slot's `Player_<n>_Start`,
    // where its buildings were placed (the slot's start position is
    // resolved by then).
    let player = slot_player(ctx, local_slot);
    let command_center = kind_bit("COMMANDCENTER");
    let building = player.and_then(|player| {
        list.registered.iter().map(|&i| &list.objects[i]).find(|o| {
            ctx.things.templates[o.template].kind_of & command_center != 0 && {
                let team = &ctx.teams.teams[o.team];
                ctx.teams.prototypes[team.prototype].owner == player
            }
        })
    });
    let start = |name: &[u8]| {
        terrain
            .waypoints
            .iter()
            .find(|w| w.name.eq_ignore_ascii_case(name))
            .map(|w| [w.location[0], w.location[1]])
    };
    let [x, y] = match building {
        Some(building) => {
            let at = building.position;
            let distance = |w: &iron_dunes_map::terrain_logic::Waypoint| {
                (w.location[0] - at[0]).powi(2) + (w.location[1] - at[1]).powi(2)
            };
            let waypoint = terrain
                .waypoints
                .iter()
                .filter(|w| w.name.starts_with(b"Player_") && w.name.ends_with(b"_Start"))
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
            [waypoint.location[0], waypoint.location[1]]
        }
        // A recorder with no base is an observer. `populateRandomStartPosition`
        // gives an observer slot a random taken start position (the
        // player's `multiplayerStartIndex`), and `startNewGame` looks at
        // its `Player_<n>_Start`, else "just looks somewhere", (50, 50).
        None => player
            .map(|p| ctx.players.players[p].mp_start_index)
            .and_then(|i| start(format!("Player_{}_Start", i + 1).as_bytes()))
            .unwrap_or([50.0, 50.0]),
    };
    // `initHeightForMap` keeps the start's ground level.
    let ground_level = terrain.ground_height(x, y).min(120.0);
    // `setZoomToDefault` sets the zoom over the start: the eye stands
    // `getHeightAroundPos` plus the maximum height above ground.
    const TERRAIN_SAMPLE_SIZE: f32 = 40.0;
    let mut highest = terrain.ground_height(x, y);
    for (dx, dy) in [(1.0, -1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        highest = highest
            .max(terrain.ground_height(x + dx * TERRAIN_SAMPLE_SIZE, y + dy * TERRAIN_SAMPLE_SIZE));
    }
    // A later `lookAt` (a radar click) moves only the target. In a replay
    // with UseCameraInReplays (on unless Options.ini says no),
    // `W3DView::update` takes the current height above ground as the
    // desired one each frame, so the zoom never resettles there.
    let [x, y] = look_at.unwrap_or([x, y]);
    Some(RetailView {
        target: [x, y],
        ground: ground_level,
        height: highest + camera.max_height - ground_level,
    })
}

/// The eye's height above the pivot of `--retail-view`. With the
/// screenshot oracle's logged pivot (`--at X,Y,Z`), its camera's: the
/// oracle is a GeneralsGameCode build whose `getCameraOffsetZ` is
/// `m_pos.z + MaxCameraHeight` and whose `setZoomToDefault` zooms to `getMaxZoom`,
/// `(m_pos.z + m_maxHeightAboveGround)` over that offset, so the eye
/// stands `MaxCameraHeight` above the pivot it re-grounds on
/// `getHeightAroundPos`. Without one, retail 1.04's (`view.height`): the
/// pivot stays at the start's ground level (at most 120) and the eye at
/// the highest nearby sample plus `MaxCameraHeight`. The two differ only
/// where that level is capped (ShockWave's Urban maps start at 156.25).
fn oracle_view_height(pivot: Option<f32>, view: &RetailView, camera: CameraDefaults) -> f32 {
    match pivot {
        Some(_) => camera.max_height,
        None => view.height,
    }
}

/// The first human player, else player 1.
fn default_player(ctx: &NewObjectContext<'_>) -> usize {
    ctx.players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .unwrap_or(1)
}

/// The player of a replay's slot (`player<n>`).
fn slot_player(ctx: &NewObjectContext<'_>, slot: i32) -> Option<usize> {
    let name = format!("player{slot}");
    ctx.players
        .players
        .iter()
        .position(|p| ctx.name_keys.key_to_name(p.name_key) == Some(name.as_bytes()))
}

/// `drawablePostDraw`'s `drawIconUI` over each drawable it reaches: shown
/// (not inside a container, and its shroud status for the local `player`
/// no worse than partly clear), alive and not `KINDOF_IGNORED_IN_GUI`
/// (the icons below `drawConstructPercent`). `local` is the replay's
/// local slot, whose car bombs show.
fn icon_marks(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: Option<usize>,
    local: Option<usize>,
    out: &mut Vec<IconMark>,
) {
    let (ignored, mob_nexus) = (kind_bit("IGNORED_IN_GUI"), kind_bit("MOB_NEXUS"));
    let (structure, vehicle) = (kind_bit("STRUCTURE"), kind_bit("VEHICLE"));
    let (huge_vehicle, no_heal_icon) = (kind_bit("HUGE_VEHICLE"), kind_bit("NO_HEAL_ICON"));
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0
            || o.contained_by.is_some()
            || o.effectively_dead
            || player.is_some_and(|p| !crate::radar::object_visible(list, index, p, false))
        {
            continue;
        }
        let kind = ctx.things.templates[o.template].kind_of;
        let g = &o.geometry;
        let Some(box_width) =
            crate::icons::health_box_width(g.major_radius, g.minor_radius, kind & ignored != 0)
        else {
            continue;
        };
        let top = iron_dunes_logic::collide::max_height_above_position(g);
        let p = o.position;
        let owner = ctx
            .teams
            .teams
            .get(o.team)
            .map(|t| ctx.teams.prototypes[t.prototype].owner);
        out.push(IconMark {
            id: o.id,
            at: [
                p[0],
                p[1],
                p[2] + crate::icons::health_box_lift(top, kind & mob_nexus != 0),
            ],
            box_width,
            veterancy: o.veterancy_level,
            conditions: crate::play::icon_conditions(
                o,
                list,
                ctx,
                crate::play::IconKinds {
                    structure: kind & structure != 0,
                    vehicle: kind & vehicle != 0,
                    huge_vehicle: kind & huge_vehicle != 0,
                    no_heal_icon: kind & no_heal_icon != 0,
                    own: owner.is_some() && owner == local,
                },
            ),
        });
    }
}

/// The player's shroud over the partition cells (`W3DDisplay::setShroudLevel`).
fn player_shroud(list: &ObjectList, player: usize, levels: [u8; 3], out: &mut Shroud) {
    let p = &list.partition;
    out.width = p.cell_count[0].max(0) as u32;
    out.height = p.cell_count[1].max(0) as u32;
    out.cell_size = p.cell_size;
    out.levels.clear();
    out.levels.extend(p.cells.iter().map(|c| {
        if player >= c.shroud.len() {
            return levels[0];
        }
        match c.shroud_status(player) {
            CellShroudStatus::Clear => levels[0],
            CellShroudStatus::Fogged => levels[1],
            CellShroudStatus::Shrouded => levels[2],
        }
    }));
}

/// The water sheet: two triangles over each cell whose centre is
/// underwater, at the water's height there.
fn water_triangles(map: &WorldHeightMap, ctx: &NewObjectContext<'_>) -> Vec<[f32; 3]> {
    let Some(terrain) = ctx.terrain else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for y in 0..map.height - 1 {
        for x in 0..map.width - 1 {
            let wx = (x - map.border_size) as f32 * MAP_XY_FACTOR;
            let wy = (y - map.border_size) as f32 * MAP_XY_FACTOR;
            let (x1, y1) = (wx + MAP_XY_FACTOR, wy + MAP_XY_FACTOR);
            // A cell with any point underwater gets the sheet at that
            // water's height; the depth test against the terrain then
            // draws the shoreline where they cross, as the water plane
            // does in the original.
            let samples = [
                (wx, wy),
                (x1, wy),
                (x1, y1),
                (wx, y1),
                (wx + MAP_XY_FACTOR / 2.0, wy + MAP_XY_FACTOR / 2.0),
            ];
            let Some(z) = samples
                .iter()
                .filter(|(px, py)| terrain.is_underwater(*px, *py).unwrap_or(false))
                .filter_map(|(px, py)| terrain.surface_height(*px, *py).ok())
                .reduce(f32::max)
            else {
                continue;
            };
            out.extend_from_slice(&[
                [wx, wy, z],
                [x1, wy, z],
                [x1, y1, z],
                [wx, wy, z],
                [x1, y1, z],
                [wx, y1, z],
            ]);
        }
    }
    out
}

/// `IRON_DUNES_DRAWN_DUMP=FRAME` or `FIRST-LAST`: the logic frames whose
/// drawn objects are listed on stderr ("Drawn F id template x y z models
/// N opacity O angle A turrets T0 T1 rotation R condition C [module model
/// frame]...").
fn drawn_dump(frame: u32) -> bool {
    static RANGE: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    RANGE
        .get_or_init(|| {
            let v = std::env::var("IRON_DUNES_DRAWN_DUMP").ok()?;
            let (a, b) = v.split_once('-').unwrap_or((&v, &v));
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .is_some_and(|(a, b)| (a..=b).contains(&frame))
}

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

/// The map's object lights (`TerrainObjectsLighting` at its time of day),
/// as `W3DScene` sets them: towards each light, its diffuse, and the first
/// light's ambient; and `InfantryLight<time>Scale` at that time of day,
/// which `updateFixedLightEnvironments` scales infantry's lights by.
fn object_lights(map: &WorldHeightMap, infantry_light_scale: &[f32; 5]) -> ObjectLights {
    let Some(lighting) = &map.lighting else {
        return ObjectLights::default();
    };
    let time = usize::try_from(lighting.time_of_day - 1)
        .unwrap_or(1)
        .min(3);
    let lights = &lighting.terrain_objects_lighting[time];
    let toward = |p: [f32; 3]| {
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        if l > 0.0 {
            p.map(|c| -c / l)
        } else {
            [0.0, 0.0, 1.0]
        }
    };
    // `W3DShadowManager::setShadowColor`, else its `0x7fa0a0a0`.
    let shadow = lighting.shadow_color.unwrap_or(0x7fa0_a0a0);
    ObjectLights {
        ambient: lights[0].ambient,
        lights: [0, 1, 2].map(|i| (toward(lights[i].light_pos), lights[i].diffuse)),
        shadow: [16, 8, 0].map(|b| ((shadow >> b) & 0xff) as f32 / 255.0),
        infantry_scale: infantry_light_scale[time + 1],
    }
}

/// Runs one logic frame of every drawn object's animation.
pub(crate) fn animate_frame(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
    animator: &mut Animator,
) {
    for &index in &list.registered {
        let object = &list.objects[index];
        if object.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        if object.contained_by.is_some() && !drawn_rider(list, ctx, index) {
            animator.keep(object.id);
            continue;
        }
        let mut condition = (model_condition(list, ctx, index).unwrap_or(object.module_conditions)
            & !crate::animate::dead_cleared_conditions(list, index))
            | crate::animate::death_conditions(list, index)
            | crate::animate::power_plant_conditions(list, index)
            | crate::animate::radar_conditions(list, index)
            | crate::animate::jet_conditions(list, index)
            | crate::animate::supply_conditions(list, ctx, index);
        // A collapse that has ended swaps the drawable's `RUBBLE` for
        // `POST_COLLAPSE`.
        if crate::effects::collapse_states(ctx, object)
            .iter()
            .any(|c| c.state == iron_dunes_logic::death::StructureCollapseState::Done)
        {
            condition = (condition & !condition_bit("RUBBLE")) | condition_bit("POST_COLLAPSE");
        }
        animator.update_object(list, ctx, fs, library, index, condition);
    }
    animator.end_frame();
}

/// The posed models of the drawable of `object` into `models` and
/// `palette`; false when it has no drawable state yet (a box or flare stands in).
#[allow(clippy::too_many_arguments)]
fn object_models(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    animator: &Animator,
    effects: &Effects,
    index: usize,
    colour: [f32; 3],
    models: &mut Vec<ModelInstance>,
    palette: &mut Vec<Rows>,
    captures: &mut Vec<(usize, Rows)>,
    rider: Option<&RiderDraw>,
) -> bool {
    let object = &list.objects[index];
    let Some(anim) = animator.object(object.id) else {
        return false;
    };
    let drawn = crate::animate::drawn_template(list, index);
    let angles = turret_angles(list, index);
    for (module, m) in anim.modules.iter().enumerate() {
        // `W3DScienceModelDraw::doDrawModule`: hidden from an active local
        // player without the science (an observer sees it).
        if let (Some(science), Some(p)) = (
            library.required_science(drawn, module),
            effects
                .local_player
                .and_then(|p| ctx.players.players.get(p)),
        ) {
            if !p.has_science(science) && !p.observer && !p.is_player_dead {
                continue;
            }
        }
        // A model that does not load leaves its draw module without a
        // render object, which draws nothing (`W3DModelDraw::setModelState`
        // after `Create_Render_Obj` returns null).
        let Shown::Model(model) = m.shown else {
            continue;
        };
        let Some(state) = m.state else { continue };
        // `W3DDependencyModelDraw::doDrawModule`: drawn only once its
        // container's draw clears it, and then (`adjustTransformMtx`) at
        // the container's bone when it names one.
        let mut attached = None;
        if library.dependency_bone(drawn, module).is_some() {
            match rider {
                Some(r) if r.cleared => {
                    attached = r.roots.iter().find(|(m, _)| *m == module).map(|(_, r)| *r);
                }
                _ => continue,
            }
        }
        let info = library.state_info(drawn, module, state);
        let mut rows =
            attached.unwrap_or_else(|| model_root(list, ctx, library, index, module, state));
        // A collapsing structure's instance matrix.
        if let Some(off) = effects.collapse_offsets.get(&object.id) {
            let r = crate::effects::object_rows(list, index);
            for (row, o) in rows.iter_mut().zip(&r) {
                row[3] += o[0] * off[0] + o[1] * off[1] + o[2] * off[2];
            }
        }
        captures.clear();
        if let Some(info) = info {
            turret_captures(
                info,
                library.skeleton(model),
                ctx.name_keys,
                angles,
                captures,
            );
        }
        let bone_base = palette.len() as u32;
        let played = m.play.map(|play| (library.anim(play.anim), play.frame));
        library
            .skeleton(model)
            .pose(&rows, played, captures, palette);
        if let Some((anim, frame)) = played {
            crate::models::collapse_hidden_bones(
                anim,
                frame,
                captures,
                &mut palette[bone_base as usize..],
            );
        }
        crate::visuals::collapse_muzzles(
            palette,
            bone_base as usize,
            library,
            model,
            info,
            library.module_data(drawn, module),
            object,
            ctx,
        );
        models.push(ModelInstance {
            model,
            bone_base,
            house: colour,
            opacity: 1.0,
            heat: 0.0,
            heat_only: false,
            tint: [0.0; 3],
            infantry: ctx.things.templates[object.template].kind_of & kind_bit("INFANTRY") != 0,
            // A tank draw's treads keep offset 0 until it is first drawn.
            treads: effects.tread_offsets(object.id, module, model).or_else(|| {
                library
                    .tread_draw(drawn, module)
                    .filter(|(t, _)| t.animation_rate != 0.0)
                    .map(|_| [0.0; 3])
            }),
        });
    }
    true
}

/// How a rider its container shows is drawn: whether the container's
/// draw clears its dependency draws, and where those attached to a bone
/// of the container sit.
pub(crate) struct RiderDraw {
    /// The container has an Overlord draw (`W3DOverlordTankDraw`,
    /// `W3DOverlordTruckDraw`, `W3DOverlordAircraftDraw`), which draws
    /// its rider and clears its dependency (`doDrawModule`'s
    /// `notifyDrawableDependencyCleared`).
    pub cleared: bool,
    /// Each attached dependency draw's root: the container drawable's
    /// bone (`getCurrentWorldspaceClientBonePositions`), else its
    /// transform.
    pub roots: Vec<(usize, Rows)>,
}

/// Whether `index` is a contained object its container shows rather than
/// encloses (`isEnclosingContainerFor` false: an Overlord's portable
/// structure, a Helix's, a Sentinel's upper cannon). Its drawable stays
/// in the world (`OpenContain::onContaining` removes only enclosed ones).
pub(crate) fn drawn_rider(list: &ObjectList, ctx: &NewObjectContext<'_>, index: usize) -> bool {
    list.objects[index].contained_by.is_some()
        && !iron_dunes_logic::contain::is_enclosed_rider(list, ctx, index)
}

/// The draw of rider `index` of `container`, whose models this frame are
/// `container_models` (bones in `palette`).
fn rider_draw(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    index: usize,
    container: usize,
    container_models: &[ModelInstance],
    palette: &[Rows],
) -> RiderDraw {
    let things = ctx.things;
    let overlord = things.templates[list.objects[container].template]
        .draw_modules
        .iter()
        .any(|n| {
            matches!(
                n.name.as_slice(),
                b"W3DOverlordTankDraw" | b"W3DOverlordTruckDraw" | b"W3DOverlordAircraftDraw"
            )
        });
    let mut roots = Vec::new();
    if overlord {
        let drawn = crate::animate::drawn_template(list, index);
        let count = things.templates[drawn].draw_modules.len();
        for module in 0..count {
            let Some(bone) = library.dependency_bone(drawn, module) else {
                continue;
            };
            if bone.is_empty() {
                continue;
            }
            let at = container_models
                .iter()
                .find_map(|m| {
                    library
                        .skeleton(m.model)
                        .bone(bone)
                        .map(|b| palette[m.bone_base as usize + b])
                })
                .unwrap_or_else(|| crate::effects::object_rows(list, container));
            roots.push((module, at));
        }
    }
    RiderDraw {
        cleared: overlord,
        roots,
    }
}

/// The house colour of the object's owner.
pub(crate) fn house_colour(
    ctx: &NewObjectContext<'_>,
    object: &iron_dunes_logic::object::Object,
) -> [f32; 3] {
    let team = &ctx.teams.teams[object.team];
    let owner = ctx.teams.prototypes[team.prototype].owner;
    let rgb = ctx
        .players
        .players
        .get(owner)
        .map_or([150, 150, 150], |p| player_rgb(p.color));
    rgb.map(|c| f32::from(c) / 255.0)
}

/// The house colour a disguised object's drawable shows `viewer`
/// (`StealthUpdate::changeVisualDisguise`): to an active viewer whose
/// default team its controller is not allied with, the disguise's
/// player's colour; otherwise, and with no viewer, its own
/// ([`house_colour`]).
pub(crate) fn drawn_house_colour(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    viewer: Option<usize>,
) -> [f32; 3] {
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::player::Relationship;
    let object = &list.objects[index];
    let own = house_colour(ctx, object);
    let disguise = object.modules.iter().find_map(|m| match m.state {
        ModuleState::Stealth {
            drawable_template: Some(_),
            disguise_as_player_index,
            ..
        } => Some(disguise_as_player_index),
        _ => None,
    });
    let (Some(disguise), Some(client)) =
        (disguise, viewer.and_then(|v| ctx.players.players.get(v)))
    else {
        return own;
    };
    let team = &ctx.teams.teams[object.team];
    let controller = ctx.teams.prototypes[team.prototype].owner;
    let allied = client.default_team.is_some_and(|t| {
        ctx.players
            .players
            .get(controller)
            .is_some_and(|p| p.get_relationship(ctx.teams, t) == Relationship::Allies)
    });
    // `isPlayerActive`.
    let active = !client.observer && !client.is_player_dead;
    match usize::try_from(disguise)
        .ok()
        .and_then(|d| ctx.players.players.get(d))
    {
        Some(p) if !allied && active => player_rgb(p.color).map(|c| f32::from(c) / 255.0),
        _ => own,
    }
}

/// Every drawn object into `out`: its models where they load, a small
/// billboard for a projectile without one, else its box. Each model's
/// posed bones go to the palette.
#[allow(clippy::too_many_arguments)]
fn drawables(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    animator: &Animator,
    effects: &Effects,
    flare: Option<u32>,
    fog: Option<&crate::fog::Fog>,
    looks: &crate::stealth_look::StealthLooks,
    out_frame: &mut DrawnFrame,
) {
    let DrawnFrame {
        boxes: out,
        models,
        palette,
        owners,
        sprites,
        ribbons,
        ..
    } = out_frame;
    out.clear();
    models.clear();
    owners.clear();
    palette.clear();
    sprites.clear();
    ribbons.clear();
    let structure = kind_bit("STRUCTURE");
    let projectile = kind_bit("PROJECTILE");
    let shrub = kind_bit("SHRUBBERY") | kind_bit("OPTIMIZED_TREE");
    let box_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "BOX");
    let sphere_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "SPHERE");
    let mut captures = Vec::new();
    // The riders a container shows rather than encloses (an Overlord's
    // or Helix's turret, a Sentinel's upper cannon) draw after their
    // containers, whose drawn bones they may sit on.
    let riders: Vec<usize> = list
        .registered
        .iter()
        .copied()
        .filter(|&i| {
            let o = &list.objects[i];
            o.status & OBJECT_STATUS_DESTROYED == 0
                && o.contained_by.is_some()
                && drawn_rider(list, ctx, i)
        })
        .collect();
    let mut drawn_models: std::collections::HashMap<usize, (usize, usize)> =
        std::collections::HashMap::new();
    let order =
        (list.registered.iter().map(|&i| (i, false))).chain(riders.iter().map(|&i| (i, true)));
    for (index, second) in order {
        let object = &list.objects[index];
        if object.status & OBJECT_STATUS_DESTROYED != 0 {
            continue;
        }
        let rider = match object.contained_by {
            None => None,
            Some(container) => {
                if !second {
                    continue;
                }
                // Shown with its container, or not at all.
                let Some(&(from, to)) = drawn_models.get(&container) else {
                    continue;
                };
                Some(rider_draw(
                    list,
                    ctx,
                    library,
                    index,
                    container,
                    &models[from..to],
                    palette,
                ))
            }
        };
        if rider.is_none() && fog.is_some_and(|f| !f.shown(object.id)) {
            continue;
        }
        let template = &ctx.things.templates[object.template];
        let kind = template.kind_of;
        let g = &object.geometry;
        let (hx, hy) = if Some(g.geometry_type) == box_geometry {
            (g.major_radius, g.minor_radius)
        } else {
            (g.major_radius, g.major_radius)
        };
        let height = if Some(g.geometry_type) == sphere_geometry {
            2.0 * g.major_radius
        } else {
            g.height
        };
        let mut colour = drawn_house_colour(list, ctx, index, effects.local_player);
        let first = models.len();
        if object_models(
            list,
            ctx,
            library,
            animator,
            effects,
            index,
            colour,
            models,
            palette,
            &mut captures,
            rider.as_ref(),
        ) {
            drawn_models.insert(index, (first, models.len()));
            let opacity = looks.opacity(object.id);
            let (heat, heat_only) = looks.heat(object.id);
            for m in &mut models[first..] {
                m.opacity = opacity;
                m.heat = heat;
                m.heat_only = heat_only;
            }
            if drawn_dump(ctx.frame) {
                let p = object.position;
                let turrets = crate::animate::turret_angles(list, index);
                let mut states = String::new();
                if let Some(anim) = animator.object(object.id) {
                    for (module, m) in anim.modules.iter().enumerate() {
                        let model = m
                            .state
                            .and_then(|s| {
                                library.state_info(
                                    crate::animate::drawn_template(list, index),
                                    module,
                                    s,
                                )
                            })
                            .map(|i| String::from_utf8_lossy(&i.model_name).into_owned());
                        let frame = m.play.map(|p| (p.frame, p.frames));
                        states.push_str(&format!(" [{module} {model:?} {frame:?}]"));
                    }
                }
                eprintln!(
                    "Drawn {} {} {} {:.1} {:.1} {:.1} models {} opacity {} angle {:.3} \
                     turrets {:.3} {:.3} rotation {} condition {:x}{}",
                    ctx.frame,
                    object.id,
                    String::from_utf8_lossy(&template.name),
                    p[0],
                    p[1],
                    p[2],
                    models.len() - first,
                    opacity,
                    object.orientation,
                    turrets[0].0,
                    turrets[1].0,
                    object.rotation.is_some(),
                    animator
                        .object(object.id)
                        .and_then(|a| a.condition())
                        .unwrap_or(0),
                    states
                );
            }
            owners.resize(models.len(), index);
            continue;
        }
        if rider.is_some() {
            continue;
        }
        if kind & projectile != 0 {
            // A projectile whose draw states run particle systems shows
            // those; any other gets a small flare.
            if !effects.has_state_systems(object.id) {
                sprites.push(Sprite {
                    pos: object.position,
                    size: 5.0,
                    colour: [1.0, 0.85, 0.55, 1.0],
                    angle: 0.0,
                    ground_aligned: false,
                    texture: flare,
                    shader: ParticleShader::Additive,
                    uv: crate::particles::WHOLE_TEXTURE,
                });
            }
            continue;
        }
        let (half, z) = if kind & shrub != 0 {
            colour = [0.2, 0.32, 0.16];
            (
                [
                    hx.clamp(1.0, 6.0),
                    hy.clamp(1.0, 6.0),
                    height.clamp(4.0, 30.0) / 2.0,
                ],
                object.position[2],
            )
        } else {
            let min = if kind & structure != 0 { 2.0 } else { 1.5 };
            (
                [hx.max(min), hy.max(min), (height / 2.0).max(1.0)],
                object.position[2],
            )
        };
        out.push(BoxInstance {
            center: [object.position[0], object.position[1], z],
            half,
            angle: object.orientation,
            colour,
        });
    }
    effects.particles.sprites(sprites);
    effects.particles.ribbons(ribbons);
    effects.w3d.sprites(library, sprites);
}

/// Where the worker's time goes, for `watch3d`'s closing line.
#[derive(Default)]
struct WorkerTimes {
    frames: u32,
    animate: Duration,
    effects: Duration,
    particles: usize,
    draws: usize,
    draw: Duration,
    instances: usize,
    bones: usize,
}

fn run_logic(
    args: &Watch3dArgs,
    shared: &Shared,
    proxy: &EventLoopProxy<()>,
) -> io::Result<String> {
    let paths = InstallPaths::from_env()?;
    let user_data_root = std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let mut fs = paths.open_file_system()?;
    if let Some(root) = &user_data_root {
        fs.set_user_data_root(root.clone());
    }
    let (camera, client) = camera_defaults(&mut fs);
    // The replay's map, for its map.ini's weather.
    let real_map = std::fs::read(&args.replay)
        .ok()
        .and_then(|bytes| iron_dunes_formats::replay::parse_replay_header(&bytes).ok())
        .and_then(|header| header.game_info)
        .and_then(|info| {
            iron_dunes_formats::vfs::portable_map_path_to_real_map_path(
                &info.map,
                iron_dunes_formats::vfs::USER_MAP_DIR,
            )
        });
    let mut audio = crate::audio::start_for_watch(&paths, args.audio, args.audio_wav.clone());
    eprintln!(
        "camera: pitch {} yaw {} height {}..{}",
        camera.pitch, camera.yaw, camera.min_height, camera.max_height
    );
    let mut effects = Effects::new(&mut fs);
    effects.particles.particle_scale = client.particle_scale;
    effects.body_auto = Some(client.body_auto.clone());
    // `MaxParticleCount` of the high `StaticGameLOD`.
    effects.particles.max_particles = 3000;
    eprintln!(
        "particles: {} particle system templates",
        effects.particles.template_count()
    );
    let mut player = args.player;
    // The recorder's slot, whose start position a retail replay looks at.
    let local_slot = iron_dunes_formats::replay::parse_replay(&std::fs::read(&args.replay)?)?
        .header
        .local_player_index;
    let options = ReplayOptions {
        frames: None,
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut have_map = false;
    let mut library = ModelLibrary::new();
    let mut animator = if args.oracle_clock {
        Animator::new().oracle_clock()
    } else {
        Animator::new()
    };
    let mut looks = crate::stealth_look::StealthLooks::new();
    let mut trees = crate::trees::Trees::new();
    let mut water_tracks = crate::water_tracks::WaterTracks::default();
    // The debris draws' `FXFinal`s, played with the trees' lists.
    let mut debris = crate::debris::DebrisDraws::new();
    let mut textures = VisualTextures::default();
    let mut spare = DrawnFrame::default();
    let flare = library.texture(&mut fs, b"EXLnzFlar2.tga");
    let mut times = WorkerTimes::default();
    let mut due = Instant::now();
    let mut last_draw: Option<Instant> = None;
    // The strings the world's text takes (`GUI:AddCash`,
    // `CONTROLBAR:UnderConstructionDesc`).
    let text = crate::generals::game_text(&mut fs);
    let fetch = |label: &[u8]| {
        text.as_ref().and_then(|t| {
            let (s, found) = t.fetch(label);
            found.then(|| String::from_utf16_lossy(&s))
        })
    };
    let mut floating = FloatingTexts::new(fetch(b"GUI:AddCash"));
    let construct_format =
        fetch(b"CONTROLBAR:UnderConstructionDesc").unwrap_or_else(|| "Building: %.0f%%".into());
    // `Drawable::initStaticImages`' icon templates and veterancy images.
    let mut images = crate::controlbar::ImageLoader::new(&mut fs);
    let anims = Arc::new(crate::anim2d::Library::new(images.animations(&mut fs)));
    let veterancy = [&b"SCVeter1"[..], b"SCVeter2", b"SCVeter3"].map(|name| {
        images
            .find_sized(&mut fs, name)
            .map(|(image, size)| crate::icons::Icon { image, size })
    });
    let mut hud_textures = std::mem::take(&mut images.new_textures);
    // `IRON_DUNES_FRAME_STATS`: each shown frame's logic and client times.
    let frame_stats = std::env::var_os("IRON_DUNES_FRAME_STATS").is_some();
    let mut per_frame: Vec<[f32; 2]> = Vec::new();
    let mut callback_end: Option<Instant> = None;
    let summary = run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, map| {
        let entered = Instant::now();
        let logic_ms = callback_end.map_or(0.0, |end| (entered - end).as_secs_f32() * 1000.0);
        if !have_map {
            have_map = true;
            let started = Instant::now();
            let tiles = Tiles::load(map, ctx.terrain.and_then(|t| t.terrain_types), &mut fs);
            let loaded = tiles.tiles.iter().filter(|t| t.is_some()).count();
            let mesh = build_mesh(map, &tiles);
            let atlas = tiles.atlas();
            let water = water_triangles(map, ctx);
            water_tracks = load_water_tracks(&mut fs, &mut library, real_map.as_deref());
            let road_points = ctx
                .art
                .map(|art| art.borrow().road_points.clone())
                .unwrap_or_default();
            let roads = crate::roads::road_decals(
                &road_points,
                ctx.terrain.and_then(|t| t.roads),
                map,
                &mesh,
                &mut fs,
                &mut library,
            );
            eprintln!(
                "roads: {} road points, {} road types drawn",
                road_points.len(),
                roads.len()
            );
            let (cells_x, cells_y) = map.boundaries.first().copied().unwrap_or((
                map.width - 2 * map.border_size,
                map.height - 2 * map.border_size,
            ));
            eprintln!(
                "terrain: {loaded} of {} tiles, {} cells, {} water triangles ({:.1}s)",
                tiles.tiles.len(),
                mesh.indices.len() / 6,
                water.len() / 3,
                started.elapsed().as_secs_f32()
            );
            let command_center = kind_bit("COMMANDCENTER");
            let start = list
                .registered
                .iter()
                .map(|&i| &list.objects[i])
                .find(|o| ctx.things.templates[o.template].kind_of & command_center != 0)
                .map(|o| [o.position[0], o.position[1]]);
            for (i, p) in ctx.players.players.iter().enumerate() {
                eprintln!(
                    "player {i}: {:?} colour {:?}",
                    p.player_type,
                    player_rgb(p.color)
                );
            }
            if args.retail_view {
                // A replay's local player is the observer: no shroud.
                eprintln!("shroud: none (the replay observer's view)");
            } else {
                let shown = *player.get_or_insert_with(|| default_player(ctx));
                eprintln!("shroud: player {shown}'s");
                effects.local_player = Some(shown);
            }
            for o in list.registered.iter().map(|&i| &list.objects[i]) {
                if ctx.things.templates[o.template].kind_of & command_center != 0 {
                    let team = &ctx.teams.teams[o.team];
                    let owner = ctx.teams.prototypes[team.prototype].owner;
                    let rgb = ctx.players.players.get(owner).map(|p| player_rgb(p.color));
                    eprintln!(
                        "command centre: player {owner} colour {rgb:?} at {:.0},{:.0}",
                        o.position[0], o.position[1]
                    );
                }
            }
            let extent = [
                cells_x as f32 * MAP_XY_FACTOR,
                cells_y as f32 * MAP_XY_FACTOR,
            ];
            eprintln!("map extent: {:.1} x {:.1}", extent[0], extent[1]);
            let mut start_xy = args
                .at
                .unwrap_or_else(|| start.unwrap_or([extent[0] / 2.0, extent[1] / 2.0]));
            let mut ground = ctx
                .terrain
                .and_then(|t| t.surface_height(start_xy[0], start_xy[1]).ok())
                .unwrap_or(0.0);
            let mut height = None;
            if args.retail_view {
                let view = retail_start_view(list, ctx, local_slot, camera, args.at)
                    .ok_or_else(|| other("--retail-view: no start position for the recorder"))?;
                eprintln!(
                    "retail view: looking at {:.1},{:.1}, ground level {:.2}, {:.2} above it",
                    view.target[0], view.target[1], view.ground, view.height
                );
                start_xy = view.target;
                ground = args.pivot.unwrap_or(view.ground);
                height = Some(oracle_view_height(args.pivot, &view, camera));
            }
            let standing_water = play_standing_water(map, ctx, &water, &mut fs, &mut library);
            let map_data = MapData {
                mesh,
                atlas,
                water,
                standing_water,
                camera,
                start: start_xy,
                ground,
                height,
                // `ShowControlBar`: the tactical view stops at 80% of the
                // screen's height while the control bar shows.
                view_height: if args.retail_view { 0.8 } else { 1.0 },
                lights: object_lights(map, &client.infantry_light_scale),
                snow: {
                    let (base, map) = crate::snow::load_settings(&mut fs, real_map.as_deref());
                    crate::snow::Snow::new(&base, &map).map(|mut snow| {
                        snow.texture = library.texture(&mut fs, snow.texture_name());
                        snow
                    })
                },
                roads,
                anims: anims.clone(),
                veterancy: veterancy.clone(),
                hud_textures: std::mem::take(&mut hud_textures),
            };
            // The view the window opens on, until it draws its own.
            let [w, h] = args.size.unwrap_or([1280, 800]);
            effects.view_region = Some(Camera::new(&map_data, args.height).view_region(w, h));
            let mut status = lock(&shared.status);
            // The roads' textures go up before the roads.
            status.new_textures.append(&mut library.new_textures);
            status.map = Some(map_data);
            drop(status);
            let _ = proxy.send_event(());
            due = Instant::now();
        }
        if let Some(region) = *lock(&shared.view) {
            effects.view_region = Some(region);
        }
        let frame = ctx.frame.saturating_sub(1);
        // The logic's calls toward the tree buffer (`unitMoved`), and the
        // lists the buffer played: their sounds are this frame's.
        trees.observe(list, ctx, &mut fs, &mut library);
        debris.draw(
            list,
            ctx,
            &mut fs,
            &mut library,
            effects.view_region,
            &mut trees.fx,
        );
        // The trucks' powerslide sounds from the last draw.
        let truck_sounds = std::mem::take(&mut effects.truck_sounds);
        if let Some(audio) = &mut audio {
            audio.queue_client_fx(&trees.fx);
            audio.truck_sounds(&truck_sounds);
            audio.observe(list, ctx, frame >= args.from);
            if frame >= args.from {
                audio.end_frame();
            }
        }
        // Effects start a second before the first frame shown; for a
        // retail comparison the client runs every frame, as retail's
        // does, so that animations (a crane's, a flag's) and long-lived
        // particles are in the same phase.
        if frame + 30 < args.from && !args.retail_view {
            if lock(&shared.control).quit {
                return Ok(false);
            }
            // Trees knocked down before the first frame shown stay down.
            trees.fx.clear();
            trees.step(list, ctx, &mut fs, &mut library, effects.local_player);
            water_tracks.step();
            due = Instant::now();
            return Ok(true);
        }
        floating.step(list, player, ctx.frame);
        if frame < args.from {
            let started = Instant::now();
            animate_frame(list, ctx, &mut fs, &mut library, &mut animator);
            looks.update(list, ctx, None);
            effects.client_fx.append(&mut trees.fx);
            effects.update(list, ctx, &mut fs, &mut library, &animator);
            trees.step(list, ctx, &mut fs, &mut library, effects.local_player);
            water_tracks.step();
            times.animate += started.elapsed();
            due = Instant::now();
            return Ok(true);
        }
        let mut stepped = false;
        let speed = loop {
            let mut control = lock(&shared.control);
            if control.quit {
                return Ok(false);
            }
            if !control.paused {
                break control.speed;
            }
            if control.steps > 0 {
                control.steps -= 1;
                stepped = true;
                break control.speed;
            }
            drop(control);
            std::thread::sleep(Duration::from_millis(5));
            due = Instant::now();
        };
        let now = Instant::now();
        // A recording draws every frame, as fast as the window takes them.
        let recording = args.record.is_some();
        if !stepped && !recording {
            due += Duration::from_secs_f64(1.0 / (30.0 * f64::from(speed)));
            if due > now {
                std::thread::sleep(due - now);
            } else if now - due > Duration::from_millis(250) {
                due = now - Duration::from_millis(250);
            }
        }
        let now = Instant::now();
        let behind = now > due + Duration::from_millis(34);
        let since = last_draw.map(|t| now - t);
        let draw = stepped
            || recording
            || since.is_none()
            || args
                .screenshot_after
                .is_some_and(|f| frame == f.max(args.from))
            || since.is_some_and(|s| {
                s >= if behind {
                    Duration::from_millis(100)
                } else {
                    Duration::from_millis(16)
                }
            });
        let client_started = Instant::now();
        let started = Instant::now();
        animate_frame(list, ctx, &mut fs, &mut library, &mut animator);
        looks.update(list, ctx, None);
        times.animate += started.elapsed();
        let started = Instant::now();
        effects.client_fx.append(&mut trees.fx);
        effects.update(list, ctx, &mut fs, &mut library, &animator);
        trees.step(list, ctx, &mut fs, &mut library, effects.local_player);
        textures.load(list, ctx, &mut fs, &mut library);
        water_tracks.step();
        times.effects += started.elapsed();
        times.frames += 1;
        times.particles += effects.particles.particle_count();
        if draw {
            let started = Instant::now();
            if let Some(old) = lock(&shared.status).spare.take() {
                spare = old;
            }
            let mut drawn = std::mem::take(&mut spare);
            drawables(
                list, ctx, &library, &animator, &effects, flare, None, &looks, &mut drawn,
            );
            (drawn.decals, drawn.casters, drawn.streaks, _) = frame_extras(
                list,
                ctx,
                &library,
                &effects,
                &textures,
                &drawn.models,
                &drawn.owners,
                &drawn.palette,
            );
            trees.draw(&library, &mut drawn.models, &mut drawn.palette);
            if let Some(terrain) = ctx.terrain {
                trees.shadows(terrain.height_map, &mut drawn.decals);
            }
            drawn.water_tracks = water_track_quads(&mut water_tracks, ctx);
            drawn.labels.clear();
            construct_labels(list, &construct_format, |_| true, &mut drawn.labels);
            floating.labels(&mut drawn.labels);
            drawn.marks.clear();
            let local = slot_player(ctx, local_slot);
            icon_marks(list, ctx, player, local, &mut drawn.marks);
            drawn.frame = frame;
            if let Some(p) = player {
                player_shroud(list, p, client.shroud_levels, &mut drawn.shroud);
            }
            times.draw += started.elapsed();
            times.draws += 1;
            times.instances += drawn.models.len();
            times.bones += drawn.palette.len();
            let mut status = lock(&shared.status);
            status.new_textures.append(&mut library.new_textures);
            status.new_models.append(&mut library.new_models);
            if let Some(old) = status.latest.replace(drawn) {
                spare = old;
            }
            drop(status);
            last_draw = Some(now);
            let _ = proxy.send_event(());
            if recording {
                // Wait for the window to record this frame.
                loop {
                    if lock(&shared.control).quit {
                        return Ok(false);
                    }
                    if lock(&shared.status).recorded >= Some(frame) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        if frame_stats {
            per_frame.push([logic_ms, client_started.elapsed().as_secs_f32() * 1000.0]);
            callback_end = Some(Instant::now());
        }
        if args.until.is_some_and(|u| frame >= u) {
            if !recording {
                // Let the window show the last frame.
                std::thread::sleep(Duration::from_millis(200));
            }
            lock(&shared.control).quit = true;
            let _ = proxy.send_event(());
            return Ok(false);
        }
        Ok(true)
    })?;
    if let Some(audio) = audio {
        crate::audio::finish_for_watch(audio);
    }
    if per_frame.len() > 1 {
        // The first shown frame loads what the view first sees.
        let column = |i: usize| {
            let mut v: Vec<f32> = per_frame[1..].iter().map(|f| f[i]).collect();
            v.sort_by(f32::total_cmp);
            let n = v.len();
            let mean = v.iter().sum::<f32>() / n as f32;
            format!(
                "mean {mean:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
                v[n / 2],
                v[(n * 95 / 100).min(n - 1)],
                v[(n * 99 / 100).min(n - 1)],
                v[n - 1]
            )
        };
        eprintln!(
            "worker frame stats over {} frames: logic ms {}; client ms {}",
            per_frame.len() - 1,
            column(0),
            column(1)
        );
    }
    if times.frames > 0 {
        eprintln!(
            "worker: {} frames, animation {:.3} ms/frame; {} draws, posing {:.3} ms/draw, {} instances and {} bones a draw",
            times.frames,
            times.animate.as_secs_f64() * 1000.0 / times.frames as f64,
            times.draws,
            times.draw.as_secs_f64() * 1000.0 / times.draws.max(1) as f64,
            times.instances / times.draws.max(1),
            times.bones / times.draws.max(1),
        );
        eprintln!(
            "effects: {} particle systems played, {:.3} ms/frame, {} particles a frame, {} systems at the end",
            effects.played,
            times.effects.as_secs_f64() * 1000.0 / times.frames as f64,
            times.particles / times.frames as usize,
            effects.particles.system_count(),
        );
    }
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

/// Where the camera looks from.
#[derive(Debug, Clone, Copy)]
struct Camera {
    target: [f32; 2],
    /// Height above the target.
    height: f32,
    yaw: f32,
    pitch: f32,
    ground: f32,
    /// The tactical view's share of the window's height, from its top.
    view_height: f32,
}

impl Camera {
    fn new(map: &MapData, height: Option<f32>) -> Self {
        Self {
            target: map.start,
            ground: map.ground,
            height: height.or(map.height).unwrap_or(map.camera.max_height),
            yaw: map.camera.yaw.to_radians(),
            pitch: map.camera.pitch.to_radians(),
            view_height: map.view_height,
        }
    }

    /// `W3DView`'s camera offset `(0, -height / tan(pitch), height)`
    /// turned by the yaw.
    fn eye(&self, ground: f32) -> [f32; 3] {
        let back = self.height / self.pitch.tan();
        let (s, c) = self.yaw.sin_cos();
        [
            self.target[0] + s * back,
            self.target[1] - c * back,
            ground + self.height,
        ]
    }

    /// The projection for a `width` by `height` window. A tactical view
    /// shorter than the window (`W3DView::setHeight`) keeps the 50 degree
    /// horizontal field of view over its own aspect ratio and is drawn in
    /// the window's top rows (its viewport).
    fn view_proj(&self, width: u32, height: u32, ground: f32) -> [f32; 16] {
        let eye = self.eye(ground);
        let target = [self.target[0], self.target[1], ground];
        let view = look_at(eye, target, [0.0, 0.0, 1.0]);
        let far = (self.height * 30.0).max(5000.0);
        let window = height.max(1) as f32;
        let rows = if self.view_height < 1.0 {
            // `(Int)(TheDisplay->getHeight() * 0.80f)`.
            (window * self.view_height).floor().max(1.0)
        } else {
            window
        };
        let proj = perspective(50f32.to_radians(), width as f32 / rows, 2.0, far);
        // The viewport: clip y in -1..1 to the top `rows` of the window.
        let share = rows / window;
        let mut viewport = [0.0; 16];
        viewport[0] = 1.0;
        viewport[5] = share;
        viewport[13] = 1.0 - share;
        viewport[10] = 1.0;
        viewport[15] = 1.0;
        mul(&viewport, &mul(&proj, &view))
    }

    /// The tactical view's viewport height in pixels for a `width` by
    /// `height` window, and the tangent of its half vertical field of
    /// view.
    fn viewport_rows(&self, width: u32, height: u32) -> (f32, f32) {
        let window = height.max(1) as f32;
        let rows = if self.view_height < 1.0 {
            (window * self.view_height).floor().max(1.0)
        } else {
            window
        };
        (rows, 25f32.to_radians().tan() / (width as f32 / rows))
    }

    /// `W3DView::getAxisAlignedViewRegion` for a `width` by `height`
    /// window: the box around the points the tactical view's four
    /// corners look at on the plane z = 0
    /// (`getScreenCornerWorldPointsAtZ`), overscanned by
    /// `DRAWABLE_OVERSCAN` (75) and 60 more below; the guard band bias,
    /// which only a script sets, is taken as 0. Low x, low y, high x,
    /// high y.
    fn view_region(&self, width: u32, height: u32) -> [f32; 4] {
        let window = height.max(1) as f32;
        let rows = if self.view_height < 1.0 {
            (window * self.view_height).floor().max(1.0)
        } else {
            window
        };
        crate::picking::View {
            eye: self.eye(self.ground),
            target: [self.target[0], self.target[1], self.ground],
            hfov: 50f32.to_radians(),
            width: width.max(1) as f32,
            height: rows,
        }
        .axis_aligned_region()
    }

    /// The camera's right and up directions in the world.
    fn axes(&self, ground: f32) -> ([f32; 3], [f32; 3]) {
        let eye = self.eye(ground);
        let f = [
            self.target[0] - eye[0],
            self.target[1] - eye[1],
            ground - eye[2],
        ];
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

    /// Moves the target by `(right, forward)` screen directions.
    fn pan(&mut self, right: f32, forward: f32) {
        let (s, c) = self.yaw.sin_cos();
        self.target[0] += c * right - s * forward;
        self.target[1] += s * right + c * forward;
    }
}

struct App {
    shared: Arc<Shared>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    camera: Option<Camera>,
    defaults: Option<CameraDefaults>,
    start_height: Option<f32>,
    /// The window's physical size, if fixed.
    size: Option<[u32; 2]>,
    frame: u32,
    held: HashSet<String>,
    last_redraw: Instant,
    screenshot: Option<(u32, PathBuf)>,
    error: Option<io::Error>,
    title: Option<(u32, f32, bool)>,
    /// The frame whose objects the renderer holds.
    shown: Option<u32>,
    recorder: Option<Recorder>,
    /// Redraws and the time they took, for the closing line.
    redraws: u32,
    redraw_time: Duration,
    /// The text over the world, on the HUD's layer.
    hud: Option<Arc<crate::hud::Hud>>,
    labels: Vec<WorldLabel>,
    marks: Vec<IconMark>,
    icon_art: IconArt,
    snow: Option<crate::snow::Snow>,
    /// The frame's particles with the snow added.
    sprites: Vec<Sprite>,
}

/// The keys that move the camera while held.
const CAMERA_KEYS: [&str; 10] = ["a", "d", "w", "s", "q", "e", "left", "right", "up", "down"];

impl App {
    fn request_redraw(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Whether a held key moves the camera, so the next vsync redraws.
    fn moving(&self) -> bool {
        CAMERA_KEYS.iter().any(|k| self.held.contains(*k))
    }

    /// A recording or screenshot still waiting for the shown frame.
    fn capture_pending(&self) -> bool {
        self.recorder
            .as_ref()
            .is_some_and(|r| self.shown.is_some() && r.last < self.shown)
            || self
                .screenshot
                .as_ref()
                .is_some_and(|(after, _)| self.frame >= *after)
    }

    fn fail(&mut self, error: io::Error, event_loop: &ActiveEventLoop) {
        self.error = Some(error);
        lock(&self.shared.control).quit = true;
        event_loop.exit();
    }

    fn update_title(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let (paused, speed) = {
            let control = lock(&self.shared.control);
            (control.paused, control.speed)
        };
        if self.title == Some((self.frame, speed, paused)) {
            return;
        }
        self.title = Some((self.frame, speed, paused));
        let seconds = self.frame / 30;
        window.set_title(&format!(
            "Iron Dunes 3D viewer - frame {} ({}:{:02}) - {speed}x{}",
            self.frame,
            seconds / 60,
            seconds % 60,
            if paused { " - paused" } else { "" },
        ));
    }

    fn redraw(&mut self) -> io::Result<()> {
        let dt = self.last_redraw.elapsed().as_secs_f32().min(0.1);
        self.last_redraw = Instant::now();
        let (Some(renderer), Some(camera)) = (&mut self.renderer, &mut self.camera) else {
            return Ok(());
        };
        // Held keys pan and turn smoothly.
        let rate = camera.height * 1.5 * dt;
        let held = |k: &str| self.held.contains(k);
        let (mut right, mut forward) = (0.0, 0.0);
        if held("a") || held("left") {
            right -= rate;
        }
        if held("d") || held("right") {
            right += rate;
        }
        if held("w") || held("up") {
            forward += rate;
        }
        if held("s") || held("down") {
            forward -= rate;
        }
        camera.pan(right, forward);
        if held("q") {
            camera.yaw -= 1.5 * dt;
        }
        if held("e") {
            camera.yaw += 1.5 * dt;
        }
        let (w, h) = renderer.size();
        let view_proj = camera.view_proj(w, h, camera.ground);
        // The drawables the next logic frames draw.
        lock(&self.shared.view).replace(camera.view_region(w, h));
        if let Some(hud) = &self.hud {
            let mut frame = crate::hud::HudFrame::new(w as f32, h as f32, hud.srgb());
            // `drawIconUI` with the view, before `InGameUI::postDraw`'s
            // floating text.
            let zoom = self.defaults.map_or(1.0, |d| {
                crate::icons::zoom(camera.ground, camera.height, d.max_height)
            });
            draw_icon_marks(
                &mut frame,
                &self.marks,
                &mut self.icon_art,
                &view_proj,
                [w as f32, h as f32],
                zoom,
                self.frame,
            );
            draw_labels(&mut frame, &self.labels, &view_proj, [w as f32, h as f32]);
            *lock(&hud.frame) = frame;
        }
        let (right, up) = camera.axes(camera.ground);
        renderer.set_camera_axes(right, up);
        let pivot = [camera.target[0], camera.target[1], camera.ground];
        crate::audio::set_camera(pivot, camera.eye(camera.ground));
        let record_now = self
            .recorder
            .as_ref()
            .is_some_and(|r| self.shown.is_some() && r.last < self.shown);
        let capture = record_now
            || self
                .screenshot
                .as_ref()
                .is_some_and(|(after, _)| self.frame >= *after);
        let shot = renderer.draw(&view_proj, capture)?;
        if let (true, Some((width, height, pixels)), Some(recorder)) =
            (record_now, &shot, &mut self.recorder)
        {
            recorder.write(*width, *height, pixels)?;
            recorder.last = self.shown;
            lock(&self.shared.status).recorded = self.shown;
        }
        if let (Some((width, height, pixels)), Some((_, path))) = (shot, self.screenshot.clone()) {
            let image = Image {
                width,
                height,
                pixels,
            };
            let bytes = if path.extension().is_some_and(|e| e == "ppm") {
                image.to_ppm()
            } else {
                image.to_png()
            };
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, bytes)?;
            eprintln!(
                "screenshot of frame {} written to {}",
                self.frame,
                path.display()
            );
            self.screenshot = None;
            lock(&self.shared.control).quit = true;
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

    fn key_pressed(&mut self, key: &Key, event_loop: &ActiveEventLoop) {
        match key {
            Key::Named(NamedKey::Escape) => {
                lock(&self.shared.control).quit = true;
                event_loop.exit();
            }
            Key::Named(NamedKey::Space) => {
                let mut control = lock(&self.shared.control);
                control.paused = !control.paused;
            }
            Key::Named(NamedKey::Home) => {
                if let (Some(camera), Some(defaults)) = (&mut self.camera, self.defaults) {
                    camera.height = defaults.max_height;
                    camera.yaw = defaults.yaw.to_radians();
                }
            }
            Key::Character(c) => match c.as_str() {
                "." => {
                    let mut control = lock(&self.shared.control);
                    if control.paused {
                        control.steps += 1;
                    }
                }
                "+" | "=" => {
                    let mut control = lock(&self.shared.control);
                    control.speed = crate::watch::step_speed(control.speed, true);
                }
                "-" | "_" => {
                    let mut control = lock(&self.shared.control);
                    control.speed = crate::watch::step_speed(control.speed, false);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

impl ApplicationHandler for App {
    /// The GPU's surface goes before the window it draws to.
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
        let mut attributes = Window::default_attributes()
            .with_title("Iron Dunes 3D viewer")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        if let Some([w, h]) = self.size {
            attributes = attributes
                .with_inner_size(winit::dpi::PhysicalSize::new(w, h))
                .with_resizable(false);
        }
        let made = (|| -> io::Result<(Arc<Window>, Renderer)> {
            let window = Arc::new(event_loop.create_window(attributes).map_err(other)?);
            let renderer = Renderer::new(window.clone())?;
            Ok((window, renderer))
        })();
        // Redraws come from new frames, input and resizes only.
        event_loop.set_control_flow(ControlFlow::Wait);
        match made {
            Ok((window, mut renderer)) => {
                let (device, queue, format) = renderer.gpu();
                let hud = Arc::new(crate::hud::Hud::new(device, queue, format));
                renderer.set_overlay(Box::new(crate::hud::HudOverlay(hud.clone())));
                self.hud = Some(hud);
                window.request_redraw();
                self.window = Some(window);
                self.renderer = Some(renderer);
            }
            Err(error) => self.fail(error, event_loop),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        let (map, latest, finished, new_textures, new_models) = {
            let mut status = lock(&self.shared.status);
            (
                status.map.take(),
                status.latest.take(),
                status.finished.clone(),
                std::mem::take(&mut status.new_textures),
                std::mem::take(&mut status.new_models),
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
            self.camera = Some(Camera::new(&map, self.start_height));
            self.defaults = Some(map.camera);
            if let Some(hud) = &self.hud {
                for (id, texture) in &map.hud_textures {
                    hud.add_texture(*id, texture);
                }
            }
            self.icon_art.library = map.anims;
            self.icon_art.veterancy = map.veterancy;
            self.snow = map.snow;
        }
        let mut changed = false;
        if let (Some(mut drawn), Some(renderer)) = (latest, &mut self.renderer) {
            renderer.set_boxes(&drawn.boxes);
            renderer.set_models(&drawn.models, &drawn.palette);
            match (&self.snow, &self.camera) {
                (Some(snow), Some(camera)) => {
                    // `W3DSnowManager::render`, after the particles.
                    self.sprites.clear();
                    self.sprites.extend_from_slice(&drawn.sprites);
                    let [w, h] = self.window.as_ref().map_or([1024, 768], |w| {
                        let s = w.inner_size();
                        [s.width, s.height]
                    });
                    let (rows, tan_y) = camera.viewport_rows(w, h);
                    snow.flakes(
                        drawn.frame,
                        camera.eye(camera.ground),
                        rows,
                        tan_y,
                        &mut self.sprites,
                    );
                    renderer.set_sprites(&self.sprites);
                }
                _ => renderer.set_sprites(&drawn.sprites),
            }
            renderer.set_ribbons(&drawn.ribbons);
            renderer.set_decals(&drawn.decals, &drawn.streaks);
            renderer.set_water_tracks(&drawn.water_tracks);
            renderer.set_water_frame(drawn.frame);
            renderer.set_shadows(&drawn.casters);
            renderer.set_logic_frame(drawn.frame);
            renderer.set_shroud((drawn.shroud.width > 0).then_some(&drawn.shroud));
            std::mem::swap(&mut self.labels, &mut drawn.labels);
            std::mem::swap(&mut self.marks, &mut drawn.marks);
            self.frame = drawn.frame;
            self.shown = Some(drawn.frame);
            changed = true;
            // Hand the frame's memory back to the worker.
            let mut status = lock(&self.shared.status);
            if status.latest.is_none() {
                status.spare = Some(drawn);
            }
        }
        if let Some(message) = finished {
            if self.screenshot.is_some() {
                self.fail(
                    io::Error::other(format!("the replay ended before the screenshot: {message}")),
                    event_loop,
                );
                return;
            }
        }
        if lock(&self.shared.control).quit {
            event_loop.exit();
            return;
        }
        self.update_title();
        if changed || self.camera.is_some() && self.redraws == 0 {
            self.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                lock(&self.shared.control).quit = true;
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                let started = Instant::now();
                if let Err(error) = self.redraw() {
                    self.fail(error, event_loop);
                    return;
                }
                self.redraws += 1;
                self.redraw_time += started.elapsed();
                if lock(&self.shared.control).quit {
                    event_loop.exit();
                    return;
                }
                self.update_title();
                // Only a moving camera, or a capture the surface did not
                // give a frame for, redraws without a new frame.
                let stats = self.renderer.as_ref().is_some_and(Renderer::stats_on);
                if self.moving() || self.capture_pending() || stats {
                    self.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
                self.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                if let (Some(camera), Some(defaults)) = (&mut self.camera, self.defaults) {
                    // Retail stops at MinCameraHeight and MaxCameraHeight;
                    // the viewer lets you go well past both.
                    camera.height = (camera.height / 1.15f32.powf(notches))
                        .clamp(defaults.min_height * 0.25, defaults.max_height * 8.0);
                }
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let name = Self::key_name(&event.logical_key);
                match event.state {
                    ElementState::Pressed => {
                        if !self.moving() {
                            // Held keys move by the time since the last
                            // redraw: start that clock now.
                            self.last_redraw = Instant::now();
                        }
                        if let Some(name) = name {
                            self.held.insert(name);
                        }
                        if !event.repeat {
                            self.key_pressed(&event.logical_key, event_loop);
                        }
                        self.update_title();
                        self.request_redraw();
                    }
                    ElementState::Released => {
                        if let Some(name) = name {
                            self.held.remove(&name);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn watch3d(args: Watch3dArgs) -> io::Result<()> {
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| io::Error::other(format!("opening the display: {e}")))?;
    let proxy = event_loop.create_proxy();
    let shared = Arc::new(Shared {
        control: Mutex::new(Control {
            paused: false,
            speed: args.speed,
            steps: 0,
            quit: false,
        }),
        status: Mutex::new(Status::default()),
        view: Mutex::new(None),
    });
    let screenshot = args
        .screenshot
        .clone()
        .zip(args.screenshot_after)
        .map(|(path, after)| (after.max(args.from), path));
    let start_height = args.height;
    let size = args.size;
    let record = args.record.clone();
    let worker = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("logic".into())
            .stack_size(256 << 20)
            .spawn(move || {
                let result = run_logic(&args, &shared, &proxy);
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
        shared: shared.clone(),
        window: None,
        renderer: None,
        camera: None,
        defaults: None,
        start_height,
        size,
        frame: 0,
        held: HashSet::new(),
        last_redraw: Instant::now(),
        screenshot,
        error: None,
        title: None,
        shown: None,
        redraws: 0,
        redraw_time: Duration::ZERO,
        hud: None,
        labels: Vec::new(),
        marks: Vec::new(),
        icon_art: IconArt::default(),
        snow: None,
        sprites: Vec::new(),
        recorder: record.map(Recorder::new),
    };
    event_loop.run_app(&mut app).map_err(other)?;
    lock(&shared.control).quit = true;
    if app.redraws > 0 {
        eprintln!(
            "window: {} redraws, {:.2} ms each",
            app.redraws,
            app.redraw_time.as_secs_f64() * 1000.0 / f64::from(app.redraws)
        );
    }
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
    Ok(())
}

// Hooks for `play` (crates/viewer/src/play.rs): the scene pieces it shares
// with watch3d. Nothing above uses them.

/// `GameData`'s camera pitch and yaw (degrees) and minimum and maximum
/// heights.
pub(crate) fn play_camera_defaults(fs: &mut FileSystem) -> [f32; 5] {
    let (c, _) = camera_defaults(fs);
    [c.pitch, c.yaw, c.min_height, c.max_height, c.height]
}

/// `GameData`'s `SelectionFlashSaturationFactor` and
/// `SelectionFlashHouseColor`.
pub(crate) fn play_selection_flash(fs: &mut FileSystem) -> (f32, bool) {
    camera_defaults(fs).1.selection_flash
}

pub(crate) fn play_water(map: &WorldHeightMap, ctx: &NewObjectContext<'_>) -> Vec<[f32; 3]> {
    water_triangles(map, ctx)
}

/// The standing water's textured corners and texture, from `Water.ini`'s
/// `WaterTransparency` and time-of-day `WaterSet`s.
pub(crate) fn play_standing_water(
    map: &WorldHeightMap,
    ctx: &NewObjectContext<'_>,
    water: &[[f32; 3]],
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
) -> StandingWater {
    let mut data = iron_dunes_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Water.ini"[..],
        b"Data\\INI\\Water.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
    }
    let mut look = crate::decals::WaterLook::default();
    if let Some(t) = data
        .water
        .transparency
        .as_ref()
        .or(data.water.transparency_base.as_ref())
    {
        look.transparent_depth = t.transparent_water_depth;
        look.min_opacity = t.min_water_opacity;
        let c = &t.standing_water_color;
        look.standing_colour = [c.red, c.green, c.blue];
        look.additive = t.additive_blend;
        if !t.standing_water_texture.is_empty() {
            look.texture_name = t.standing_water_texture.clone();
        }
    }
    for (packed, s) in look.diffuse.iter_mut().zip(&data.water.settings) {
        let c = &s.water_diffuse_color;
        *packed = ((c.alpha as u32 & 0xff) << 24)
            | ((c.red as u32 & 0xff) << 16)
            | ((c.green as u32 & 0xff) << 8)
            | (c.blue as u32 & 0xff);
    }
    let shade = crate::decals::water_shade(&look, map);
    let ground = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let vertices = crate::decals::water_vertices(water, &look, shade, &ground);
    (
        vertices,
        library.texture(fs, &look.texture_name),
        crate::decals::water_alpha_limit(&look),
        water_sparkle_textures(fs, library),
    )
}

/// `WaterRenderObjClass::init`'s `m_waterSparklesTexture` and
/// `m_waterNoiseTexture`, the extra stages of
/// `m_trapezoidWaterPixelShader`; `None` unless both load.
pub(crate) fn water_sparkle_textures(
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
) -> Option<[u32; 2]> {
    let sparkles = library.texture(fs, b"WaterSurfaceBubbles.tga");
    let noise = library.texture(fs, b"Noise0000.tga");
    sparkles.zip(noise).map(|(s, n)| [s, n])
}

/// The standing water's corners, texture, alpha ceiling, and sparkle and
/// noise textures ([`play_standing_water`]).
pub(crate) type StandingWater = (
    Vec<crate::render3d::DecalVertex>,
    Option<u32>,
    f32,
    Option<[u32; 2]>,
);

/// `WaterRenderObjClass::load` (`WaterTracksRenderSystem::loadTracks`):
/// the shoreline waves of the map's `.wak` file, none when `Water.ini`'s
/// `TransparentWaterDepth` is 0 (`flush` draws nothing then).
pub(crate) fn load_water_tracks(
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
    real_map: Option<&[u8]>,
) -> crate::water_tracks::WaterTracks {
    let mut data = iron_dunes_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Water.ini"[..],
        b"Data\\INI\\Water.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
    }
    let depth = data
        .water
        .transparency
        .as_ref()
        .or(data.water.transparency_base.as_ref())
        .map_or(crate::decals::WaterLook::default().transparent_depth, |t| {
            t.transparent_water_depth
        });
    let Some(path) = real_map.and_then(crate::water_tracks::wak_path) else {
        return Default::default();
    };
    let mut bytes = Vec::new();
    if depth == 0.0 || !matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
        return Default::default();
    }
    let texture = library.texture(fs, crate::water_tracks::WAVE_TEXTURE);
    crate::water_tracks::WaterTracks::load(&bytes, texture)
}

/// The waves' quads at the water's height under each.
fn water_track_quads(
    tracks: &mut crate::water_tracks::WaterTracks,
    ctx: &NewObjectContext<'_>,
) -> Vec<Decal> {
    tracks
        .draw(|x, y| {
            ctx.terrain
                .and_then(|t| t.water_height(x, y).ok().flatten())
        })
        .into_iter()
        .collect()
}

pub(crate) fn play_lights(map: &WorldHeightMap, fs: &mut FileSystem) -> ObjectLights {
    object_lights(map, &camera_defaults(fs).1.infantry_light_scale)
}

/// What a frame draws: boxes, posed models, particles and a player's shroud.
#[derive(Default)]
pub(crate) struct PlayDrawn {
    pub(crate) boxes: Vec<BoxInstance>,
    pub(crate) models: Vec<ModelInstance>,
    pub(crate) palette: Vec<Rows>,
    pub(crate) sprites: Vec<Sprite>,
    pub(crate) ribbons: Vec<crate::streak_line::Ribbon>,
    pub(crate) shroud: Shroud,
    /// Decal shadows, volume shadows' triangles, and tracers and streams.
    pub(crate) decals: Vec<Decal>,
    pub(crate) casters: Vec<[f32; 3]>,
    pub(crate) streaks: Vec<Streak>,
    /// The object that draws each streak (none for a tracer).
    pub(crate) streak_owners: Vec<Option<ObjectId>>,
    /// The shoreline waves' quads.
    pub(crate) water_tracks: Vec<Decal>,
    /// The object drawn by each of the first `owners.len()` models (the
    /// ghosts' models follow).
    pub(crate) owners: Vec<usize>,
}

/// The client side of a live game as watch3d's worker runs it: each logic
/// frame the drawn objects' animation state machines, then the particle
/// systems and FX that their states and the logic's events start.
pub(crate) struct PlayScene {
    animator: Animator,
    effects: Effects,
    flare: Option<u32>,
    client: ClientData,
    textures: VisualTextures,
    /// What the local player sees.
    fog: crate::fog::Fog,
    looks: crate::stealth_look::StealthLooks,
    trees: crate::trees::Trees,
    debris: crate::debris::DebrisDraws,
    /// The tree buffer's lists played since the audio last took them.
    tree_sounds: Vec<(u32, [f32; 3])>,
    /// The shoreline waves.
    water_tracks: std::cell::RefCell<crate::water_tracks::WaterTracks>,
}

impl PlayScene {
    pub(crate) fn new(fs: &mut FileSystem, library: &mut ModelLibrary) -> Self {
        let (_, client) = camera_defaults(fs);
        let mut effects = Effects::new(fs);
        effects.particles.particle_scale = client.particle_scale;
        effects.body_auto = Some(client.body_auto.clone());
        // `MaxParticleCount` of the high `StaticGameLOD`.
        effects.particles.max_particles = 3000;
        effects.shakes = Some(Vec::new());
        Self {
            animator: Animator::new(),
            effects,
            flare: library.texture(fs, b"EXLnzFlar2.tga"),
            client,
            textures: VisualTextures::default(),
            fog: crate::fog::Fog::new(),
            looks: crate::stealth_look::StealthLooks::new(),
            trees: crate::trees::Trees::new(),
            debris: crate::debris::DebrisDraws::new(),
            tree_sounds: Vec::new(),
            water_tracks: Default::default(),
        }
    }

    /// The map's shoreline waves ([`load_water_tracks`]).
    pub(crate) fn load_water_tracks(
        &mut self,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        real_map: &[u8],
    ) {
        self.water_tracks = load_water_tracks(fs, library, Some(real_map)).into();
    }

    /// The FX lists the tree buffer played (`ToppleFX`, `BounceFX`)
    /// since last asked, for their sounds.
    pub(crate) fn take_tree_sounds(&mut self) -> Vec<(u32, [f32; 3])> {
        std::mem::take(&mut self.tree_sounds)
    }

    /// The truck draws' powerslide sounds since last asked.
    pub(crate) fn take_truck_sounds(&mut self) -> Vec<crate::effects::TruckSound> {
        std::mem::take(&mut self.effects.truck_sounds)
    }

    /// The tactical view's `getAxisAlignedViewRegion`: only the drawables
    /// in it are drawn, so only they make their draw states' particle
    /// systems. `None` (no view yet) makes them at once.
    pub(crate) fn set_view_region(&mut self, region: Option<[f32; 4]>) {
        self.effects.view_region = region;
    }

    /// Whether the local player sees the drawable of `id`.
    pub(crate) fn shown(&self, id: ObjectId) -> bool {
        self.fog.shown(id)
    }

    /// The `ViewShake`s played since last asked.
    pub(crate) fn take_shakes(&mut self) -> Vec<([f32; 3], usize)> {
        self.effects
            .shakes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The middle of the first laser drawn, on the ground's plane.
    pub(crate) fn laser_spot(&self) -> Option<[f32; 2]> {
        self.effects
            .lasers
            .first()
            .map(|l| [0, 1].map(|i| (l.start[i] + l.end[i]) * 0.5))
    }

    /// One logic frame of the client: animation, then effects.
    pub(crate) fn step(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        local_player: usize,
    ) {
        self.effects.local_player = Some(local_player);
        crate::client_profile::mark();
        // `GameClient::update`: each drawable's shroud status, then its
        // update. The ghosts' snapshots are posed after the update (a
        // drawable's models are only known once it has animated; the
        // structures they show do not move).
        let snaps = self.fog.update(list, ctx, local_player, ctx.frame);
        crate::client_profile::phase("step.fog");
        animate_frame(list, ctx, fs, library, &mut self.animator);
        crate::client_profile::phase("step.animate");
        self.looks.update(list, ctx, Some(local_player));
        let (mut models, mut palette, mut captures) = (Vec::new(), Vec::new(), Vec::new());
        for index in snaps {
            models.clear();
            palette.clear();
            let colour = drawn_house_colour(list, ctx, index, Some(local_player));
            object_models(
                list,
                ctx,
                library,
                &self.animator,
                &self.effects,
                index,
                colour,
                &mut models,
                &mut palette,
                &mut captures,
                None,
            );
            self.fog.snapshot(list, index, &models, &palette);
        }
        self.effects
            .particles
            .obscured
            .clone_from(&self.fog.obscured);
        crate::client_profile::phase("step.looks_ghosts");
        self.trees.observe(list, ctx, fs, library);
        self.debris.draw(
            list,
            ctx,
            fs,
            library,
            self.effects.view_region,
            &mut self.trees.fx,
        );
        self.tree_sounds.extend_from_slice(&self.trees.fx);
        self.effects.client_fx.append(&mut self.trees.fx);
        crate::client_profile::phase("step.trees_debris");
        self.effects.update(list, ctx, fs, library, &self.animator);
        crate::client_profile::phase("step.effects_particles");
        self.trees
            .step(list, ctx, fs, library, self.effects.local_player);
        self.textures.load(list, ctx, fs, library);
        self.water_tracks.get_mut().step();
        crate::client_profile::phase("step.rest");
    }

    /// The frame as `player` sees it.
    pub(crate) fn draw(
        &self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        player: usize,
    ) -> PlayDrawn {
        let mut drawn = DrawnFrame::default();
        crate::client_profile::mark();
        drawables(
            list,
            ctx,
            library,
            &self.animator,
            &self.effects,
            self.flare,
            Some(&self.fog),
            &self.looks,
            &mut drawn,
        );
        crate::client_profile::phase("draw.drawables");
        player_shroud(list, player, self.client.shroud_levels, &mut drawn.shroud);
        self.trees
            .draw(library, &mut drawn.models, &mut drawn.palette);
        crate::client_profile::phase("draw.shroud_trees");
        let (mut decals, casters, mut streaks, mut streak_owners) = frame_extras(
            list,
            ctx,
            library,
            &self.effects,
            &self.textures,
            &drawn.models,
            &drawn.owners,
            &drawn.palette,
        );
        // Projectile streams and laser beams are their objects' draw
        // modules, and `Drawable::draw` returns before any of them runs
        // while the drawable is hidden or fully obscured by the shroud.
        crate::client_profile::phase("draw.extras");
        hide_streaks(&mut streaks, &mut streak_owners, |id| self.fog.shown(id));
        if let Some(terrain) = ctx.terrain {
            self.trees.shadows(terrain.height_map, &mut decals);
        }
        // The ghost objects, as their drawables were when they fogged.
        for ghost in self.fog.drawn_ghosts() {
            let base = drawn.palette.len() as u32;
            drawn.palette.extend_from_slice(&ghost.palette);
            drawn
                .models
                .extend(ghost.models.iter().map(|m| ModelInstance {
                    bone_base: m.bone_base + base,
                    ..*m
                }));
        }
        PlayDrawn {
            boxes: drawn.boxes,
            models: drawn.models,
            palette: drawn.palette,
            sprites: drawn.sprites,
            ribbons: drawn.ribbons,
            shroud: drawn.shroud,
            decals,
            casters,
            streaks,
            streak_owners,
            water_tracks: water_track_quads(&mut self.water_tracks.borrow_mut(), ctx),
            owners: drawn.owners,
        }
    }

    /// The local player's view of the objects.
    pub(crate) fn fog(&self) -> &crate::fog::Fog {
        &self.fog
    }

    /// The drawables' animation states.
    pub(crate) fn animator(&self) -> &Animator {
        &self.animator
    }

    /// The client's effects, for the tests.
    #[cfg(test)]
    pub(crate) fn effects(&self) -> &Effects {
        &self.effects
    }

    /// Each particle uplink cannon's client beams, for the draw checks.
    pub(crate) fn uplink_lasers(&self) -> Vec<crate::effects::UplinkBeams> {
        self.effects.uplink_lasers()
    }

    /// Each drawable's terrain tracks, by object and draw module.
    pub(crate) fn tracks(
        &self,
    ) -> &std::collections::HashMap<(ObjectId, usize), crate::decals::Track> {
        &self.effects.tracks
    }
}

#[cfg(test)]
mod streak_tests {
    use super::*;
    use crate::render3d::Streak;

    #[test]
    fn a_hidden_object_draws_no_stream_or_laser_streaks() {
        let streak = |x: f32| Streak {
            a: [x, 0.0, 0.0],
            b: [x, 1.0, 0.0],
            width: 1.0,
            colour: [1.0; 4],
            texture: None,
            blend: crate::render3d::DecalBlend::Additive,
            v: [0.0, 1.0],
        };
        let (seen, fogged): (ObjectId, ObjectId) = (7, 9);
        let mut streaks = vec![streak(0.0), streak(1.0), streak(2.0), streak(3.0)];
        let mut owners = vec![None, Some(seen), Some(fogged), Some(seen)];
        hide_streaks(&mut streaks, &mut owners, |id| id != fogged);
        assert_eq!(owners, vec![None, Some(seen), Some(seen)]);
        assert_eq!(
            streaks.iter().map(|s| s.a[0]).collect::<Vec<_>>(),
            vec![0.0, 1.0, 3.0]
        );
    }
}

#[cfg(test)]
mod view_region_tests {
    use super::*;

    fn camera(yaw: f32) -> Camera {
        Camera {
            target: [1000.0, 2000.0],
            height: 300.0,
            yaw,
            pitch: 37.5f32.to_radians(),
            ground: 0.0,
            view_height: 0.8,
        }
    }

    /// `W3DView::getAxisAlignedViewRegion`: the box holds the ground the
    /// tactical view shows, overscanned by 75 and by 60 more at low y;
    /// the far edge reaches further from the target than the near one.
    #[test]
    fn the_view_region_boxes_what_the_tactical_view_shows_with_retails_overscan() {
        let c = camera(0.0);
        let r = c.view_region(1024, 768);
        assert!(r[0] < 1000.0 && 1000.0 < r[2] && r[1] < 2000.0 && 2000.0 < r[3]);
        // Symmetric across the view at yaw 0.
        assert!(((1000.0 - r[0]) - (r[2] - 1000.0)).abs() < 0.1);
        // The far edge reaches further than the near one, less its 60.
        assert!(r[3] - 2000.0 > 2000.0 - (r[1] + 60.0));
        // A shorter tactical view (the control bar up) shows less ground.
        let full = Camera {
            view_height: 1.0,
            ..c
        }
        .view_region(1024, 768);
        assert!(full[3] - full[1] > r[3] - r[1]);
        // Turned half round, still symmetric about the target in x.
        let back = camera(std::f32::consts::PI).view_region(1024, 768);
        assert!((back[0] + back[2] - 2000.0).abs() < 0.1);
        // ... and the far side is now at low y.
        assert!(2000.0 - back[1] > back[3] - 2000.0);
    }
}

#[cfg(test)]
mod infantry_light_tests {
    use super::*;
    use iron_dunes_map::height_map::{GlobalLighting, TerrainLighting};

    /// `updateFixedLightEnvironments` scales infantry's lights by
    /// `m_infantryLightScale[m_timeOfDay]`: the map's time of day picks
    /// the scale (retail's GameData.ini: 100 by day, 200 by evening and
    /// night, so infantry take each light's diffuse capped at 1).
    #[test]
    fn infantry_lights_take_the_scale_of_the_maps_time_of_day() {
        let light = TerrainLighting {
            ambient: [0.1; 3],
            diffuse: [0.2; 3],
            light_pos: [0.0, 0.0, -1.0],
        };
        let scales = [0.0, 100.0, 110.0, 200.0, 210.0];
        for (time_of_day, want) in [(1, 100.0), (2, 110.0), (3, 200.0), (4, 210.0)] {
            let map = WorldHeightMap {
                lighting: Some(GlobalLighting {
                    time_of_day,
                    terrain_lighting: [[light; 3]; 4],
                    terrain_objects_lighting: [[light; 3]; 4],
                    shadow_color: None,
                }),
                ..WorldHeightMap::default()
            };
            assert_eq!(object_lights(&map, &scales).infantry_scale, want);
        }
    }
}

#[cfg(test)]
mod oracle_view_tests {
    use super::*;

    /// ShockWave's Urban start (wy3, wb4): ground 156.25, capped at 120
    /// for retail 1.04's pivot. The screenshot oracle logs the pivot it
    /// re-grounded at 156.25 and stands its eye MaxCameraHeight (390)
    /// above it, where 1.04's eye stands 426.25 above its 120 pivot.
    #[test]
    fn the_oracles_eye_stands_max_camera_height_above_its_logged_pivot() {
        let camera = CameraDefaults {
            pitch: 37.5,
            yaw: 0.0,
            min_height: 150.0,
            max_height: 390.0,
            height: 232.0,
        };
        let view = RetailView {
            target: [2681.4, 469.5],
            ground: 120.0,
            height: 156.25 + 390.0 - 120.0,
        };
        assert_eq!(oracle_view_height(Some(156.25), &view, camera), 390.0);
        assert_eq!(oracle_view_height(None, &view, camera), 426.25);
    }
}

#[cfg(test)]
mod water_tests {
    use super::*;

    /// `m_trapezoidWaterPixelShader`'s sparkle and noise stages find their
    /// textures in the install (`WaterSurfaceBubbles`, `Noise0000`), so
    /// the standing water draws through it in both views.
    #[test]
    fn the_standing_waters_sparkle_and_noise_textures_load() {
        let Ok(paths) = iron_dunes_tools::headless::InstallPaths::from_env() else {
            eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
            return;
        };
        let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
        let mut library = ModelLibrary::new();
        let [sparkles, noise] =
            water_sparkle_textures(&mut fs, &mut library).expect("both textures");
        assert_ne!(sparkles, noise);
    }
}
