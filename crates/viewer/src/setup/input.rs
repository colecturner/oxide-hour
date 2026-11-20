// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The shell's input: mouse, wheel and keys routed to the screen up, the
//! push button and combo box handlers (`select`), and the scripted walk's
//! hooks.

use super::*;

impl Setup {
    /// The scripted walk's screenshot suffix for the screen up.
    pub fn shot_name(&self) -> &'static str {
        match self.screen {
            Screen::Main { .. } => "setup",
            Screen::Difficulty => "setup-difficulty",
            Screen::Challenge if self.general.is_some() => "setup-general",
            Screen::Challenge => "setup-challenge",
            Screen::Options => "setup-options",
            Screen::MapSelect => "setup-maps",
            Screen::Lan(_) => "setup-lan",
            Screen::LoadReplay => "setup-loadreplay",
            Screen::Load => "setup-load",
            Screen::Replay => "setup-replay",
            Screen::Credits => "setup-credits",
        }
    }

    /// A click on the middle of the named window of the screen up.
    pub(super) fn press(&mut self, name: &str) -> Option<Action> {
        let (w, h) = (800.0, 600.0);
        self.sync();
        let layout = self.layout()?;
        let i = layout.find(name)?;
        if !layout.visible(i) {
            return None;
        }
        let [x, y, rw, rh] = layout.rect(i, w, h);
        self.click([x + rw / 2.0, y + rh / 2.0], w, h)
    }

    /// The game as it stands: `TheSkirmishGameInfo` with its map, seed,
    /// cash and restriction.
    pub fn choice(&self) -> Option<Choice> {
        let map = self.maps.get(self.map)?;
        let game_info = GameInfo {
            slots: self.slots.clone(),
            map: map.file.as_bytes().to_vec(),
            seed: self.seed as i32,
            superweapon_restriction: u16::from(self.superweapons_limited),
            starting_cash: self.cash.get(self.cash_choice).copied().unwrap_or(10000),
            ..GameInfo::default()
        };
        // `reallyDoStart`: above the limit is unlimited, never under 15.
        let fps = match self.game_speed {
            s if s > GREATER_NO_FPS_LIMIT => 1000,
            s => s.max(15),
        };
        Some(Choice {
            game: SkirmishGame {
                game_info,
                local_slot: 0,
            },
            fps: fps as u32,
            campaign: None,
            lan: None,
        })
    }

    /// The textures the shell's images have loaded since the last call.
    pub fn take_hud_textures(&mut self) -> Vec<(u32, HudTexture)> {
        self.images
            .as_mut()
            .map(|i| std::mem::take(&mut i.new_textures))
            .unwrap_or_default()
    }

    /// The left button goes down at `p`. A push button that clicks as it
    /// comes up (all of the shell's) only goes down, with `GWM_LEFT_DOWN`'s
    /// `GUIClick`; any other gadget takes the click now.
    pub fn mouse_down(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        if self.starting || self.message.is_some() {
            return self.click(p, w, h);
        }
        self.sync();
        let held = self.layout().is_some_and(|l| {
            l.hit(p, w, h)
                .is_some_and(|(i, row)| row.is_none() && l.clicks_on_release(i))
        });
        if !held {
            return self.click(p, w, h);
        }
        self.sounds.push(ShellSound::Play(b"GUIClick".to_vec()));
        let layout = self.layout_mut()?;
        // Clicking off an open combo box's list closes it.
        layout.open = None;
        layout.push_down(p, w, h);
        None
    }

    /// The left button comes up at `p`: the held push button's
    /// `GBM_SELECTED` when the mouse is still on it.
    pub fn mouse_up(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        self.layout_mut()?.push_up(p, w, h)?;
        self.select(p, w, h, false)
    }

    /// The mouse moved to `p`: a held push button the mouse left comes up
    /// without clicking.
    pub fn mouse_moved(&mut self, p: [f32; 2], w: f32, h: f32) {
        if let Some(layout) = self.layout_mut() {
            layout.track(p, w, h);
        }
        self.hover_main(p, w, h);
    }

    /// A left click at `p` on a `w` by `h` window, down and up at once: the
    /// gadget's `GBM_SELECTED`, `GCM_SELECTED` or `GSM_SLIDER_TRACK` as the
    /// menus' system callbacks take them.
    pub fn click(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        // `dontAllowTransitions`: nothing more while the credits push.
        if self.starting || self.credits_pending {
            return None;
        }
        if self.message.take().is_some() {
            self.answer_replay(false);
            return None;
        }
        // The mouse is on the control before its button goes down
        // (`GBM_MOUSE_ENTERING` comes first), even when a script jumps the
        // cursor straight to the click.
        self.hover_general(p, w, h);
        self.hover_main(p, w, h);
        self.sync();
        self.select(p, w, h, true)
    }

    /// The gadget under `p` is selected; `sound` plays the click a push
    /// button or a combo box makes going down.
    pub(super) fn select(&mut self, p: [f32; 2], w: f32, h: f32, sound: bool) -> Option<Action> {
        if self.starting || self.message.is_some() {
            return None;
        }
        // A push button clicks as it goes down, a combo box as it opens or
        // closes; a row of its list is silent (no `audioFeedback`).
        let click = self.layout().and_then(|l| {
            let (i, row) = l.hit(p, w, h)?;
            let kind = l.windows[i].kind.as_str();
            (kind == "PUSHBUTTON" || (kind == "COMBOBOX" && row.is_none())).then_some(())
        });
        if sound && click.is_some() {
            self.sounds.push(ShellSound::Play(b"GUIClick".to_vec()));
        }
        if self.screen == Screen::Replay {
            let m = self.replay_menu.as_mut()?;
            let (i, row) = m.layout.hit(p, w, h)?;
            let name = m.layout.windows[i].name.clone();
            let request = m.click(&name, row);
            let ask =
                self.replay_menu
                    .as_ref()
                    .and_then(|m| m.confirm)
                    .map(|c| Action::AskReplay {
                        delete: c == crate::replay_menu::Confirm::Delete,
                    });
            let action = self.replay_request(request).or(ask);
            self.sync();
            return action;
        }
        if self.screen == Screen::Load {
            let m = self.save_menu.as_mut()?;
            let (i, row) = m.layout.hit(p, w, h)?;
            let name = m.layout.windows[i].name.clone();
            let request = m.click(&name, row);
            let action = self.save_request(request);
            self.sync();
            return action;
        }
        let layout = self.layout_mut()?;
        let hit = layout.hit(p, w, h);
        let open = layout.open.take();
        let (i, row) = hit?;
        let name = layout.windows[i].name.clone();
        let kind = layout.windows[i].kind.clone();
        // A combo box opens and closes its list; a row of it chooses.
        if kind == "COMBOBOX" {
            match (open, row) {
                (Some(o), Some(item)) if o == i => {
                    let value = layout.state[i].item_data.get(item).copied();
                    self.combo_selected(&name, item, value);
                }
                (Some(o), _) if o == i => {}
                _ => {
                    let layout = self.layout_mut()?;
                    let selected = layout.state[i].selected.unwrap_or(0);
                    let shown = layout.windows[i].max_display;
                    layout.state[i].scroll = selected.saturating_sub(shown.saturating_sub(1));
                    layout.open = Some(i);
                }
            }
            self.sync();
            return None;
        }
        if kind == "HORZSLIDER" {
            let value = layout.slider_value_at(i, p[0], w, h);
            if name == "SliderGameSpeed" {
                self.game_speed = value;
            }
            self.sync();
            return None;
        }
        let action = match (self.screen, name.as_str()) {
            (Screen::Main { .. }, "ButtonSinglePlayer") => {
                self.screen = Screen::Main { single: true };
                None
            }
            (Screen::Main { .. }, "ButtonMultiplayer") => {
                self.screen = Screen::Lan(lan_shell::LanScreen::Multi);
                None
            }
            (Screen::Main { .. }, "ButtonSingleBack") => {
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Main { .. }, "ButtonSkirmish") => {
                self.open_options();
                None
            }
            (Screen::Main { .. }, "ButtonUSA") => {
                self.select_campaign(b"USA", "WinFactionUSMedium");
                None
            }
            (Screen::Main { .. }, "ButtonGLA") => {
                self.select_campaign(b"GLA", "WinFactionGLAMedium");
                None
            }
            (Screen::Main { .. }, "ButtonChina") => {
                self.select_campaign(b"China", "WinFactionChinaMedium");
                None
            }
            (Screen::Main { .. }, "ButtonChallenge") => {
                self.select_campaign(b"", "WinFactionTrainingMedium");
                None
            }
            (Screen::Difficulty, "ButtonEasy") => self.campaign_difficulty(0),
            (Screen::Difficulty, "ButtonMedium") => self.campaign_difficulty(1),
            (Screen::Difficulty, "ButtonHard") => self.campaign_difficulty(2),
            (Screen::Difficulty, "ButtonDiffBack") => {
                self.campaign.clear();
                self.screen = Screen::Main { single: true };
                None
            }
            (Screen::Challenge, general) if general.starts_with("GeneralPosition") => {
                // `GBM_SELECTED`: the general is chosen (the last one's
                // button unchecked) and the play button shows.
                if let Ok(i) = general["GeneralPosition".len()..].parse::<usize>() {
                    if i < NUM_GENERALS {
                        self.general = Some(i);
                        // The selection's audio: the general's preview.
                        if let Some(g) = self.generals.get(i) {
                            self.sounds
                                .push(ShellSound::Preview(g.preview_sound.clone()));
                        }
                    }
                }
                None
            }
            (Screen::Challenge, "ButtonPlay") => self.play_challenge(),
            (Screen::Challenge, "ButtonBack") => {
                // `TheShell->pop()`: the main menu comes back as it opens.
                self.general = None;
                self.campaign.clear();
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Main { .. }, "ButtonLoadReplay") => {
                self.screen = Screen::LoadReplay;
                None
            }
            (Screen::Main { .. }, "ButtonCredits") => {
                // `TheShell->push`: `MainMenuShutdown` reverses the
                // drop-down, and the push completes once that is done.
                if !self.credits_pending {
                    self.credits_pending = true;
                    self.transitions.reverse("MainMenuDefaultMenu");
                }
                None
            }
            (Screen::LoadReplay, "ButtonLoadReplayBack") => {
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::LoadReplay, "ButtonLoadGame") => {
                self.open_load();
                None
            }
            (Screen::LoadReplay, "ButtonReplay") => {
                self.open_replays();
                None
            }
            (Screen::Main { .. }, "ButtonExit") => Some(Action::Quit),
            (Screen::Main { .. }, "ButtonOptions") => Some(Action::Options),
            (Screen::Options, "ButtonBack") => {
                self.write_skirmish_preferences();
                self.screen = Screen::Main { single: false };
                None
            }
            (Screen::Options, "ButtonSelectMap") => {
                self.map_before = self.map;
                self.screen = Screen::MapSelect;
                self.open_map_list();
                None
            }
            (Screen::Options, "ButtonStart") => {
                self.write_skirmish_preferences();
                self.start()
            }
            (Screen::Options, "CheckboxLimitSuperweapons") => {
                self.superweapons_limited = !self.superweapons_limited;
                None
            }
            (Screen::Options, spot) if spot.starts_with("ButtonMapStartPosition") => {
                if let Ok(position) = spot["ButtonMapStartPosition".len()..].parse::<i32>() {
                    self.start_spot_clicked(position, false);
                }
                None
            }
            (Screen::MapSelect, "ListboxMap") => {
                self.map_row_selected(row);
                None
            }
            (Screen::MapSelect, "RadioButtonSystemMaps") => {
                self.show_map_dir(false);
                None
            }
            (Screen::MapSelect, "RadioButtonUserMaps") => {
                self.show_map_dir(true);
                None
            }
            (Screen::MapSelect, "ButtonOK") => {
                self.accept_map();
                None
            }
            (Screen::MapSelect, "ButtonBack") => {
                self.map = self.map_before;
                self.screen = Screen::Options;
                None
            }
            (Screen::Lan(s), name) => self.lan_click(s, name, row),
            _ => None,
        };
        self.sync();
        action
    }

    /// A right click: `GBM_SELECTED_RIGHT` takes a start spot back.
    pub fn right_click(&mut self, p: [f32; 2], w: f32, h: f32) {
        let lan = self.screen == Screen::Lan(lan_shell::LanScreen::GameOptions);
        if self.starting || !(self.screen == Screen::Options || lan) {
            return;
        }
        self.sync();
        let Some(layout) = self.layout_mut() else {
            return;
        };
        layout.open = None;
        let Some((i, _)) = layout.hit(p, w, h) else {
            return;
        };
        let name = layout.windows[i].name.clone();
        if let Some(position) = name
            .strip_prefix("ButtonMapStartPosition")
            .and_then(|n| n.parse::<i32>().ok())
        {
            if lan {
                self.lan_start_spot(position, true);
            } else {
                self.start_spot_clicked(position, true);
            }
        }
        self.sync();
    }

    /// Enter: the screen's default button.
    pub fn enter(&mut self) -> Option<Action> {
        if self.message.take().is_some() {
            self.answer_replay(true);
            return None;
        }
        match self.screen {
            Screen::Main { .. } => {
                self.open_options();
                None
            }
            Screen::Difficulty => None,
            Screen::Options => self.start(),
            Screen::MapSelect => {
                self.accept_map();
                None
            }
            Screen::Challenge => self.play_challenge(),
            Screen::Lan(s) => self.lan_enter(s),
            Screen::LoadReplay | Screen::Credits | Screen::Replay => None,
            Screen::Load => {
                let request = self.save_menu.as_mut()?.key_enter();
                self.save_request(request)
            }
        }
    }

    /// Escape: the screen's back button, quitting from the main menu.
    pub fn escape(&mut self) -> Option<Action> {
        if self.message.take().is_some() {
            self.answer_replay(false);
            return None;
        }
        if let Some(layout) = self.layout_mut() {
            if layout.open.take().is_some() {
                return None;
            }
        }
        match self.screen {
            Screen::Main { single: true } | Screen::Options => {
                self.screen = Screen::Main { single: false };
            }
            Screen::Difficulty => {
                self.campaign.clear();
                self.screen = Screen::Main { single: true };
            }
            Screen::Challenge => {
                self.general = None;
                self.campaign.clear();
                self.screen = Screen::Main { single: false };
            }
            Screen::MapSelect => {
                self.map = self.map_before;
                self.screen = Screen::Options;
            }
            Screen::Main { single: false } => return Some(Action::Quit),
            Screen::Lan(s) => self.lan_escape(s),
            Screen::LoadReplay => self.screen = Screen::Main { single: false },
            Screen::Replay => {
                let request = self.replay_menu.as_mut().and_then(|m| m.escape());
                let action = self.replay_request(request);
                self.sync();
                return action;
            }
            Screen::Load => {
                let request = self.save_menu.as_mut().and_then(|m| m.escape());
                let action = self.save_request(request);
                self.sync();
                return action;
            }
            // `CreditsMenuInput`'s `KEY_ESC`: `TheShell->pop()`.
            Screen::Credits => self.close_credits(),
        }
        self.sync();
        None
    }

    /// The arrow keys move the map list's selection.
    pub fn step(&mut self, d: i32, h: f32) {
        let rows = self.map_rows();
        if self.in_map_select() && !rows.is_empty() {
            let at = rows.iter().position(|&k| k == self.map).unwrap_or(0) as i32;
            self.map = rows[(at + d).clamp(0, rows.len() as i32 - 1) as usize];
            self.scroll_to_map(h);
        }
    }
}
