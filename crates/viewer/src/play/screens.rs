//! Moving between screens: the shell's setup screen, the in-game menus,
//! the score screen and campaign continues, restarting a game and tearing
//! one down ([`App::reset_game_state`]).

use super::*;

impl App {
    /// A click closes the popup message, ending its pause.
    pub(super) fn close_popup(&mut self) -> bool {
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
    pub(super) fn campaign_continue(&self) -> Option<crate::campaign::Continue> {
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
    pub(super) fn continue_label(&self) -> Option<String> {
        let label = self.campaign_continue()?.label()?;
        Some(match &self.text {
            Some(t) => String::from_utf16_lossy(&t.fetch(label).0),
            None => String::from_utf8_lossy(label).into_owned(),
        })
    }

    /// `ButtonContinue`: `startNextCampaignGame` with the next mission, or
    /// the same one again after a defeat. The logic thread starts it once
    /// this game has gone.
    pub(super) fn continue_campaign(&mut self) {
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

    pub(super) fn fail(&mut self, error: io::Error, event_loop: &ActiveEventLoop) {
        self.error = Some(error);
        lock(&self.shared.control).quit = true;
        event_loop.exit();
    }

    /// The left button goes down (`pressed`) or up over the open menus.
    pub(super) fn menus_button(&mut self, pressed: bool, event_loop: &ActiveEventLoop) {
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
    pub(super) fn setup_button(&mut self, pressed: bool, event_loop: &ActiveEventLoop) {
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
    pub(super) fn track_buttons(&mut self) {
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

    pub(super) fn toggle_pause(&mut self) {
        let mut control = lock(&self.shared.control);
        control.paused = !control.paused;
    }

    /// In a game the menus can come up over: playing, not yet decided
    /// (`ToggleQuitMenu` refuses while the game is ending).
    pub(super) fn in_game(&self) -> bool {
        self.camera.is_some() && self.ended.is_none() && !self.exited
    }

    /// What the menus asked for.
    pub(super) fn menu_event(
        &mut self,
        event: Option<crate::menus::Event>,
        event_loop: &ActiveEventLoop,
    ) {
        if self.handle_menu_event(event) {
            event_loop.exit();
        }
    }

    /// [`Self::menu_event`]; true when the program is to end.
    pub(super) fn handle_menu_event(&mut self, event: Option<crate::menus::Event>) -> bool {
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

    /// `restartMissionMenu`: the game ends without its score screen and
    /// the same one loads again behind the shell's loading message.
    pub(super) fn restart_game(&mut self) {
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

    /// The score screen is up: the game is decided and its grace run.
    pub(super) fn score_shown(&self) -> bool {
        (self.ended.is_some() || self.exited)
            && lock(&self.shared.status).grace_done
            && self
                .latest
                .as_ref()
                .is_some_and(|l| l.score_screen.is_some())
    }

    /// The score screen's `ButtonOk`: back to the shell's main menu
    /// (`TheShell->showShell`) for the next game, or out without a shell.
    pub(super) fn leave_score_screen(&mut self, event_loop: &ActiveEventLoop) {
        if !self.back_to_shell() {
            lock(&self.shared.control).quit = true;
            event_loop.exit();
        }
    }

    /// The finished game ends and the shell's main menu is back; false
    /// without a shell.
    pub(super) fn back_to_shell(&mut self) -> bool {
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
    pub(super) fn reset_game_state(&mut self) {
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

    pub(super) fn setup_action(
        &mut self,
        action: Option<crate::setup::Action>,
        event_loop: &ActiveEventLoop,
    ) {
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
}
