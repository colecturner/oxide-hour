// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The main menu and the pages it opens: `MainMenuInit`'s hidden and
//! greyed entries, the hover highlight, the load, replay and credits pages and
//! the options, and the way back to the main menu.

use super::*;

impl Setup {
    /// `MainMenuInit`'s hiding and the greyed entries.
    pub(super) fn init_main(&mut self) {
        let Some(main) = &mut self.main else { return };
        for name in MAIN_HIDDEN {
            main.hide(name, true);
        }
        for name in MAIN_UNAVAILABLE {
            if let Some(s) = main.state_of(name) {
                s.disabled = true;
            }
        }
    }

    /// Back to the main menu after a game (`TheShell->showShell`).
    pub fn back_to_menu(&mut self) {
        self.starting = false;
        self.message = None;
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = None;
        self.title_until = None;
        self.screen = Screen::Main { single: false };
        self.campaign.clear();
        self.general = None;
        self.hovered = None;
        self.bio = None;
        for layout in [
            &mut self.main,
            &mut self.options,
            &mut self.map_select,
            &mut self.challenge,
        ]
        .into_iter()
        .flatten()
        {
            layout.open = None;
        }
    }

    /// `buttonLoad`: `SaveLoad.wnd` (`SaveLoadMenuFullScreenInit`) lists
    /// the saves to load.
    pub(super) fn open_load(&mut self) {
        let (Some(layout), Some(dir)) = (&self.save_load, crate::save_menu::save_directory())
        else {
            return;
        };
        let text = self.text.clone();
        let label = move |l: &[u8]| match &text {
            Some(t) => t.fetch_shown(l),
            None => String::from_utf8_lossy(l).into_owned(),
        };
        self.save_menu = Some(crate::save_menu::SaveLoadMenu::open_load_only(
            layout.clone(),
            dir,
            label,
        ));
        self.screen = Screen::Load;
    }

    /// `buttonReplay`: `ReplayMenu.wnd` (`ReplayMenuInit`) lists the
    /// replays in the user's `Replays` directory.
    pub(super) fn open_replays(&mut self) {
        let (Some(layout), Some(dir)) = (
            &self.replay_layout,
            oxide_hour_tools::lan_replay::default_replay_dir(),
        ) else {
            return;
        };
        let last = self.fetch_or("GUI:LastReplay", "Last Replay");
        // `TheMapCache->findMap`: the map's label by its lower-cased path.
        let maps: Vec<(String, String)> = self
            .maps
            .iter()
            .map(|m| (m.file.to_ascii_lowercase(), m.label.clone()))
            .collect();
        let label = move |map: &[u8]| {
            let wanted = String::from_utf8_lossy(map).to_ascii_lowercase();
            maps.iter()
                .find(|(f, _)| *f == wanted)
                .map(|(_, l)| l.clone())
        };
        let desktop = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Desktop"));
        let mut layout = layout.clone();
        // `ReplayMenuInit` hides `GadgetParent` for `ReplayMenuFade` to
        // show; without the fade it is up at once.
        layout.hide("GadgetParent", false);
        self.replay_menu = Some(crate::replay_menu::ReplayMenu::open(
            layout, dir, last, label, desktop,
        ));
        self.screen = Screen::Replay;
    }

    /// The replay list's request: back to the main menu, or a playback.
    pub(super) fn replay_request(
        &mut self,
        request: Option<crate::replay_menu::Request>,
    ) -> Option<Action> {
        use crate::replay_menu::Request;
        match request? {
            Request::Close => {
                self.replay_menu = None;
                self.screen = Screen::Main { single: false };
                None
            }
            Request::Play(file) => {
                self.starting = true;
                // `GameLogic::getLoadScreen`: `GAME_REPLAY` loads behind
                // `ShellGameLoadScreen`.
                self.shell_game_load_screen();
                Some(Action::Replay(file))
            }
        }
    }

    /// The replay list's delete or copy question, in the message banner
    /// when `MessageBox.wnd` is missing: Enter answers yes, a click or
    /// Escape no.
    pub fn replay_question(&mut self) {
        let Some(confirm) = self.replay_menu.as_ref().and_then(|m| m.confirm) else {
            return;
        };
        let (title, body) = match confirm {
            crate::replay_menu::Confirm::Delete => ("GUI:DeleteFile", "GUI:AreYouSureDelete"),
            crate::replay_menu::Confirm::Copy => ("GUI:CopyReplay", "GUI:AreYouSureCopy"),
        };
        self.message = Some(format!("{}\n{}", self.fetch(title), self.fetch(body)));
    }

    /// A dismissed banner or message box answers the replay list's
    /// question.
    pub fn answer_replay(&mut self, yes: bool) {
        if let Some(m) = &mut self.replay_menu {
            m.answer(yes);
        }
    }

    /// The load list's request: its back button pops back to the main
    /// menu, a load starts the saved game.
    pub(super) fn save_request(
        &mut self,
        request: Option<crate::save_menu::Request>,
    ) -> Option<Action> {
        use crate::save_menu::Request;
        match request? {
            Request::Close => {
                self.save_menu = None;
                self.screen = Screen::Main { single: false };
                None
            }
            Request::Load(file) => Some(Action::Load(file)),
            Request::Save { .. } => None,
        }
    }

    /// `CreditsMenuInit`: the shell map hidden, the credits from the top
    /// and their music.
    pub(super) fn open_credits(&mut self) {
        let Some((credits, language)) = self.credits_data.clone() else {
            return;
        };
        let text = self.text.clone();
        let fetch = move |l: &[u8]| match &text {
            Some(t) => t.fetch_shown(l),
            None => String::from_utf8_lossy(l).into_owned(),
        };
        self.credits = Some(crate::credits::CreditsRoll::new(credits, language, fetch));
        self.sounds.push(ShellSound::Play(b"Credits".to_vec()));
        self.screen = Screen::Credits;
    }

    /// `CreditsMenuShutdown`: back to the main menu.
    pub(super) fn close_credits(&mut self) {
        self.credits = None;
        self.screen = Screen::Main { single: false };
    }

    /// The options screen comes up: `SkirmishGameOptionsMenuInit` rolls
    /// the seed (`setSeed(GetTickCount())`).
    pub(super) fn open_options(&mut self) {
        self.screen = Screen::Options;
        self.seed = self.fixed_seed.unwrap_or_else(tick_count);
    }

    /// `MainMenuSystem`'s `GBM_MOUSE_ENTERING` and `GBM_MOUSE_LEAVING` on
    /// the single player drop-down: a campaign, challenge or skirmish
    /// button's emblem grows while the mouse is on it (`setGroup` and
    /// `reverse` of `MainMenuFaction<side>`); while the transitions run
    /// (`dontAllowTransitions`) the entering one waits (`showLogo`).
    pub(super) fn hover_main(&mut self, p: [f32; 2], w: f32, h: f32) {
        if self.screen != (Screen::Main { single: true }) {
            self.logo_hover = None;
            self.show_logo = None;
            return;
        }
        let now = self.main.as_ref().and_then(|m| {
            let (i, _) = m.hit(p, w, h)?;
            Some(match m.windows[i].name.as_str() {
                "ButtonChallenge" => "Training",
                "ButtonSkirmish" => "Skirmish",
                "ButtonUSA" => "US",
                "ButtonGLA" => "GLA",
                "ButtonChina" => "China",
                _ => return None,
            })
        });
        if now == self.logo_hover {
            return;
        }
        let busy = !self.transitions.is_finished();
        if let Some(old) = self.logo_hover {
            if busy {
                self.show_logo = None;
            } else {
                self.transitions.reverse(&format!("MainMenuFaction{old}"));
            }
        }
        if let Some(new) = now {
            if busy {
                self.show_logo = Some(new);
            } else {
                self.transitions
                    .set_group(&format!("MainMenuFaction{new}"), false);
            }
        }
        self.logo_hover = now;
    }
}
