//! One redraw ([`App::redraw`]): the setup screen when no game runs,
//! otherwise the latest [`Snapshot`]'s world through the renderer
//! (terrain, models, decals, particles, shroud) with the HUD frame on top.

use super::*;

impl App {
    pub(super) fn update_title(&mut self) {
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

    /// A redraw, timed for the scripted game's report.
    pub(super) fn redraw(&mut self) -> io::Result<()> {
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
    pub(super) fn blend_models(&mut self, now: Instant) {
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
    pub(super) fn draw_setup(&mut self) -> io::Result<()> {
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
        // `OXIDE_HOUR_DEBUG_MENUS`: the main menu's options, then its quit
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

    pub(super) fn draw_frame(&mut self) -> io::Result<()> {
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
}
