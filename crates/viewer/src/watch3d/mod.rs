//! `watch3d`: the replay in 3D. A worker thread runs the logic at 30
//! frames a second times the speed; on its first frame it cuts the map's
//! terrain tiles and builds the terrain mesh, and on each drawn frame it
//! hands the window what to draw (models, boxes, particles, decals). The
//! window draws it with wgpu under a `W3DView`-like camera (`CameraPitch`,
//! `CameraYaw`, `MaxCameraHeight` from `GameData.ini`, a 50 degree
//! horizontal field of view).
//!
//! Much of this module is shared with `play`, which draws a live game the
//! same way.
//!
//! # Layout
//!
//! This file keeps [`watch3d`] (the entry point), its arguments and the
//! state the worker and the window share. The children:
//! - `view`: camera settings from `GameData` and a replay's start view;
//! - `drawables`: each drawn object's models, colours, lights, riders and
//!   icons, and the frame's decals and streaks;
//! - `water`: water triangles, standing water and water tracks;
//! - `scene`: [`PlayScene`], `play`'s client side of a live game;
//! - `recorder`: `--record`'s ffmpeg pipe;
//! - `logic`: `watch3d`'s worker thread;
//! - `window`: `watch3d`'s camera, keys and winit events.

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

mod drawables;
mod logic;
mod recorder;
mod scene;
mod view;
mod water;
mod window;

use drawables::*;
pub(crate) use drawables::{
    animate_frame, drawn_house_colour, drawn_rider, house_colour, play_lights,
};
use logic::*;
pub(crate) use recorder::Recorder;
pub(crate) use scene::{PlayDrawn, PlayScene};
use view::*;
pub(crate) use view::{
    camera_defaults, play_camera_defaults, play_selection_flash, retail_start_view, CameraDefaults,
    ClientData,
};
use water::*;
pub(crate) use water::{load_water_tracks, play_standing_water, play_water, StandingWater};
use window::*;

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
