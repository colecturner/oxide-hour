// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN game options screen (`LanGameOptionsMenu.cpp`): the slot combo
//! boxes, start spots, map choice and start, and its redraw from the game's
//! slots.

use super::*;

impl Setup {
    /// `OnGameStart`: the shell's start, with the game network's
    /// parameters. The lobby closes; the network takes over.
    pub(super) fn lan_start(&mut self, start: Box<LanGameStart>) -> Action {
        self.lan_save_game_settings(true);
        self.lan.api = None;
        self.starting = true;
        self.multiplayer_load_screen(&start.game, start.local_slot.max(0) as usize);
        let choice = Choice {
            game: SkirmishGame {
                game_info: start.game.clone(),
                local_slot: start.local_slot.max(0) as usize,
            },
            fps: self.default_fps.max(15) as u32,
            campaign: None,
            lan: Some(start),
        };
        Action::Start(Box::new(choice))
    }

    /// `GCM_SELECTED` on the game options: `handleColorSelection`,
    /// `handlePlayerTemplateSelection` and `handleTeamSelection`.
    pub(in crate::setup) fn lan_combo_selected(
        &mut self,
        name: &str,
        item: usize,
        value: Option<i32>,
    ) {
        if self.screen == Screen::Lan(LanScreen::DirectConnect) {
            if name == "ComboboxRemoteIP" {
                self.direct_combo_selected(item);
            }
            return;
        }
        let value = value.unwrap_or(item as i32);
        let slot_of = |prefix: &str| {
            name.strip_prefix(prefix)
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|&n| n < MAX_SLOTS)
        };
        let now = now_ms();
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        if name == "ComboBoxStartingCash" {
            // `handleStartingCashSelection`: the row's item data is the
            // amount. Only the host's box is enabled.
            if api.am_i_host() {
                api.select_starting_cash(value.max(0) as u32, now);
            }
        } else if let Some(i) = slot_of("ComboBoxPlayerTemplate") {
            // `handlePlayerTemplateSelection`: becoming or ceasing to be an
            // observer first sets the colour and team boxes to their first
            // row (random), whose `GCM_SELECTED` runs
            // `handleColorSelection` and `handleTeamSelection`.
            let old = api.my_game().map(|g| g.slot(i).player_template);
            if old.is_some_and(|old| old != value)
                && (old == Some(PLAYERTEMPLATE_OBSERVER) || value == PLAYERTEMPLATE_OBSERVER)
            {
                api.select_color(i, -1, now);
                api.select_team(i, -1, now);
            }
            api.select_player_template(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxColor") {
            api.select_color(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxTeam") {
            api.select_team(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxPlayer") {
            if let Some(state) = SLOT_CHOICES.get(value as usize) {
                api.select_slot_state(i, *state, now);
            }
        }
        let events = api.take_events();
        self.lan_events(events);
    }

    /// A start spot's button on the game options (`GBM_SELECTED`, or with
    /// `right` `GBM_SELECTED_RIGHT`): the spot's holder, when it is ours or
    /// (for the host) a computer, gives it up, a left click passing it on
    /// to the next such player still without one; an empty spot goes to the
    /// first player without one (`getNextSelectablePlayer`), else ours
    /// (`getFirstSelectablePlayer`).
    pub(in crate::setup) fn lan_start_spot(&mut self, position: i32, right: bool) {
        let now = now_ms();
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        let Some(game) = api.my_game() else { return };
        let local = game.local_slot_num();
        let host = game.am_i_host();
        let mine = |j: usize| j as i32 == local || (host && game.slot(j).is_ai());
        let next_selectable = |start: usize| {
            if !host {
                return None;
            }
            (start..MAX_SLOTS).find(|&j| {
                let slot = game.slot(j);
                slot.start_pos == -1
                    && ((j as i32 == local && slot.player_template != PLAYERTEMPLATE_OBSERVER)
                        || slot.is_ai())
            })
        };
        let first_selectable = || {
            let observer = usize::try_from(local)
                .is_ok_and(|l| game.slot(l).player_template == PLAYERTEMPLATE_OBSERVER);
            if !host || !observer {
                return usize::try_from(local).ok();
            }
            (0..MAX_SLOTS)
                .find(|&i| game.slot(i).is_ai())
                .or(usize::try_from(local).ok())
        };
        // `handleStartPositionSelection` calls, decided before any runs.
        let mut moves = Vec::new();
        match (0..MAX_SLOTS).find(|&j| game.slot(j).start_pos == position) {
            Some(j) if mine(j) => {
                let next = (!right).then(|| next_selectable(j + 1)).flatten();
                moves.push((j, -1));
                if let Some(next) = next {
                    moves.push((next, position));
                }
            }
            Some(_) => {}
            None if !right => {
                if let Some(next) = next_selectable(0).or_else(first_selectable) {
                    moves.push((next, position));
                }
            }
            None => {}
        }
        for (slot, spot) in moves {
            api.select_start_position(slot, spot, now);
        }
        let events = api.take_events();
        self.lan_events(events);
    }

    /// The LAN map select's OK: the selected map goes to the game
    /// ([`LanApi::select_map`]) and the game options come back.
    pub(super) fn lan_accept_map(&mut self) {
        self.screen = Screen::Lan(LanScreen::GameOptions);
        let Some(map) = self.maps.get(self.map) else {
            return;
        };
        let file = map.file.to_ascii_lowercase().into_bytes();
        if let Some(api) = self.lan.api.as_mut() {
            eprintln!("lan: map {}", String::from_utf8_lossy(&file));
            api.select_map(&file, now_ms());
        }
    }

    /// `lanUpdateSlotList` and `updateGameOptions`: the game's slots and
    /// options into the gadgets. The local slot's boxes, and the host's for
    /// a computer, take changes (`EnableAcceptControls`).
    pub(super) fn sync_lan_options(&mut self) {
        let Some(game) = self.lan.api.as_ref().and_then(LanApi::my_game) else {
            return;
        };
        let slots = game.info.slots.clone();
        let local = game.local_slot_num();
        let host = game.am_i_host();
        let map_file = String::from_utf8_lossy(&game.info.map).into_owned();
        let cash = game.info.starting_cash as i32;
        let limited = game.info.superweapon_restriction != 0;
        // The game's map is the shell's, so its preview loads.
        if let Some(k) = self
            .maps
            .iter()
            .position(|m| m.file.eq_ignore_ascii_case(&map_file))
        {
            self.map = k;
        }
        let map: Option<MapEntry> = self
            .maps
            .get(self.map)
            .filter(|m| m.file.eq_ignore_ascii_case(&map_file))
            .cloned();
        let label = map.as_ref().map_or(map_file, |m| m.label.clone());
        let preview = self
            .preview
            .filter(|(m, _)| *m == self.map && map.is_some())
            .and_then(|(_, size)| size)
            .map(|_| ImageRef {
                texture: PREVIEW_TEXTURE,
                lo: [0.0, 0.0],
                hi: [1.0, 1.0],
            });
        let map_preview = self.map_preview(map.as_ref());
        // `PopulateColorComboBox` against the game's slots.
        let saved = std::mem::replace(&mut self.slots, slots.clone());
        let colours: Vec<_> = (0..MAX_SLOTS).map(|i| self.colour_items(i)).collect();
        self.slots = saved;
        let numbers: Vec<String> = (1..=MAX_SLOTS)
            .map(|n| self.fetch_or(&format!("NUMBER:{n}"), &n.to_string()))
            .collect();
        let start_text = if host {
            self.fetch_or("GUI:Start", "Start")
        } else {
            self.fetch_or("GUI:Accept", "Accept")
        };
        let chat = self.lan.chat.clone();
        let entry = self.lan.entry.shown();
        let observer_label = (self.fetch_or("GUI:Observer", "Observer"), WHITE);
        let slot_labels: Vec<(String, [u8; 4])> = [
            ("GUI:Open", "Open"),
            ("GUI:Closed", "Closed"),
            ("GUI:EasyAI", "Easy Army"),
            ("GUI:MediumAI", "Medium Army"),
            ("GUI:HardAI", "Hard Army"),
        ]
        .iter()
        .map(|(label, fallback)| (self.fetch_or(label, fallback), WHITE))
        .collect();
        let Some(o) = &mut self.lan.options else {
            return;
        };
        if let Some(s) = o.state_of("TextEntryChat") {
            s.text = Some(entry);
        }
        if let Some(s) = o.state_of("ButtonSelectMap") {
            s.disabled = !host;
        }
        for (i, slot) in slots.iter().enumerate() {
            let enabled = i as i32 == local || (host && slot.is_ai());
            let pick = |o: &mut Layout, name: &str, value: i32| {
                if let Some(s) = o.state_of(name) {
                    s.disabled = !enabled;
                    s.selected = s.item_data.iter().position(|&d| d == value);
                }
            };
            // `UpdateSlotList`: a human's name, else the state; the host
            // picks another slot's state from `SLOT_CHOICES`.
            if let Some(s) = o.state_of(&format!("ComboBoxPlayer{i}")) {
                let name = (String::from_utf16_lossy(&slot.name), WHITE);
                if host && i as i32 != local {
                    s.items = slot_labels.clone();
                    s.item_data = (0..SLOT_CHOICES.len() as i32).collect();
                    if slot.is_human() {
                        s.items.insert(0, name);
                        s.item_data.insert(0, SlotState::Player as i32);
                    }
                    s.selected = s.item_data.iter().position(|&d| d == slot.state as i32);
                    s.disabled = false;
                } else {
                    s.items = vec![name];
                    s.item_data = vec![slot.state as i32];
                    s.selected = Some(0);
                    s.disabled = true;
                }
            }
            if let Some(s) = o.state_of(&format!("ComboBoxColor{i}")) {
                (s.items, s.item_data) = colours[i].clone();
            }
            pick(o, &format!("ComboBoxColor{i}"), slot.color);
            // `PopulatePlayerTemplateComboBox(.., allowObservers)`: a human
            // slot's list ends with the observer, a computer's does not.
            if let Some(s) = o.state_of(&format!("ComboBoxPlayerTemplate{i}")) {
                let has = s.item_data.last() == Some(&PLAYERTEMPLATE_OBSERVER);
                if slot.is_ai() && has {
                    s.items.pop();
                    s.item_data.pop();
                } else if !slot.is_ai() && !has && !s.item_data.is_empty() {
                    s.items.push(observer_label.clone());
                    s.item_data.push(PLAYERTEMPLATE_OBSERVER);
                }
            }
            pick(
                o,
                &format!("ComboBoxPlayerTemplate{i}"),
                slot.player_template,
            );
            pick(o, &format!("ComboBoxTeam{i}"), slot.team_number);
            // An observer's colour and team stay random (`PopulateColorComboBox`
            // and `PopulateTeamComboBox` with `isObserver`).
            if slot.player_template == PLAYERTEMPLATE_OBSERVER {
                for name in [format!("ComboBoxColor{i}"), format!("ComboBoxTeam{i}")] {
                    if let Some(s) = o.state_of(&name) {
                        s.disabled = true;
                    }
                }
            }
            o.hide(
                &format!("ButtonAccept{i}"),
                !(slot.is_human() && slot.is_accepted),
            );
        }
        // `updateGameOptions`; only the host may touch them.
        if let Some(s) = o.state_of("ComboBoxStartingCash") {
            s.selected = s.item_data.iter().position(|&d| d == cash);
            s.disabled = !host;
        }
        if let Some(s) = o.state_of("CheckboxLimitSuperweapons") {
            s.checked = limited;
            s.disabled = !host;
        }
        if let Some(s) = o.state_of("TextEntryMapDisplay") {
            s.text = Some(label);
        }
        if let Some(s) = o.state_of("MapWindow") {
            s.picture = preview;
            s.map_preview = Some(map_preview.clone());
        }
        if let Some(s) = o.state_of("ButtonStart") {
            s.text = Some(start_text);
        }
        Setup::position_start_spots(o, map.as_ref(), "MapWindow");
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
        set_chat(o, "ListboxChatWindowLanGame", chat);
    }
}
