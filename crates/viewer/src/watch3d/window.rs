//! `watch3d`'s window: the free camera ([`Camera`]), keys and redraws, and
//! winit's event handling.

use super::*;

/// Where the camera looks from.
#[derive(Debug, Clone, Copy)]
pub(super) struct Camera {
    pub(super) target: [f32; 2],
    /// Height above the target.
    pub(super) height: f32,
    pub(super) yaw: f32,
    pub(super) pitch: f32,
    pub(super) ground: f32,
    /// The tactical view's share of the window's height, from its top.
    pub(super) view_height: f32,
}

impl Camera {
    pub(super) fn new(map: &MapData, height: Option<f32>) -> Self {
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
    pub(super) fn eye(&self, ground: f32) -> [f32; 3] {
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
    pub(super) fn view_proj(&self, width: u32, height: u32, ground: f32) -> [f32; 16] {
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
    pub(super) fn viewport_rows(&self, width: u32, height: u32) -> (f32, f32) {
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
    pub(super) fn view_region(&self, width: u32, height: u32) -> [f32; 4] {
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
    pub(super) fn axes(&self, ground: f32) -> ([f32; 3], [f32; 3]) {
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
    pub(super) fn pan(&mut self, right: f32, forward: f32) {
        let (s, c) = self.yaw.sin_cos();
        self.target[0] += c * right - s * forward;
        self.target[1] += s * right + c * forward;
    }
}

pub(super) struct App {
    pub(super) shared: Arc<Shared>,
    pub(super) window: Option<Arc<Window>>,
    pub(super) renderer: Option<Renderer>,
    pub(super) camera: Option<Camera>,
    pub(super) defaults: Option<CameraDefaults>,
    pub(super) start_height: Option<f32>,
    /// The window's physical size, if fixed.
    pub(super) size: Option<[u32; 2]>,
    pub(super) frame: u32,
    pub(super) held: HashSet<String>,
    pub(super) last_redraw: Instant,
    pub(super) screenshot: Option<(u32, PathBuf)>,
    pub(super) error: Option<io::Error>,
    pub(super) title: Option<(u32, f32, bool)>,
    /// The frame whose objects the renderer holds.
    pub(super) shown: Option<u32>,
    pub(super) recorder: Option<Recorder>,
    /// Redraws and the time they took, for the closing line.
    pub(super) redraws: u32,
    pub(super) redraw_time: Duration,
    /// The text over the world, on the HUD's layer.
    pub(super) hud: Option<Arc<crate::hud::Hud>>,
    pub(super) labels: Vec<WorldLabel>,
    pub(super) marks: Vec<IconMark>,
    pub(super) icon_art: IconArt,
    pub(super) snow: Option<crate::snow::Snow>,
    /// The frame's particles with the snow added.
    pub(super) sprites: Vec<Sprite>,
}

/// The keys that move the camera while held.
pub(super) const CAMERA_KEYS: [&str; 10] =
    ["a", "d", "w", "s", "q", "e", "left", "right", "up", "down"];

impl App {
    pub(super) fn request_redraw(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Whether a held key moves the camera, so the next vsync redraws.
    pub(super) fn moving(&self) -> bool {
        CAMERA_KEYS.iter().any(|k| self.held.contains(*k))
    }

    /// A recording or screenshot still waiting for the shown frame.
    pub(super) fn capture_pending(&self) -> bool {
        self.recorder
            .as_ref()
            .is_some_and(|r| self.shown.is_some() && r.last < self.shown)
            || self
                .screenshot
                .as_ref()
                .is_some_and(|(after, _)| self.frame >= *after)
    }

    pub(super) fn fail(&mut self, error: io::Error, event_loop: &ActiveEventLoop) {
        self.error = Some(error);
        lock(&self.shared.control).quit = true;
        event_loop.exit();
    }

    pub(super) fn update_title(&mut self) {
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

    pub(super) fn redraw(&mut self) -> io::Result<()> {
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

    pub(super) fn key_name(key: &Key) -> Option<String> {
        Some(match key {
            Key::Named(NamedKey::ArrowLeft) => "left".into(),
            Key::Named(NamedKey::ArrowRight) => "right".into(),
            Key::Named(NamedKey::ArrowUp) => "up".into(),
            Key::Named(NamedKey::ArrowDown) => "down".into(),
            Key::Character(c) => c.to_lowercase(),
            _ => return None,
        })
    }

    pub(super) fn key_pressed(&mut self, key: &Key, event_loop: &ActiveEventLoop) {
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
