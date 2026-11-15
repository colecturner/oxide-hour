//! The in-game player list (`Diplomacy.wnd`), which the control bar's
//! `PopupCommunicator` button toggles (`ToggleDiplomacy`).
//!
//! `ShowDiplomacy` shows `InGameParent` in a multiplayer game (a skirmish
//! or a replay of one) and `SoloParent`, the briefing list, otherwise; the
//! radio buttons and the buddy windows are for GameSpy alone and stay
//! hidden. `PopulateInGameDiplomacyPopup` fills a row per occupied slot.

use crate::hud::HudFrame;
use crate::wnd::Layout;

/// `MAX_SLOTS`.
pub const MAX_SLOTS: usize = 8;

/// One occupied slot's row, as `PopulateInGameDiplomacyPopup` fills it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// `GameSlot::getName`.
    pub name: String,
    /// `getApparentPlayerTemplateDisplayName`.
    pub side: String,
    /// `TheGameText->fetch("Team:%d")`, or `Team:AI` for a computer
    /// without a team.
    pub team: String,
    /// The slot's multiplayer colour, for the name, side and team.
    pub colour: [u8; 4],
    /// `GUI:PlayerAlive`, `GUI:PlayerDead` or `GUI:PlayerObserver`.
    pub status: String,
    pub status_colour: [u8; 4],
}

/// `aliveColor`, `deadColor` and `observerInGameColor`.
pub const ALIVE: [u8; 4] = [0, 255, 0, 255];
pub const DEAD: [u8; 4] = [255, 0, 0, 255];
pub const OBSERVER: [u8; 4] = [255, 255, 255, 255];

/// The window's state between clicks.
#[derive(Debug, Default)]
pub struct Ui {
    pub open: bool,
    /// The shown window's rectangle and its `ButtonHide`, from the last
    /// draw.
    window: Option<[f32; 4]>,
    hide: Option<[f32; 4]>,
}

/// What a click on the open window did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// `ButtonHide`: `HideDiplomacy`.
    Hide,
    /// Anywhere else on the window, which eats the click.
    Window,
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

impl Ui {
    /// `ToggleDiplomacy`.
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.window = None;
            self.hide = None;
        }
    }

    pub fn hide(&mut self) {
        self.open = false;
        self.window = None;
        self.hide = None;
    }

    pub fn hit(&self, p: [f32; 2]) -> Option<Hit> {
        if !self.open {
            return None;
        }
        if self.hide.is_some_and(|r| inside(r, p)) {
            return Some(Hit::Hide);
        }
        self.window.filter(|&r| inside(r, p)).map(|_| Hit::Window)
    }

    /// Draws the open window: `ShowDiplomacy`'s parents, then the rows.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        frame: &mut HudFrame,
        layout: &Layout,
        rows: &[Row],
        multiplayer: bool,
        width: f32,
        height: f32,
        cursor: [f32; 2],
    ) {
        if !self.open {
            return;
        }
        let mut w = layout.clone();
        for name in ["RadioButtonInGame", "RadioButtonBuddies", "BuddiesParent"] {
            if let Some(s) = w.state_of(name) {
                s.hidden = Some(true);
            }
        }
        if let Some(s) = w.state_of("InGameParent") {
            s.hidden = Some(!multiplayer);
        }
        if let Some(s) = w.state_of("SoloParent") {
            s.hidden = Some(multiplayer);
        }
        for i in 0..MAX_SLOTS {
            let row = rows.get(i);
            // No mute buttons: a replay's and a skirmish's other players
            // are computers or gone (`isPlayerConnected`).
            for name in [format!("ButtonMute{i}"), format!("ButtonUnMute{i}")] {
                if let Some(s) = w.state_of(&name) {
                    s.hidden = Some(true);
                }
            }
            let cells = [
                ("StaticTextPlayer", row.map(|r| (r.name.clone(), r.colour))),
                ("StaticTextSide", row.map(|r| (r.side.clone(), r.colour))),
                ("StaticTextTeam", row.map(|r| (r.team.clone(), r.colour))),
                (
                    "StaticTextStatus",
                    row.map(|r| (r.status.clone(), r.status_colour)),
                ),
            ];
            for (prefix, cell) in cells {
                let Some(s) = w.state_of(&format!("{prefix}{i}")) else {
                    continue;
                };
                match cell {
                    Some((text, colour)) => {
                        s.hidden = Some(false);
                        s.text = Some(text);
                        s.text_color = Some(colour);
                    }
                    None => s.hidden = Some(true),
                }
            }
        }
        self.window = w.find("Parent").map(|i| w.rect(i, width, height));
        self.hide = w.find("ButtonHide").map(|i| w.rect(i, width, height));
        w.draw(frame, width, height, cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_only_while_open() {
        let mut ui = Ui::default();
        assert_eq!(ui.hit([10.0, 10.0]), None);
        ui.toggle();
        ui.window = Some([0.0, 0.0, 100.0, 100.0]);
        ui.hide = Some([80.0, 80.0, 10.0, 10.0]);
        assert_eq!(ui.hit([85.0, 85.0]), Some(Hit::Hide));
        assert_eq!(ui.hit([10.0, 10.0]), Some(Hit::Window));
        assert_eq!(ui.hit([110.0, 10.0]), None);
        ui.toggle();
        assert_eq!(ui.hit([10.0, 10.0]), None);
    }
}
