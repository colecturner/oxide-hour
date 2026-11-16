// Based on EA's ControlBarObserver.cpp, ControlBar.cpp
// (setControlBarSchemeByPlayer, switchToContext's CB_CONTEXT_OBSERVER_LIST,
// update's observer branch) and InGameUI.cpp (the money display's player).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The observer's control bar: `ControlBar.wnd`'s
//! `ObserverPlayerListWindow` and `ObserverPlayerInfoWindow`.
//!
//! `setControlBarSchemeByPlayer` turns it on for a local player that is
//! not active (an observer, or a player whose defeat `Player::killPlayer`
//! told), in place of the command contexts. `populateObserverList` gives
//! each playing player a button (its template's `EnabledImage`) and a
//! label in its colour; a click on one (`ControlBarObserverSystem`) sets
//! `m_observerLookAtPlayer` and shows the info window, whose counts
//! `populateObserverInfoWindow` refreshes every half second; `ButtonCancel`
//! goes back to the list. The look-at player's money is the one the money
//! display shows (`InGameUI::update`).
//!
//! Retail's look-at player changes nothing else: the observer's map stays
//! revealed (`revealMapForPlayerPermanently`). The community build's
//! player observer (`rts::changeObservedPlayer`, off by default behind
//! `m_enablePlayerObserver`) also views the game as that player; here it
//! is the `--observe-player` option, see [`Ui::observed`].

use iron_dunes_data::player_template::PlayerTemplate;
use iron_dunes_formats::game_info::GameSlot;
use iron_dunes_logic::object::NewObjectContext;
use iron_dunes_logic::object::ObjectList;

use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, ImageRef};
use crate::wnd::Layout;
use iron_dunes_formats::vfs::FileSystem;

/// `MAX_BUTTONS`.
pub const MAX_BUTTONS: usize = 8;

/// `LOGICFRAMES_PER_SECOND / 2`: the info window's refresh.
const INFO_REFRESH: u32 = 15;

/// One `ButtonPlayer<n>` and `StaticTextPlayer<n>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The player's index.
    pub player: usize,
    /// `getPlayerTemplate()->getEnabledImage()`.
    pub image: Option<ImageRef>,
    /// The label: `CONTROLBAR:ObsPlayerLabel` with the name and team in a
    /// multiplayer game, the name alone otherwise.
    pub label: String,
    /// The tooltip, the player's display name.
    pub tooltip: String,
    pub colour: [u8; 4],
}

/// `populateObserverInfoWindow`'s counts of one player.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub player: usize,
    pub units: i32,
    pub buildings: i32,
    pub killed: i32,
    pub lost: i32,
    pub name: String,
    pub colour: [u8; 4],
    /// `getFlagWaterMarkImage`, the `WinFlag` image.
    pub flag: Option<ImageRef>,
    pub money: u32,
}

/// What the observer bar shows this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    pub rows: Vec<Row>,
    /// Each listed player's counts, as last refreshed.
    pub info: Vec<Info>,
}

impl View {
    pub fn info_of(&self, player: usize) -> Option<&Info> {
        self.info.iter().find(|i| i.player == player)
    }
}

/// `ThingTemplate::isKindOfMulti`.
fn kind_of_multi(kind: u128, set: u128, clear: u128) -> bool {
    kind & set == set && kind & clear == 0
}

/// `Player::countObjects`: the player's team members whose template is of
/// every kind in `set` and none in `clear`. A member stays on its team
/// until it is deleted, so a destroyed object still counts.
pub fn count_objects(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    set: u128,
    clear: u128,
) -> i32 {
    let mut n = 0;
    for &i in &list.registered {
        let o = &list.objects[i];
        // The team's prototype's owner: the player whose team lists it.
        let team = &ctx.teams.teams[o.team];
        if ctx.teams.prototypes[team.prototype].owner != player {
            continue;
        }
        if kind_of_multi(ctx.things.templates[o.template].kind_of, set, clear) {
            n += 1;
        }
    }
    n
}

/// The `n`th `%s`, `%ls` or `%d` of `format` replaced by `args[n]`.
fn format(format: &str, args: &[&str]) -> String {
    let mut text = format.to_owned();
    let mut from = 0;
    for a in args {
        let rest = &text[from..];
        let at = [rest.find("%ls"), rest.find("%s"), rest.find("%d")]
            .into_iter()
            .flatten()
            .min();
        let Some(at) = at.map(|a| a + from) else {
            break;
        };
        let len = if text[at..].starts_with("%ls") { 3 } else { 2 };
        text.replace_range(at..at + len, a);
        from = at + a.len();
    }
    text
}

fn rgb(c: u32) -> [u8; 4] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]
}

/// Builds the bar's view on the logic thread.
pub struct Builder {
    view: View,
    refreshed: Option<u32>,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    pub fn new() -> Self {
        Self {
            view: View::default(),
            refreshed: None,
        }
    }

    /// `populateObserverList` and, every half second,
    /// `populateObserverInfoWindow` for each listed player. `slots` is the
    /// game's `GameInfo` (empty outside a multiplayer game, which lists
    /// the first human player alone); `names` the players' display names.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        slots: &[GameSlot],
        names: &[String],
        text: &Text,
        images: &mut ImageLoader,
        fs: &mut FileSystem,
    ) -> View {
        let players =
            &ctx.players.players[..ctx.players.player_count.min(ctx.players.players.len())];
        let template = |p: &iron_dunes_logic::player::Player| -> Option<&PlayerTemplate> {
            p.template
                .and_then(|t| ctx.player_templates.templates.get(t))
        };
        let name_of = |i: usize| names.get(i).cloned().unwrap_or_default();
        let mut listed = Vec::new();
        if !slots.is_empty() {
            // `TheRecorder->isMultiplayer()`: the `player<n>` of each slot
            // that is not an observer, labelled with the team of the slot
            // at the button's place (`getConstSlot(currentButton)`).
            for slot_num in 0..iron_dunes_formats::game_info::MAX_SLOTS {
                let wanted = format!("player{slot_num}");
                let Some(index) = players
                    .iter()
                    .position(|p| ctx.name_keys.key_to_name(p.name_key) == Some(wanted.as_bytes()))
                else {
                    continue;
                };
                if players[index].observer || listed.len() >= MAX_BUTTONS {
                    continue;
                }
                let button = listed.len();
                let team = slots.get(button).map_or_else(
                    || text.fetch_shown(b"Team:0"),
                    |slot| {
                        if slot.is_ai() && slot.team_number == -1 {
                            text.fetch_shown(b"Team:AI")
                        } else {
                            text.fetch_shown(format!("Team:{}", slot.team_number + 1).as_bytes())
                        }
                    },
                );
                let name = name_of(index);
                let label = format(
                    &text.fetch_shown(b"CONTROLBAR:ObsPlayerLabel"),
                    &[&name, &team],
                );
                listed.push((index, label));
            }
        } else if let Some(index) = players.iter().position(|p| {
            !p.observer && matches!(p.player_type, iron_dunes_logic::player::PlayerType::Human)
        }) {
            // A solo game: the first human player, named alone.
            listed.push((index, name_of(index)));
        }
        let rows = listed
            .iter()
            .map(|(index, label)| {
                let p = &players[*index];
                let image = template(p)
                    .filter(|t| !t.enabled_image.is_empty())
                    .and_then(|t| images.find(fs, &t.enabled_image));
                Row {
                    player: *index,
                    image,
                    label: label.clone(),
                    tooltip: name_of(*index),
                    colour: rgb(p.color),
                }
            })
            .collect();
        let now = ctx.frame;
        let stale = self.refreshed.is_none() || now.is_multiple_of(INFO_REFRESH);
        if stale {
            let k = crate::fog::kind_bit;
            let (score, structure) = (k("SCORE"), k("STRUCTURE"));
            let (create, destroy) = (k("SCORE_CREATE"), k("SCORE_DESTROY"));
            self.view.info = listed
                .iter()
                .map(|&(index, _)| {
                    let p = &players[index];
                    let count = |set, clear| count_objects(list, ctx, index, set, clear);
                    let buildings = count(score | structure, 0)
                        + count(create | structure, 0)
                        + count(destroy | structure, 0);
                    let flag = template(p)
                        .filter(|t| !t.flag_water_mark.is_empty())
                        .and_then(|t| images.find(fs, &t.flag_water_mark));
                    Info {
                        player: index,
                        units: count(score, structure),
                        buildings,
                        killed: p.score_keeper.total_units_destroyed(),
                        lost: p.score_keeper.total_units_lost,
                        name: name_of(index),
                        colour: rgb(p.color),
                        flag,
                        money: p.money,
                    }
                })
                .collect();
            self.refreshed = Some(now);
        } else {
            // The money display updates every frame.
            for info in &mut self.view.info {
                if let Some(p) = players.get(info.player) {
                    info.money = p.money;
                }
            }
        }
        self.view.rows = rows;
        self.view.clone()
    }
}

/// What a click on the observer bar did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// `ButtonPlayer<n>`: look at that player.
    Player(usize),
    /// `ButtonCancel`: back to the list.
    Cancel,
}

/// The bar's state between frames: the look-at player.
#[derive(Debug, Default)]
pub struct Ui {
    /// `m_observerLookAtPlayer`.
    pub look_at: Option<usize>,
    /// `--observe-player`: the community player observer, where looking
    /// at a player also views the game as that player.
    pub player_observer: bool,
    /// The two context parents from the bar's layout, made once.
    layout: Option<Layout>,
    /// The buttons' rectangles from the last draw.
    buttons: Vec<([f32; 4], Hit)>,
    /// The button held down.
    pub pressed: Option<Hit>,
    /// `InGameUI::update`'s `lastMoney`: the money display keeps the last
    /// amount it was set to while no player is looked at.
    last_money: Option<u32>,
}

impl Ui {
    pub fn new(player_observer: bool) -> Self {
        Self {
            player_observer,
            ..Self::default()
        }
    }

    /// The player whose view the game shows: the look-at player under
    /// the player observer, else none (the observer's own).
    pub fn observed(&self) -> Option<usize> {
        self.look_at.filter(|_| self.player_observer)
    }

    /// The money display: the look-at player's money, else the last
    /// amount shown (none before any).
    pub fn money(&mut self, view: &View) -> Option<u32> {
        if let Some(m) = self.look_at.and_then(|p| view.info_of(p)).map(|i| i.money) {
            self.last_money = Some(m);
        }
        self.last_money
    }

    /// `ControlBarObserverSystem`'s `GBM_SELECTED`.
    pub fn press(&mut self, hit: Hit, view: &View) {
        match hit {
            Hit::Cancel => self.look_at = None,
            Hit::Player(i) => {
                self.look_at = view.rows.get(i).map(|r| r.player);
            }
        }
    }

    pub fn hit(&self, p: [f32; 2]) -> Option<Hit> {
        self.buttons
            .iter()
            .rev()
            .find(|(r, _)| p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3])
            .map(|&(_, h)| h)
    }

    /// The tooltip of the button under `p`: the player's name.
    pub fn tooltip<'v>(&self, p: [f32; 2], view: &'v View) -> Option<&'v str> {
        match self.hit(p)? {
            Hit::Player(i) => view.rows.get(i).map(|r| r.tooltip.as_str()),
            Hit::Cancel => None,
        }
    }

    /// Draws the list, or the look-at player's info window.
    pub fn draw(
        &mut self,
        frame: &mut HudFrame,
        chrome: &crate::chrome::Chrome,
        view: &View,
        width: f32,
        height: f32,
        cursor: [f32; 2],
    ) {
        let bar = chrome.layout();
        // `ControlBarParent`'s move (`setLowControlBarConfig`), which
        // these windows, its children, follow.
        let dy = chrome.master_dy() as f32;
        let moved = |[x, y, w, h]: [f32; 4]| [x, y + dy, w, h];
        if self.layout.is_none() {
            self.layout = bar.subtrees(&["ObserverPlayerListWindow", "ObserverPlayerInfoWindow"]);
        }
        let Some(base) = &self.layout else { return };
        let mut w = base.clone();
        // A look-at player gone from the list (`populateObserverInfoWindow`
        // with no player) goes back to the list.
        let info = self.look_at.and_then(|p| view.info_of(p));
        if info.is_none() {
            self.look_at = None;
        }
        w.hide("ObserverPlayerListWindow", info.is_some());
        w.hide("ObserverPlayerInfoWindow", info.is_none());
        self.buttons.clear();
        for i in 0..MAX_BUTTONS {
            let row = view.rows.get(i);
            if let Some(s) = w.state_of(&format!("ButtonPlayer{i}")) {
                s.hidden = Some(row.is_none());
                s.picture = row.and_then(|r| r.image);
            }
            if let Some(s) = w.state_of(&format!("StaticTextPlayer{i}")) {
                s.hidden = Some(row.is_none());
                if let Some(r) = row {
                    s.text = Some(r.label.clone());
                    s.text_color = Some(r.colour);
                }
            }
            if row.is_some() && info.is_none() {
                if let Some(k) = w.find(&format!("ButtonPlayer{i}")) {
                    self.buttons
                        .push((moved(w.rect(k, width, height)), Hit::Player(i)));
                }
            }
        }
        if let Some(info) = info {
            for (name, value) in [
                ("StaticTextNumberOfUnits", info.units),
                ("StaticTextNumberOfBuildings", info.buildings),
                ("StaticTextNumberOfUnitsKilled", info.killed),
                ("StaticTextNumberOfUnitsLost", info.lost),
            ] {
                if let Some(s) = w.state_of(name) {
                    s.text = Some(value.to_string());
                }
            }
            if let Some(s) = w.state_of("StaticTextPlayerName") {
                s.text = Some(info.name.clone());
                s.text_color = Some(info.colour);
            }
            if let Some(s) = w.state_of("WinFlag") {
                s.enabled_image = info.flag;
            }
            w.hide("WinGeneralPortrait", false);
            if let Some(k) = w.find("ButtonCancel") {
                self.buttons
                    .push((moved(w.rect(k, width, height)), Hit::Cancel));
            }
        }
        // The cancel shows its pushed image while held.
        if self.pressed == Some(Hit::Cancel) {
            w.pressed = w.find("ButtonCancel");
        }
        let mark = frame.mark();
        w.draw(frame, width, height, [cursor[0], cursor[1] - dy]);
        frame.shift_since(mark, dy);
        // The player buttons' overlay states (`populateObserverList`'s
        // `WIN_STATUS_USE_OVERLAY_STATES`): hilited under the mouse, pushed
        // while held.
        for &(r, hit) in &self.buttons {
            if hit == Hit::Cancel {
                continue;
            }
            let [x, y, bw, bh] = r;
            let on = cursor[0] >= x && cursor[0] < x + bw && cursor[1] >= y && cursor[1] < y + bh;
            let held = self.pressed == Some(hit);
            crate::controlbar::overlay_states(frame, chrome, r, true, on, held);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_takes_the_name_then_the_team() {
        assert_eq!(format("%ls (%ls)", &["Alice", "Team 1"]), "Alice (Team 1)");
        // A name holding a placeholder is not formatted again.
        assert_eq!(format("%s %s", &["%s", "x"]), "%s x");
    }

    #[test]
    fn kind_of_multi_wants_every_set_bit_and_no_clear_bit() {
        assert!(kind_of_multi(0b110, 0b100, 0b001));
        assert!(!kind_of_multi(0b110, 0b101, 0));
        assert!(!kind_of_multi(0b111, 0b100, 0b001));
    }

    #[test]
    fn a_pressed_player_is_looked_at_and_cancel_goes_back() {
        let view = View {
            rows: vec![Row {
                player: 3,
                image: None,
                label: "A".into(),
                tooltip: "A".into(),
                colour: [255; 4],
            }],
            info: vec![],
        };
        let mut ui = Ui::default();
        ui.press(Hit::Player(0), &view);
        assert_eq!(ui.look_at, Some(3));
        assert_eq!(ui.observed(), None, "retail views as the observer");
        ui.player_observer = true;
        assert_eq!(ui.observed(), Some(3));
        ui.press(Hit::Cancel, &view);
        assert_eq!(ui.look_at, None);
    }
}
