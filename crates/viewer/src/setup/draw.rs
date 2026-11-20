// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Drawing the shell: the screen up, its transitions, the map preview and
//! the drop-downs, onto the HUD frame.

use super::*;

impl Setup {
    pub fn draw(&mut self, frame: &mut HudFrame, w: f32, h: f32, cursor: [f32; 2]) {
        if !self.starting && self.message.is_none() {
            self.hover_general(cursor, w, h);
        }
        // "Choose your general." some updates after the select opens.
        let since = self.intro_audio.map(|at| at.elapsed().as_secs_f32());
        if self.screen != Screen::Challenge {
            self.intro_audio = None;
        } else if since.is_some_and(|s| s * SHELL_UPDATES_PER_SECOND >= INTRO_AUDIO_UPDATES) {
            self.intro_audio = None;
            self.sounds
                .push(ShellSound::Play(b"Taunts_GCAnnouncer01".to_vec()));
        }
        self.sync();
        frame.rect(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 1.0]);
        if self
            .title_until
            .is_some_and(|until| std::time::Instant::now() >= until)
        {
            self.title_until = None;
            if let Some((layout, _)) = &mut self.load_screen {
                layout.hide("ProgressLoad", false);
            }
        }
        if let Some((layout, movie)) = self.load_screen.as_ref().filter(|_| self.starting) {
            layout.draw(frame, w, h, [-1.0, -1.0]);
            // The movie's place: Bink is not played.
            if !movie.is_empty() {
                let scale = 1.5 * h / 800.0;
                let line = format!("MOVIE {movie} SKIPPED");
                let tw = HudFrame::text_width(&line, scale);
                frame.text((w - tw) / 2.0, h * 0.06, scale, &line, [1.0, 1.0, 1.0, 0.8]);
            }
            return;
        }
        // `MainMenuUpdate`: the shutdown completes once the transitions
        // are done, and the shell pushes the credits.
        if self.credits_pending && self.transitions.is_finished() {
            self.credits_pending = false;
            self.open_credits();
            self.sync();
        }
        // `CreditsMenuUpdate`: the credits move a shell update at a time
        // over black (`showShellMap(FALSE)`), and pop back when done.
        if self.screen == Screen::Credits {
            let steps = self.step_transitions();
            if let Some(layout) = &self.credits_layout {
                layout.draw(frame, w, h, [-1.0, -1.0]);
            }
            if let Some(roll) = &mut self.credits {
                for _ in 0..steps {
                    roll.update(w as i32, h as i32);
                }
                roll.draw(frame, w, h);
            }
            if self.credits.as_ref().is_none_or(|r| r.is_finished()) {
                self.close_credits();
                self.sync();
            }
            return;
        }
        // The shell map stands behind every menu; its stand-in is the main
        // menu's backdrop.
        if !matches!(
            self.screen,
            Screen::Main { .. } | Screen::Difficulty | Screen::LoadReplay
        ) {
            if let Some(main) = &self.main {
                if let Some(parent) = main.find("MainMenuParent") {
                    let mut only = main.clone();
                    for (k, s) in only.state.iter_mut().enumerate() {
                        s.hidden = Some(k != parent);
                    }
                    only.draw(frame, w, h, [-1.0, -1.0]);
                }
            }
        }
        // The map list comes up over the options screen, which hides what
        // it would cover (`showSkirmishGameOptionsUnderlyingGUIElements`).
        let under = match self.screen {
            Screen::MapSelect => self.options.as_ref(),
            Screen::Lan(lan_shell::LanScreen::MapSelect) => {
                self.lan_layout(lan_shell::LanScreen::GameOptions)
            }
            _ => None,
        };
        if let Some(options) = under {
            let mut under = options.clone();
            under.open = None;
            for name in UNDER_MAP_SELECT {
                under.hide(name, true);
            }
            for slot in 0..MAX_SLOTS {
                for kind in ["Team", "Color", "PlayerTemplate"] {
                    under.hide(&format!("ComboBox{kind}{slot}"), true);
                }
            }
            for name in ["ButtonReset", "ButtonBack"] {
                if let Some(s) = under.state_of(name) {
                    s.disabled = true;
                }
            }
            under.draw(frame, w, h, [-1.0, -1.0]);
        }
        let busy = self.starting || self.message.is_some();
        let cursor = if busy { [-1.0, -1.0] } else { cursor };
        self.step_transitions();
        let main_up = self.drop_down().is_some();
        match self.layout() {
            Some(layout) if main_up => {
                // The transitions own their windows' hiding while they run,
                // and draw over the menu.
                let mut shown = layout.clone();
                self.transitions.apply_hides("MainMenu.wnd", &mut shown);
                shown.draw(frame, w, h, cursor);
                self.transitions.draw("MainMenu.wnd", &shown, frame, w, h);
            }
            Some(layout) => layout.draw(frame, w, h, cursor),
            None => {
                // No shell layouts: the game's files were not found or
                // not read. Say why and what to do.
                let lines = crate::install_discovery::missing_game_lines();
                for (k, line) in lines.iter().enumerate() {
                    let (scale, colour) = if k == 0 {
                        (2.0, [1.0, 0.3, 0.3, 1.0])
                    } else {
                        (1.5, [1.0, 1.0, 1.0, 1.0])
                    };
                    frame.text(40.0, 40.0 + 24.0 * k as f32, scale, line, colour);
                }
            }
        }
        let banner = if self.starting {
            Some(
                lan_shell::catch_up_text()
                    .unwrap_or_else(|| self.fetch_or("GUI:LoadingMapPleaseWait", "Loading...")),
            )
        } else {
            self.message.clone()
        };
        if let Some(text) = banner {
            let scale = 2.0 * h / 800.0;
            let lines: Vec<&str> = text.lines().collect();
            let tall = 60.0 * scale + 12.0 * scale * lines.len().saturating_sub(1) as f32;
            frame.rect(0.0, (h - tall) / 2.0, w, tall, [0.0, 0.0, 0.0, 0.8]);
            for (k, line) in lines.iter().enumerate() {
                let tw = HudFrame::text_width(line, scale);
                let y = (h - tall) / 2.0 + 26.0 * scale + 12.0 * scale * k as f32;
                frame.text((w - tw) / 2.0, y, scale, line, [1.0, 1.0, 1.0, 1.0]);
            }
        }
    }
}
