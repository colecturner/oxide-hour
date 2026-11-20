//! The window's event loop (`winit::ApplicationHandler`): creating the
//! window and renderer, the logic thread's wake-ups (a new snapshot, a
//! finished game) and the window's input events, which go to [`controls`].

use super::*;

/// Keep the mouse inside the window while fullscreen, so the edge scroll
/// works on a second monitor's border too (retail clips the cursor to its
/// window). Not every platform can: the request is best effort.
pub(super) fn confine_cursor(window: &Window, confine: bool) {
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
                    && oxide_hour_core::env::var_os("OXIDE_HOUR_DEBUG_LOOK_AT_WATER").is_none();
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
