// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The skirmish setup (`SkirmishGameOptionsMenu.cpp`): the slot gadgets'
//! entries, the map preview's start spots, `UpdateSlotList`'s redraw from the
//! eight slots, the combo box and start-spot handlers, and starting the game.

use super::*;

/// `PopulatePlayerTemplateComboBox`'s factions: every template with a
/// starting building whose general is not locked, one per side, named
/// `SIDE:<side>`.
pub(super) fn playable_sides(data: &GameData) -> Vec<(i32, Vec<u8>)> {
    let mut seen = std::collections::HashSet::new();
    let mut sides = Vec::new();
    for (index, template) in data.player_templates.templates.iter().enumerate() {
        if template.starting_building.is_empty() {
            continue;
        }
        let locked = data
            .name_keys
            .key_to_name(template.name_key)
            .and_then(|name| data.challenge_generals.by_template_name(name))
            .is_some_and(|general| !general.starts_enabled);
        if locked {
            continue;
        }
        let mut side = b"SIDE:".to_vec();
        side.extend_from_slice(&template.side);
        if seen.insert(side.clone()) {
            sides.push((index as i32, side));
        }
    }
    sides
}

/// The template a faction name has, if it is offered.
pub(super) fn template_named(data: &GameData, name: &str) -> i32 {
    data.player_templates
        .templates
        .iter()
        .position(|t| data.name_keys.key_to_name(t.name_key) == Some(name.as_bytes()))
        .map_or(PLAYERTEMPLATE_RANDOM, |i| i as i32)
}

impl Setup {
    /// `InitSkirmishGameGadgets`: the slot combo boxes' fixed entries, the
    /// starting cash and the honors.
    pub(super) fn init_options(&mut self) {
        let white = [255, 255, 255, 255];
        let players: Vec<(String, [u8; 4])> = PLAYER_LABELS
            .iter()
            .map(|(l, _)| (self.fetch(l), white))
            .collect();
        let mut sides = vec![(self.fetch_or("GUI:Random", "Random"), white)];
        sides.extend(self.sides.iter().map(|(_, s)| (s.clone(), white)));
        let mut side_data = vec![PLAYERTEMPLATE_RANDOM];
        side_data.extend(self.sides.iter().map(|(i, _)| *i));
        // `PopulateTeamComboBox`: `Team:0` (none) then four teams.
        let teams: Vec<(String, [u8; 4])> = (0..=MAX_SLOTS / 2)
            .map(|t| (self.fetch_or(&format!("Team:{t}"), &t.to_string()), white))
            .collect();
        let format = self.fetch("GUI:StartingMoneyFormat");
        let cash: Vec<(String, [u8; 4])> = self
            .cash
            .iter()
            .map(|&c| (money(&format, c), white))
            .collect();
        let cash_data: Vec<i32> = self.cash.iter().map(|&c| c as i32).collect();
        let name = self.user_name.clone();
        let speed = self.game_speed;
        // `populateSkirmishBattleHonors`, from `SkirmishStats.ini`.
        let stats = crate::skirmish_stats::Stats::load();
        let official: Vec<(String, i32)> = self
            .maps
            .iter()
            .filter(|m| m.official && m.multiplayer)
            .map(|m| (m.file.clone(), m.players))
            .collect();
        let cells = stats.honor_cells(&official);
        let honors = match (&mut self.fs, &mut self.images) {
            (Some(fs), Some(images)) => battle_honor_rows(cells, |n| images.find(fs, n.as_bytes())),
            _ => Vec::new(),
        };
        let values = [
            ("LossesValue", stats.losses()),
            ("WinsValue", stats.wins()),
            ("StreakValue", stats.win_streak()),
            ("BestStreakValue", stats.best_win_streak()),
        ];
        let Some(o) = &mut self.options else { return };
        for slot in 0..MAX_SLOTS {
            if let Some(s) = o.state_of(&format!("ComboBoxPlayer{slot}")) {
                s.items = players.clone();
                s.item_data = PLAYER_LABELS.iter().map(|(_, st)| *st as i32).collect();
            }
            if let Some(s) = o.state_of(&format!("ComboBoxPlayerTemplate{slot}")) {
                s.items = sides.clone();
                s.item_data = side_data.clone();
            }
            if let Some(s) = o.state_of(&format!("ComboBoxTeam{slot}")) {
                s.items = teams.clone();
                s.item_data = (-1..(MAX_SLOTS / 2) as i32).collect();
            }
        }
        if let Some(s) = o.state_of("ComboBoxStartingCash") {
            s.items = cash;
            s.item_data = cash_data;
        }
        if let Some(s) = o.state_of("ListboxInfo") {
            s.image_rows = honors;
        }
        if let Some(s) = o.state_of("TextEntryPlayerName") {
            s.text = Some(name);
        }
        for (honor, value) in values {
            if let Some(s) = o.state_of(&format!("StaticText{honor}")) {
                s.text = Some(value.to_string());
            }
        }
        if let Some(s) = o.state_of("SliderGameSpeed") {
            s.value = speed;
        }
    }

    /// `PopulateColorComboBox` for slot `slot`: "???" (random), then every
    /// colour no other slot has.
    pub(super) fn colour_items(&self, slot: usize) -> (Vec<(String, [u8; 4])>, Vec<i32>) {
        let mut items = vec![(self.fetch_or("GUI:???", "???"), [255; 4])];
        let mut data = vec![-1];
        for (c, (name, value)) in self.colour_names.iter().enumerate() {
            let taken = self
                .slots
                .iter()
                .enumerate()
                .any(|(i, s)| i != slot && s.color == c as i32);
            if !taken {
                items.push((name.clone(), *value));
                data.push(c as i32);
            }
        }
        (items, data)
    }

    /// Where `positionStartSpotControls` puts a start spot's button on a
    /// map window `[x0, y0, x1, y1]` (creation resolution) for a button of
    /// `size`: the spot's place on the map drawn to fit the window
    /// (`findDrawPositions`), the button centred there, moved off any
    /// earlier button it lands inside.
    pub(super) fn start_spot_positions(
        map: &MapEntry,
        window: [i32; 4],
        size: [i32; 2],
    ) -> Vec<Option<[i32; 2]>> {
        let (ww, wh) = (
            (window[2] - window[0]) as f32,
            (window[3] - window[1]) as f32,
        );
        let [lx, ly, hx, hy] = map.extent;
        let (ew, eh) = (hx - lx, hy - ly);
        let (ratio_w, ratio_h) = (ew / ww, eh / wh);
        let (ul, lr) = if ratio_w >= ratio_h {
            let ry = eh / ratio_w;
            let uly = ((wh - ry) / 2.0) as i32;
            ([0, uly], [(ew / ratio_w) as i32, wh as i32 - uly])
        } else {
            let rx = ew / ratio_h;
            let ulx = ((ww - rx) / 2.0) as i32;
            ([ulx, 0], [ww as i32 - ulx, (eh / ratio_h) as i32])
        };
        let (small_w, small_h) = ((lr[0] - ul[0]) as f32, (lr[1] - ul[1]) as f32);
        let mut placed: Vec<Option<[i32; 2]>> = Vec::new();
        for spot in &map.starts {
            let Some([px, py]) = *spot else {
                placed.push(None);
                continue;
            };
            let fx = (px - lx) / ew;
            let fy = (py - ly) / eh;
            let mut x = (fx * small_w) as i32 - size[0] / 2 + ul[0];
            let mut y = ((1.0 - fy) * small_h) as i32 - size[1] / 2 + ul[1];
            for [tx, ty] in placed.iter().flatten().copied() {
                if x > tx && x < tx + size[0] && y > ty && y < ty + size[1] {
                    let right = tx + size[0] - x;
                    let bottom = ty + size[1] - y;
                    if right < bottom {
                        x = tx + size[0] + 1;
                    } else if bottom < right {
                        y = ty + size[1] + 1;
                    } else {
                        x = tx + size[0] + 1;
                        y = ty + size[1] + 1;
                    }
                }
            }
            placed.push(Some([x, y]));
        }
        placed
            .into_iter()
            .map(|p| p.map(|[x, y]| [window[0] + x, window[1] + y]))
            .collect()
    }

    /// `positionStartSpots` in a layout: each of the map's start spots'
    /// buttons shown where the map puts it, the rest hidden.
    pub(super) fn position_start_spots(
        layout: &mut Layout,
        map: Option<&MapEntry>,
        window_name: &str,
    ) {
        let window = layout.find(window_name).map(|i| layout.windows[i].rect);
        for slot in 0..MAX_SLOTS {
            let name = format!("ButtonMapStartPosition{slot}");
            let Some(i) = layout.find(&name) else {
                continue;
            };
            let r = layout.windows[i].rect;
            let size = [r[2] - r[0], r[3] - r[1]];
            let at = match (map, window) {
                (Some(map), Some(window)) => Self::start_spot_positions(map, window, size)
                    .get(slot)
                    .copied()
                    .flatten(),
                _ => None,
            };
            layout.state[i].position = at;
            layout.state[i].hidden = Some(at.is_none());
        }
    }

    /// The slots into the gadgets (`UpdateSlotList`,
    /// `updateMapStartSpots` and `updateSkirmishGameOptions`).
    pub(super) fn sync(&mut self) {
        let map = self.maps.get(self.map).cloned();
        let map_preview = self.map_preview(map.as_ref());
        let preview = self.preview.and_then(|(_, size)| size).map(|_| ImageRef {
            texture: PREVIEW_TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        });
        let colours: Vec<_> = (0..MAX_SLOTS).map(|i| self.colour_items(i)).collect();
        let numbers: Vec<String> = (1..=MAX_SLOTS)
            .map(|n| self.fetch_or(&format!("NUMBER:{n}"), &n.to_string()))
            .collect();
        let speed_text = if self.game_speed > GREATER_NO_FPS_LIMIT {
            "--".to_owned()
        } else {
            format!("{:2}", self.game_speed)
        };
        let (cash, limited, speed) = (self.cash_choice, self.superweapons_limited, self.game_speed);
        let speed_default = speed == self.default_fps;
        let slots = self.slots.clone();
        let rows = self.map_rows();
        let labels: Vec<(String, [u8; 4])> = rows
            .iter()
            .map(|&k| (self.maps[k].label.clone(), [255, 255, 255, 255]))
            .collect();
        let selected = rows.iter().position(|&k| k == self.map);
        let user_maps = self.user_maps;
        if let Some(o) = &mut self.options {
            for (i, slot) in slots.iter().enumerate() {
                // `EnableAcceptControls`: the local slot's and a computer's
                // boxes take changes, an open or closed slot's do not.
                let enabled = i == 0 || slot.is_ai();
                let pick = |o: &mut Layout, name: &str, value: i32| {
                    if let Some(s) = o.state_of(name) {
                        s.disabled = !enabled;
                        if let Some(k) = s.item_data.iter().position(|&d| d == value) {
                            s.selected = Some(k);
                        }
                    }
                };
                if let Some(s) = o.state_of(&format!("ComboBoxColor{i}")) {
                    (s.items, s.item_data) = colours[i].clone();
                }
                pick(o, &format!("ComboBoxColor{i}"), slot.color);
                pick(
                    o,
                    &format!("ComboBoxPlayerTemplate{i}"),
                    slot.player_template,
                );
                pick(o, &format!("ComboBoxTeam{i}"), slot.team_number);
                if let Some(s) = o.state_of(&format!("ComboBoxPlayer{i}")) {
                    s.selected = s.item_data.iter().position(|&d| d == slot.state as i32);
                }
            }
            if let Some(s) = o.state_of("ComboBoxStartingCash") {
                s.selected = Some(cash);
            }
            if let Some(s) = o.state_of("CheckboxLimitSuperweapons") {
                s.checked = limited;
            }
            if let Some(s) = o.state_of("SliderGameSpeed") {
                s.value = speed;
            }
            if let Some(s) = o.state_of("StaticTextGameSpeed") {
                s.text = Some(speed_text);
                // `setFPSTextBox`: the default speed is shown disabled.
                s.disabled = speed_default;
            }
            if let Some(s) = o.state_of("TextEntryMapDisplay") {
                s.text = Some(map.as_ref().map(|m| m.label.clone()).unwrap_or_default());
            }
            if let Some(s) = o.state_of("MapWindow") {
                s.picture = preview;
                s.map_preview = Some(map_preview.clone());
            }
            Self::position_start_spots(o, map.as_ref(), "MapWindow");
            // `updateMapStartSpots`: a slot's number on its start spot.
            for i in 0..MAX_SLOTS {
                if let Some(s) = o.state_of(&format!("ButtonMapStartPosition{i}")) {
                    s.text = Some(String::new());
                }
            }
            let players = map.as_ref().map_or(0, |m| m.players);
            for (i, slot) in slots.iter().enumerate() {
                if slot.start_pos >= 0
                    && slot.start_pos < players
                    && slot.player_template > PLAYERTEMPLATE_MIN
                {
                    let name = format!("ButtonMapStartPosition{}", slot.start_pos);
                    if let Some(s) = o.state_of(&name) {
                        s.text = Some(numbers[i].clone());
                    }
                }
            }
        }
        if let Some(m) = &mut self.map_select {
            // `populateMapListbox`: a list of more than one column has the
            // map's battle-honor star in column 0 (none without
            // `SkirmishStats.ini`) and its name in the last column.
            let pad = m
                .find("ListboxMap")
                .map_or(0, |i| m.windows[i].columns.len().saturating_sub(1));
            if let Some(s) = m.state_of("ListboxMap") {
                s.items = labels
                    .into_iter()
                    .map(|(t, c)| (format!("{}{t}", "\t".repeat(pad)), c))
                    .collect();
                s.selected = selected;
            }
            if let Some(s) = m.state_of("RadioButtonSystemMaps") {
                s.checked = !user_maps;
            }
            if let Some(s) = m.state_of("RadioButtonUserMaps") {
                s.checked = user_maps;
            }
            if let Some(s) = m.state_of("WinMapPreview") {
                s.picture = preview;
                s.map_preview = Some(map_preview.clone());
            }
            Self::position_start_spots(m, map.as_ref(), "WinMapPreview");
        }
        if let Some(main) = &mut self.main {
            let single = matches!(self.screen, Screen::Main { single: true });
            let difficulty = self.screen == Screen::Difficulty;
            main.hide("MapBorder", !single);
            let load_replay = self.screen == Screen::LoadReplay;
            main.hide("MapBorder2", single || difficulty || load_replay);
            main.hide("MapBorder3", !load_replay);
            main.hide("MapBorder4", !difficulty);
            main.hide("StaticTextSelectDifficulty", !difficulty);
        }
        self.sync_challenge();
        self.sync_lan();
        self.sync_transitions();
    }

    /// The main menu's drop-down up now.
    pub(super) fn drop_down(&self) -> Option<DropDown> {
        match self.screen {
            Screen::Main { single: false } => Some(DropDown::Main),
            Screen::Main { single: true } => Some(DropDown::Single),
            Screen::Difficulty => Some(DropDown::Difficulty),
            Screen::Lan(lan_shell::LanScreen::Multi) => Some(DropDown::Multi),
            Screen::LoadReplay => Some(DropDown::LoadReplay),
            _ => None,
        }
    }

    /// `getNextSelectablePlayer`: the first slot from `start` with no start
    /// spot that is the local player's or a computer's.
    pub(super) fn next_selectable_player(&self, start: usize) -> Option<usize> {
        (start..MAX_SLOTS)
            .find(|&j| self.slots[j].start_pos == -1 && (j == 0 || self.slots[j].is_ai()))
    }

    /// `handleStartPositionSelection`: a free spot (or none) is taken.
    pub(super) fn select_start_position(&mut self, index: usize, position: i32) {
        if position == self.slots[index].start_pos {
            return;
        }
        if position < 0 {
            self.slots[index].start_pos = position;
            return;
        }
        let taken = (0..MAX_SLOTS).any(|i| i != index && self.slots[i].start_pos == position);
        if !taken {
            self.slots[index].start_pos = position;
        }
    }

    /// A start spot's button: a left click moves the spot's holder on to
    /// the next player still without one (or puts the first such player on
    /// an empty spot); a right click frees it.
    pub(super) fn start_spot_clicked(&mut self, position: i32, right: bool) {
        let holder = (0..MAX_SLOTS).find(|&j| self.slots[j].start_pos == position);
        match holder {
            Some(j) if j == 0 || self.slots[j].is_ai() => {
                if right {
                    self.select_start_position(j, -1);
                } else {
                    let next = self.next_selectable_player(j + 1);
                    self.select_start_position(j, -1);
                    if let Some(next) = next {
                        self.select_start_position(next, position);
                    }
                }
            }
            Some(_) => {}
            None if !right => {
                let next = self.next_selectable_player(0).unwrap_or(0);
                self.select_start_position(next, position);
            }
            None => {}
        }
    }

    /// `GCM_SELECTED` of a combo box's row whose item data is `value`.
    pub(super) fn combo_selected(&mut self, name: &str, item: usize, value: Option<i32>) {
        let slot_of = |prefix: &str| {
            name.strip_prefix(prefix)
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|&n| n < MAX_SLOTS)
        };
        if let Screen::Lan(_) = self.screen {
            return self.lan_combo_selected(name, item, value);
        }
        let value = value.unwrap_or(item as i32);
        if name == "ComboBoxStartingCash" {
            self.cash_choice = item.min(self.cash.len().saturating_sub(1));
        } else if let Some(i) = slot_of("ComboBoxPlayerTemplate") {
            // `handlePlayerTemplateSelection`.
            if value != self.slots[i].player_template {
                self.slots[i].set_player_template(value);
            }
        } else if let Some(i) = slot_of("ComboBoxColor") {
            // `handleColorSelection`: a colour another slot has is refused.
            let taken =
                value != -1 && (0..MAX_SLOTS).any(|j| j != i && self.slots[j].color == value);
            if !taken {
                self.slots[i].color = value;
            }
        } else if let Some(i) = slot_of("ComboBoxTeam") {
            self.slots[i].team_number = value;
        } else if let Some(i) = slot_of("ComboBoxPlayer").filter(|&i| i > 0) {
            // `handlePlayerSelection` -> `GameSlot::setState`.
            let Some(&(label, state)) = PLAYER_LABELS.get(item) else {
                return;
            };
            let name = self.fetch(label).encode_utf16().collect();
            set_state(&mut self.slots[i], state, name);
        }
    }

    /// A scripted run's fuller game: every seat the map has filled with
    /// computers of each difficulty in turn, and the players in two teams.
    pub fn script_seats(&mut self) {
        let seats = self.maps.get(self.map).map_or(2, |m| m.players) as usize;
        for i in 2..seats.min(MAX_SLOTS) {
            let item = 2 + (i % 3);
            self.combo_selected(&format!("ComboBoxPlayer{i}"), item, None);
        }
        if seats >= 4 {
            for i in 0..seats.min(MAX_SLOTS) {
                let team = (i * 2 / seats) as i32;
                self.combo_selected(&format!("ComboBoxTeam{i}"), 0, Some(team));
            }
        }
        self.sync();
    }

    /// The start: `startPressed`'s check that the map seats everyone, then
    /// the game, and the screen waits for the map.
    pub fn start(&mut self) -> Option<Action> {
        let players = self.slots.iter().filter(|s| s.is_occupied()).count() as i32;
        let seats = self.maps.get(self.map)?.players;
        if players > seats {
            let title = self.fetch_or("GUI:ErrorStartingGame", "Error starting game");
            let body = self.fetch_or("GUI:TooManyPlayers", "This map holds only %d players.");
            self.message = Some(format!(
                "{title}\n{}",
                body.replacen("%d", &seats.to_string(), 1)
            ));
            return None;
        }
        let choice = self.choice()?;
        self.starting = true;
        // `GameLogic::getLoadScreen`: a skirmish loads behind
        // `MultiPlayerLoadScreen`, the local player in slot 0.
        self.multiplayer_load_screen(&choice.game.game_info, 0);
        Some(Action::Start(Box::new(choice)))
    }

    /// `populatePlayerInfo`'s skirmish record, once a skirmish the
    /// options screen started ends in victory or defeat after `frame`
    /// logic frames: `SkirmishStats.ini` read, counted and written, and
    /// the options' honors shown again.
    pub fn record_skirmish(&mut self, victory: bool, frame: u32) {
        let Some((game, local)) = self.stats_game.take() else {
            return;
        };
        let side = game
            .slot(local)
            .and_then(|s| usize::try_from(s.player_template).ok())
            .and_then(|i| self.templates.get(i))
            .map(|t| t.side.clone())
            .unwrap_or_default();
        let mut stats = crate::skirmish_stats::Stats::load();
        stats.record(&game, local, victory, frame, &side);
        stats.write();
        self.init_options();
    }
}

/// `GameSlot::setState` from the menu: a change between a computer and
/// anything else clears the colour, start spot, side and team to random
/// and none; a computer keeps its name as its state's label.
pub(super) fn set_state(slot: &mut GameSlot, state: SlotState, name: Vec<u16>) {
    let ai = |s: SlotState| {
        matches!(
            s,
            SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi
        )
    };
    if !(slot.is_ai() && ai(state)) {
        slot.color = -1;
        slot.start_pos = -1;
        slot.player_template = PLAYERTEMPLATE_RANDOM;
        slot.team_number = -1;
    }
    slot.state = state;
    slot.is_accepted = true;
    slot.has_map = true;
    slot.name = name;
}

/// `GUI:StartingMoneyFormat` (`$%u`) of an amount.
pub(super) fn money(format: &str, amount: u32) -> String {
    match ["%u", "%d", "%i"].into_iter().find(|f| format.contains(f)) {
        Some(f) => format.replacen(f, &amount.to_string(), 1),
        None => amount.to_string(),
    }
}

/// `isSlotLocalAlly`: the local slot, a slot on its team, or any slot
/// when the local player observes.
pub(super) fn local_ally(game: &GameInfo, index: usize, local: usize) -> bool {
    let (Some(slot), Some(us)) = (game.slot(index), game.slot(local)) else {
        return false;
    };
    index == local
        || (slot.team_number == us.team_number && slot.team_number >= 0)
        || us.orig_player_template == PLAYERTEMPLATE_MIN
}
