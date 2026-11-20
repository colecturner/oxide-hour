//! Scripted runs for headless checks: `--shell-script` clicks through the
//! shell, `--game-script` plays steps in a game, and the autotest drives a
//! skirmish to check that a dozer builds and units move. Each pass of the
//! event loop advances them by one step; they never touch the desktop.

use super::*;

/// A shell script's click's up, this many passes after its down, as
/// `tools/retail_shell_screenshots.sh` gives retail's.
pub(super) const CLICK_UP_PASSES: u32 = 4;
/// The pass after a scripted start's click's up (the start begins there)
/// whose redraw first shows the load screen: the up's pass and one more
/// go on in the shell, and the next draws black (retail's `retail-p306`
/// shell, `p307` black, `p308` the load screen for a click at 300, its
/// up at 304).
pub(super) const LOAD_FIRST_UPDATE: u32 = 4;

/// [`App::script_load_pass`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScriptLoad {
    Shell,
    Black,
    Update,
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
pub(super) fn script_step(words: &[&str], bad: &dyn Fn() -> String) -> Result<ShellStep, String> {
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
pub(super) fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    path.with_file_name(format!("{stem}-{suffix}.png"))
}

#[derive(Debug, Clone)]
pub(super) enum Phase {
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

pub(super) struct Autotest {
    pub(super) frames: u32,
    pub(super) phase: Phase,
    pub(super) computer_start: Option<Vec<(ObjectId, Vec3)>>,
    pub(super) moved: String,
    pub(super) money_start: Option<u32>,
    pub(super) built: String,
    pub(super) result: Option<Result<String, String>>,
}

impl App {
    /// The scripts' client actions, a client update at a time: the fade,
    /// the update's actions, then the subtitle (`ScriptEngine::update`,
    /// then the client's update); then the scripted camera's last pose.
    pub(super) fn script_frames(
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

    /// A script drives the mouse, not the person.
    pub(super) fn scripted(&self) -> bool {
        self.autotest.is_some()
            || self.game.is_some()
            || !self.shell_script.is_empty()
            || !self.game_script.is_empty()
    }

    /// `--shell-script`'s steps due at this shell redraw: the cursor
    /// moved, a left click (as the window's own goes to the menus or the
    /// shell), a picture saved by the redraw, the end.
    ///
    /// In a game the steps wait for its score screen (a replay's ends on
    /// it), the passes counting its redraws.
    pub(super) fn shell_script_step(&mut self, event_loop: &ActiveEventLoop) {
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
    pub(super) fn script_load_pass(&self) -> Option<ScriptLoad> {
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
    pub(super) fn score_click(&mut self, event_loop: &ActiveEventLoop) {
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
    pub(super) fn game_script_step(&mut self, event_loop: &ActiveEventLoop) {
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

    /// `IRON_DUNES_DEBUG_MENUS`: a step of the scripted walk through the
    /// game's menus, at most one a redraw, each saved. The first game
    /// opens the quit menu, sets the music volume in the options and
    /// accepts it, then exits to the score screen; the second restarts.
    pub(super) fn menu_script_step(&mut self) {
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

    /// `--generals-shot`: from frame 45 the window opens and the first rank
    /// 1 science that can be bought is clicked, as a person would; at the
    /// frame the picture is taken.
    pub(super) fn generals_shot_step(&mut self) {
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

    /// Moves the mouse to `px` and clicks there, as a person would.
    pub(super) fn click_at(&mut self, px: [f32; 2]) {
        self.cursor = px;
        self.mouse_moved();
        self.left_down();
        self.left_up();
    }

    /// The scripted check: click the dozer and move it; then build the
    /// power structure with it, queue a unit at the command centre, and
    /// check both are made and the money went down.
    pub(super) fn autotest_step(&mut self) {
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
}
