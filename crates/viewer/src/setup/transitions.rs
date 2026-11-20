// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `WindowTransitions.ini`'s menu transitions (`TheTransitionHandler`):
//! loading the groups, and choosing and stepping the group for the screen up.

use super::*;

/// `TheTransitionHandler->load`: `WindowTransitions.ini`'s groups, and the
/// button flash's `Gradient`.
pub(super) fn load_transitions(
    fs: &mut Option<FileSystem>,
    images: &mut Option<ImageLoader>,
) -> crate::transitions::Handler {
    let (Some(fs), Some(images)) = (fs.as_mut(), images.as_mut()) else {
        return crate::transitions::Handler::default();
    };
    transitions_from(fs, images)
}

/// `TheTransitionHandler->load` from `fs`.
pub(crate) fn transitions_from(
    fs: &mut FileSystem,
    images: &mut ImageLoader,
) -> crate::transitions::Handler {
    let mut data = GameData::default();
    let mut bytes = Vec::new();
    let name: &[u8] = b"Data\\INI\\WindowTransitions.ini";
    if steam_patch_copy(fs, name, &mut bytes) || matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
        let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
    }
    let mut handler = crate::transitions::Handler::new(&data.window_transitions);
    handler.gradient = images.find(fs, b"Gradient");
    handler
}

impl Setup {
    /// `MainMenuSystem`'s transitions as its drop-downs change: the one
    /// going flashes out (a `reverse` of its back group) and the one
    /// coming flashes in (`setGroup`).
    pub(super) fn sync_transitions(&mut self) {
        let now = self.drop_down();
        let was = std::mem::replace(&mut self.drop_down, now);
        if was == now {
            return;
        }
        // The difficulty drop-down's side (`showSide`).
        let (side, side_long) = match self.faction_window {
            "WinFactionUSMedium" => ("US", "USA"),
            "WinFactionGLAMedium" => ("GLA", "GLA"),
            "WinFactionChinaMedium" => ("China", "China"),
            _ => ("Training", "Training"),
        };
        let returning = was.is_none() && now.is_some() && self.main_shown;
        self.main_shown |= now.is_some();
        let t = &mut self.transitions;
        match (was, now) {
            // `MainMenuInit` once more (a pushed menu popped): the emblems
            // and `WinGrowMarker` hidden, and `MainMenuUpdate`'s
            // `MainMenuDefaultMenuLogoFade`, the logo fading back in with
            // the buttons.
            (None, Some(DropDown::Main)) if returning => {
                t.reset_windows();
                t.set_group("MainMenuDefaultMenuLogoFade", false);
            }
            (Some(DropDown::Main), Some(DropDown::Single)) => {
                t.remove("MainMenuDefaultMenu", false);
                t.reverse("MainMenuDefaultMenuBack");
                t.set_group("MainMenuSinglePlayerMenu", false);
            }
            (Some(DropDown::Main), Some(DropDown::Multi)) => {
                t.remove("MainMenuDefaultMenu", false);
                t.reverse("MainMenuDefaultMenuBack");
                t.set_group("MainMenuMultiPlayerMenu", false);
            }
            (Some(DropDown::Single), Some(DropDown::Main)) => {
                t.remove("MainMenuSinglePlayerMenu", false);
                t.reverse("MainMenuSinglePlayerMenuBack");
                t.set_group("MainMenuDefaultMenu", false);
            }
            (Some(DropDown::Main), Some(DropDown::LoadReplay)) => {
                t.remove("MainMenuDefaultMenu", false);
                t.reverse("MainMenuDefaultMenuBack");
                t.set_group("MainMenuLoadReplayMenu", false);
            }
            (Some(DropDown::LoadReplay), Some(DropDown::Main)) => {
                t.remove("MainMenuLoadReplayMenu", false);
                t.reverse("MainMenuLoadReplayMenuBack");
                t.set_group("MainMenuDefaultMenu", false);
            }
            // `buttonLoad`: the drop-down flashes out as `SaveLoad.wnd`
            // comes up.
            (Some(DropDown::LoadReplay), None) => {
                t.reverse("MainMenuLoadReplayMenuBackTransition");
            }
            (Some(DropDown::Multi), Some(DropDown::Main)) => {
                t.remove("MainMenuMultiPlayerMenu", false);
                t.reverse("MainMenuMultiPlayerMenuReverse");
                t.set_group("MainMenuDefaultMenu", false);
            }
            (Some(DropDown::Single), Some(DropDown::Difficulty)) => {
                // The campaign button's emblem: its grow (`setGroup`, done
                // at once but for the challenge's) and the small one hidden.
                let faction = format!("MainMenuFaction{side}");
                t.set_group(&faction, false);
                if side != "Training" {
                    t.remove(&faction, true);
                }
                t.hide_window("MainMenu.wnd", &format!("WinFaction{side}"), true);
                t.reverse(&format!("MainMenuSinglePlayerMenuBack{side}"));
                t.set_group(&format!("MainMenuDifficultyMenu{side}"), false);
            }
            (Some(DropDown::Difficulty), Some(DropDown::Single)) => {
                // `diffReverseSide`.
                t.reverse(&format!("MainMenuDifficultyMenu{side}Back"));
                t.set_group(
                    &format!("MainMenuSinglePlayer{side_long}MenuFromDiff"),
                    false,
                );
            }
            // The main menu comes up (`MainMenuFade` and `MainMenuDefault
            // Menu` once the mouse moves; `MainMenuFade` is not ported).
            // The first time, `MainMenuInit` fades the display in from
            // black (`reverse("FadeWholeScreen")`), which the menu's
            // group waits behind.
            (_, Some(DropDown::Main)) => {
                if !returning && !self.faded_in {
                    self.faded_in = true;
                    t.reverse("FadeWholeScreen");
                }
                t.set_group("MainMenuDefaultMenu", false)
            }
            _ => {}
        }
    }

    /// `TheTransitionHandler->update` at the window manager's 30 updates a
    /// second, or once a draw for a scripted run, and the sounds started.
    pub(super) fn step_transitions(&mut self) -> usize {
        let steps = if self.transitions_per_draw {
            1
        } else {
            let now = std::time::Instant::now();
            let (at, owed) = self.transition_clock.unwrap_or((now, 0.0));
            let owed = owed + (now - at).as_secs_f32() * SHELL_UPDATES_PER_SECOND;
            let steps = owed.floor().min(4.0);
            self.transition_clock = Some((now, (owed - steps).min(1.0)));
            steps as usize
        };
        // `TextTypeTransition::init` measures its text.
        if let Some(main) = &self.main {
            self.transitions.prime("MainMenu.wnd", main);
        }
        for _ in 0..steps {
            self.transitions.update();
            // `MainMenuUpdate`: an emblem that waited grows once the
            // transitions are done.
            if self.transitions.is_finished() {
                if let Some(side) = self.show_logo.take() {
                    self.transitions
                        .set_group(&format!("MainMenuFaction{side}"), false);
                }
            }
        }
        for sound in self.transitions.take_sounds() {
            self.sounds
                .push(ShellSound::Play(sound.as_bytes().to_vec()));
        }
        steps
    }
}
