//! `watch3d`: the replay in 3D. A worker thread runs the logic at 30
//! frames a second times the speed; on its first frame it cuts the map's
//! terrain tiles and builds the terrain mesh, and on each drawn frame it
//! hands the window the objects as boxes. The window draws them with wgpu
//! under a `W3DView`-like camera (`CameraPitch`, `CameraYaw`,
//! `MaxCameraHeight` from `GameData.ini`, a 50 degree horizontal field of
//! view).

use crate::render3d::{look_at, mul, perspective, BoxInstance, Renderer};
use crate::terrain3d::{build_mesh, Atlas, Mesh, Tiles};
use iron_dunes_data::thing::{GEOMETRY_NAMES, KIND_OF_NAMES};
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::object::{NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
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
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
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
}

/// The camera's settings from `GameData`, in degrees and world units.
#[derive(Debug, Clone, Copy)]
struct CameraDefaults {
    pitch: f32,
    yaw: f32,
    min_height: f32,
    max_height: f32,
}

/// What the window needs once: the terrain, the camera and the map's size.
struct MapData {
    mesh: Mesh,
    atlas: Atlas,
    water: Vec<[f32; 3]>,
    camera: CameraDefaults,
    /// Where the camera starts: the first player's command centre, or the
    /// map's middle.
    start: [f32; 2],
}

struct Control {
    paused: bool,
    speed: f32,
    steps: u32,
    quit: bool,
}

#[derive(Default)]
struct Status {
    map: Option<MapData>,
    latest: Option<(u32, Vec<BoxInstance>)>,
    finished: Option<String>,
}

struct Shared {
    control: Mutex<Control>,
    status: Mutex<Status>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// `GameData`'s camera fields from `Data\INI\Default\GameData.ini` and
/// `Data\INI\GameData.ini`; the retail values if they cannot be read.
fn camera_defaults(fs: &mut FileSystem) -> CameraDefaults {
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
    if !loaded || g.camera_pitch <= 0.0 || g.max_camera_height <= 0.0 {
        return CameraDefaults {
            pitch: 37.5,
            yaw: 0.0,
            min_height: 120.0,
            max_height: 310.0,
        };
    }
    CameraDefaults {
        pitch: g.camera_pitch,
        yaw: g.camera_yaw,
        min_height: g.min_camera_height,
        max_height: g.max_camera_height,
    }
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

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

/// Every drawn object's box.
fn boxes(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<BoxInstance> {
    let structure = kind_bit("STRUCTURE");
    let projectile = kind_bit("PROJECTILE");
    let shrub = kind_bit("SHRUBBERY") | kind_bit("OPTIMIZED_TREE");
    let box_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "BOX");
    let sphere_geometry = GEOMETRY_NAMES.iter().position(|n| *n == "SPHERE");
    let mut out = Vec::with_capacity(list.registered.len());
    for &index in &list.registered {
        let object = &list.objects[index];
        if object.status & OBJECT_STATUS_DESTROYED != 0 || object.contained_by.is_some() {
            continue;
        }
        let kind = ctx.things.templates[object.template].kind_of;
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
        let team = &ctx.teams.teams[object.team];
        let owner = ctx.teams.prototypes[team.prototype].owner;
        let rgb = ctx
            .players
            .players
            .get(owner)
            .map_or([150, 150, 150], |p| player_rgb(p.color));
        let mut colour = rgb.map(|c| f32::from(c) / 255.0);
        let (half, z) = if kind & projectile != 0 {
            colour = [1.0, 0.92, 0.45];
            ([1.2, 1.2, 1.2], object.position[2] - 1.2)
        } else if kind & shrub != 0 {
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
    out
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
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref())?;
    if let Some(root) = &user_data_root {
        fs.set_user_data_root(root.clone());
    }
    let camera = camera_defaults(&mut fs);
    eprintln!(
        "camera: pitch {} yaw {} height {}..{}",
        camera.pitch, camera.yaw, camera.min_height, camera.max_height
    );
    let options = ReplayOptions {
        frames: None,
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut have_map = false;
    let mut due = Instant::now();
    let mut last_draw: Option<Instant> = None;
    let summary = run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, map| {
        if !have_map {
            have_map = true;
            let started = Instant::now();
            let tiles = Tiles::load(map, ctx.terrain.and_then(|t| t.terrain_types), &mut fs);
            let loaded = tiles.tiles.iter().filter(|t| t.is_some()).count();
            let mesh = build_mesh(map, &tiles);
            let atlas = tiles.atlas();
            let water = water_triangles(map, ctx);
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
            let extent = [
                cells_x as f32 * MAP_XY_FACTOR,
                cells_y as f32 * MAP_XY_FACTOR,
            ];
            lock(&shared.status).map = Some(MapData {
                mesh,
                atlas,
                water,
                camera,
                start: start.unwrap_or([extent[0] / 2.0, extent[1] / 2.0]),
            });
            let _ = proxy.send_event(());
            due = Instant::now();
        }
        let frame = ctx.frame.saturating_sub(1);
        if frame < args.from {
            if lock(&shared.control).quit {
                return Ok(false);
            }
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
        if !stepped {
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
        if draw {
            lock(&shared.status).latest = Some((frame, boxes(list, ctx)));
            last_draw = Some(now);
            let _ = proxy.send_event(());
        }
        Ok(true)
    })?;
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
}

impl Camera {
    fn new(map: &MapData, height: Option<f32>) -> Self {
        Self {
            target: map.start,
            height: height.unwrap_or(map.camera.max_height),
            yaw: map.camera.yaw.to_radians(),
            pitch: map.camera.pitch.to_radians(),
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

    fn view_proj(&self, aspect: f32, ground: f32) -> [f32; 16] {
        let eye = self.eye(ground);
        let target = [self.target[0], self.target[1], ground];
        let view = look_at(eye, target, [0.0, 0.0, 1.0]);
        let far = (self.height * 30.0).max(5000.0);
        let proj = perspective(50f32.to_radians(), aspect, 2.0, far);
        mul(&proj, &view)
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
    frame: u32,
    held: HashSet<String>,
    last_redraw: Instant,
    screenshot: Option<(u32, PathBuf)>,
    error: Option<io::Error>,
    title: Option<(u32, f32, bool)>,
}

impl App {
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
        let view_proj = camera.view_proj(w as f32 / h.max(1) as f32, 0.0);
        let capture = self
            .screenshot
            .as_ref()
            .is_some_and(|(after, _)| self.frame >= *after);
        let shot = renderer.draw(&view_proj, capture)?;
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
        self.renderer = None;
        self.window = None;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Iron Dunes 3D viewer")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        let made = (|| -> io::Result<(Arc<Window>, Renderer)> {
            let window = Arc::new(event_loop.create_window(attributes).map_err(other)?);
            let renderer = Renderer::new(window.clone())?;
            Ok((window, renderer))
        })();
        match made {
            Ok((window, renderer)) => {
                window.request_redraw();
                self.window = Some(window);
                self.renderer = Some(renderer);
            }
            Err(error) => self.fail(error, event_loop),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        let (map, latest, finished) = {
            let mut status = lock(&self.shared.status);
            (
                status.map.take(),
                status.latest.take(),
                status.finished.clone(),
            )
        };
        if let (Some(map), Some(renderer)) = (map, &mut self.renderer) {
            renderer.set_map(&map.mesh, &map.atlas, &map.water);
            self.camera = Some(Camera::new(&map, self.start_height));
            self.defaults = Some(map.camera);
        }
        if let (Some((frame, boxes)), Some(renderer)) = (latest, &mut self.renderer) {
            renderer.set_boxes(&boxes);
            self.frame = frame;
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
        self.update_title();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                lock(&self.shared.control).quit = true;
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.redraw() {
                    self.fail(error, event_loop);
                    return;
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
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let name = Self::key_name(&event.logical_key);
                match event.state {
                    ElementState::Pressed => {
                        if let Some(name) = name {
                            self.held.insert(name);
                        }
                        if !event.repeat {
                            self.key_pressed(&event.logical_key, event_loop);
                        }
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
    });
    let screenshot = args
        .screenshot
        .clone()
        .zip(args.screenshot_after)
        .map(|(path, after)| (after.max(args.from), path));
    let start_height = args.height;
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
        frame: 0,
        held: HashSet::new(),
        last_redraw: Instant::now(),
        screenshot,
        error: None,
        title: None,
    };
    event_loop.run_app(&mut app).map_err(other)?;
    lock(&shared.control).quit = true;
    let logic = worker
        .join()
        .map_err(|_| io::Error::other("the logic thread panicked"))?;
    if let Some(error) = app.error {
        return Err(error);
    }
    eprintln!("{}", logic?);
    Ok(())
}
