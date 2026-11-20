//! `watch`: the replay in a window. The logic runs on a worker thread at
//! 30 frames a second times the speed and hands the latest drawn frame to
//! the window, which shows it panned and zoomed. When the logic falls
//! behind its schedule it skips drawing, never logic frames.

use crate::scene::Canvas;
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::replay::{run_replay_observed, ReplayOptions};
use oxide_hour_viewer::{Image, Viewport};
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

pub struct WatchArgs {
    pub replay: PathBuf,
    pub from: u32,
    pub scale: f32,
    pub speed: f32,
    pub screenshot_after: Option<u32>,
    pub screenshot: Option<PathBuf>,
}

const SPEEDS: [f32; 7] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];
const BACKGROUND: u32 = 0x0020_2020;
/// The most a lagging logic may draw: one frame this often.
const LAGGING_DRAW_INTERVAL: Duration = Duration::from_millis(100);
/// The fastest it draws when on time.
const DRAW_INTERVAL: Duration = Duration::from_micros(16_000);

/// The nearest offered speed to `speed`.
pub fn clamp_speed(speed: f32) -> f32 {
    SPEEDS
        .iter()
        .copied()
        .min_by(|a, b| (a - speed).abs().total_cmp(&(b - speed).abs()))
        .expect("speeds")
}

pub fn step_speed(speed: f32, up: bool) -> f32 {
    let i = SPEEDS.iter().position(|s| *s == speed).unwrap_or(2);
    let i = if up {
        (i + 1).min(SPEEDS.len() - 1)
    } else {
        i.saturating_sub(1)
    };
    SPEEDS[i]
}

/// What the window asks of the logic.
struct Control {
    paused: bool,
    speed: f32,
    steps: u32,
    quit: bool,
}

/// A drawn frame waiting for the window.
struct Drawn {
    frame: u32,
    image: Arc<Image>,
}

#[derive(Default)]
struct Status {
    latest: Option<Drawn>,
    /// The logic's last frame run, and whether the replay is over.
    frame: u32,
    finished: Option<String>,
}

struct Shared {
    control: Mutex<Control>,
    status: Mutex<Status>,
}

/// An error from the window crates, whose errors need not be `Send`.
fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The worker: run the replay, pacing and drawing as the window asks.
fn run_logic(args: &WatchArgs, shared: &Shared, proxy: &EventLoopProxy<()>) -> io::Result<String> {
    let paths = InstallPaths::from_env()?;
    let user_data_root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let options = ReplayOptions {
        frames: None,
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut canvas: Option<Canvas> = None;
    let mut due = Instant::now();
    let mut last_draw: Option<Instant> = None;
    let summary = run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, map| {
        // The state after logic frame `frame` (the counter has moved on).
        let frame = ctx.frame.saturating_sub(1);
        lock(&shared.status).frame = frame;
        if frame < args.from {
            if lock(&shared.control).quit {
                return Ok(false);
            }
            due = Instant::now();
            return Ok(true);
        }
        // Wait while paused, unless asked for a step.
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
            let interval = Duration::from_secs_f64(1.0 / (30.0 * f64::from(speed)));
            due += interval;
            if due > now {
                std::thread::sleep(due - now);
            } else if now - due > Duration::from_millis(250) {
                // Too far behind to catch up: forget the debt.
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
            || if behind {
                since.is_some_and(|s| s >= LAGGING_DRAW_INTERVAL)
            } else {
                since.is_some_and(|s| s >= DRAW_INTERVAL)
            };
        if draw {
            let canvas = canvas.get_or_insert_with(|| Canvas::new(map, ctx, args.scale));
            let image = Arc::new(canvas.draw(list, ctx, frame, 0.0));
            lock(&shared.status).latest = Some(Drawn { frame, image });
            last_draw = Some(now);
            // The window may already be gone.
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

struct Graphics {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

struct App {
    shared: Arc<Shared>,
    graphics: Option<Graphics>,
    shown: Option<Drawn>,
    view: Option<Viewport>,
    cursor: (f32, f32),
    screenshot: Option<(u32, PathBuf)>,
    error: Option<io::Error>,
    title_frame: Option<(u32, f32, bool)>,
}

impl App {
    fn window_size(&self) -> (usize, usize) {
        self.graphics.as_ref().map_or((1, 1), |g| {
            let size = g.window.inner_size();
            (size.width.max(1) as usize, size.height.max(1) as usize)
        })
    }

    fn frame_size(&self) -> (usize, usize) {
        self.shown
            .as_ref()
            .map_or((1, 1), |d| (d.image.width, d.image.height))
    }

    fn update_title(&mut self) {
        let Some(graphics) = &self.graphics else {
            return;
        };
        let (paused, speed) = {
            let control = lock(&self.shared.control);
            (control.paused, control.speed)
        };
        let frame = self.shown.as_ref().map_or(0, |d| d.frame);
        if self.title_frame == Some((frame, speed, paused)) {
            return;
        }
        self.title_frame = Some((frame, speed, paused));
        let seconds = frame / 30;
        let finished = lock(&self.shared.status).finished.is_some();
        graphics.window.set_title(&format!(
            "Oxide Hour viewer - frame {frame} ({}:{:02}) - {speed}x{}{}",
            seconds / 60,
            seconds % 60,
            if paused { " - paused" } else { "" },
            if finished { " - end" } else { "" },
        ));
    }

    fn redraw(&mut self) -> io::Result<()> {
        let window_size = self.window_size();
        let frame_size = self.frame_size();
        let view = *self
            .view
            .get_or_insert_with(|| Viewport::fitted(frame_size));
        let Some(graphics) = &mut self.graphics else {
            return Ok(());
        };
        let (Some(w), Some(h)) = (
            NonZeroU32::new(window_size.0 as u32),
            NonZeroU32::new(window_size.1 as u32),
        ) else {
            return Ok(());
        };
        graphics.surface.resize(w, h).map_err(other)?;
        let mut buffer = graphics.surface.buffer_mut().map_err(other)?;
        match &self.shown {
            Some(drawn) => view.blit(&drawn.image, window_size, &mut buffer, BACKGROUND),
            None => buffer.fill(BACKGROUND),
        }
        let shot = match (&self.screenshot, &self.shown) {
            (Some((after, path)), Some(drawn)) if drawn.frame >= *after => Some((
                path.clone(),
                Image::from_xrgb(window_size.0, window_size.1, &buffer),
            )),
            _ => None,
        };
        buffer.present().map_err(other)?;
        if let Some((path, image)) = shot {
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
                self.shown.as_ref().map_or(0, |d| d.frame),
                path.display()
            );
            self.screenshot = None;
            lock(&self.shared.control).quit = true;
        }
        Ok(())
    }

    fn key(&mut self, key: &Key, event_loop: &ActiveEventLoop) {
        let (window, frame) = (self.window_size(), self.frame_size());
        let pan = |app: &mut App, dx: f32, dy: f32| {
            if let Some(view) = &mut app.view {
                view.pan(dx, dy, window, frame);
            }
        };
        match key {
            Key::Named(NamedKey::Escape) => {
                lock(&self.shared.control).quit = true;
                event_loop.exit();
            }
            Key::Named(NamedKey::Space) => {
                let mut control = lock(&self.shared.control);
                control.paused = !control.paused;
            }
            Key::Named(NamedKey::Home) => self.view = Some(Viewport::fitted(frame)),
            Key::Named(NamedKey::ArrowLeft) => pan(self, -0.1, 0.0),
            Key::Named(NamedKey::ArrowRight) => pan(self, 0.1, 0.0),
            Key::Named(NamedKey::ArrowUp) => pan(self, 0.0, -0.1),
            Key::Named(NamedKey::ArrowDown) => pan(self, 0.0, 0.1),
            Key::Character(c) => match c.as_str() {
                "." => {
                    let mut control = lock(&self.shared.control);
                    if control.paused {
                        control.steps += 1;
                    }
                }
                "+" | "=" => {
                    let mut control = lock(&self.shared.control);
                    control.speed = step_speed(control.speed, true);
                }
                "-" | "_" => {
                    let mut control = lock(&self.shared.control);
                    control.speed = step_speed(control.speed, false);
                }
                "a" | "A" => pan(self, -0.1, 0.0),
                "d" | "D" => pan(self, 0.1, 0.0),
                "w" | "W" => pan(self, 0.0, -0.1),
                "s" | "S" => pan(self, 0.0, 0.1),
                _ => return,
            },
            _ => return,
        }
        self.request_redraw();
    }

    fn request_redraw(&self) {
        if let Some(graphics) = &self.graphics {
            graphics.window.request_redraw();
        }
    }

    fn fail(&mut self, error: io::Error, event_loop: &ActiveEventLoop) {
        self.error = Some(error);
        lock(&self.shared.control).quit = true;
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.graphics.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Oxide Hour viewer")
            .with_inner_size(LogicalSize::new(1100.0, 1100.0));
        let made = (|| -> io::Result<Graphics> {
            let window = Rc::new(event_loop.create_window(attributes).map_err(other)?);
            let context = softbuffer::Context::new(window.clone()).map_err(other)?;
            let surface = softbuffer::Surface::new(&context, window.clone()).map_err(other)?;
            Ok(Graphics { window, surface })
        })();
        match made {
            Ok(graphics) => self.graphics = Some(graphics),
            Err(error) => self.fail(error, event_loop),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        let (latest, finished) = {
            let mut status = lock(&self.shared.status);
            (status.latest.take(), status.finished.clone())
        };
        if let Some(drawn) = latest {
            if self.view.is_none() || self.frame_size() != (drawn.image.width, drawn.image.height) {
                self.view = Some(Viewport::fitted((drawn.image.width, drawn.image.height)));
            }
            self.shown = Some(drawn);
            self.request_redraw();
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
                }
                self.update_title();
            }
            WindowEvent::Resized(_) => self.request_redraw(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                let (window, frame) = (self.window_size(), self.frame_size());
                let (x, y) = self.cursor;
                if let Some(view) = &mut self.view {
                    view.zoom_at(1.25f32.powf(notches), x, y, window, frame);
                }
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key(&event.logical_key, event_loop);
            }
            _ => {}
        }
    }
}

pub fn watch(args: WatchArgs) -> io::Result<()> {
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
    let worker = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("logic".into())
            // The headless game recurses deeply on some maps.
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
        graphics: None,
        shown: None,
        view: None,
        cursor: (0.0, 0.0),
        screenshot,
        error: None,
        title_frame: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_step_through_the_offered_ones_and_stop_at_the_ends() {
        assert_eq!(clamp_speed(3.0), 2.0);
        assert_eq!(clamp_speed(100.0), 16.0);
        assert_eq!(step_speed(1.0, true), 2.0);
        assert_eq!(step_speed(16.0, true), 16.0);
        assert_eq!(step_speed(0.25, false), 0.25);
        assert_eq!(step_speed(0.5, false), 0.25);
    }
}
