// Based on EA's GameClient/GUI/GUICallbacks/Menus/LanGameOptionsMenu.cpp
// (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The game options menu's lobby work (`LanGameOptionsMenu.cpp`): its init,
//! the slot and map choices a player makes, and the host's Start button.

use iron_dunes_formats::game_info::{SlotState, MAX_SLOTS, PLAYERTEMPLATE_OBSERVER};

use super::{LanApi, LanEvent, LanMenu, SystemMessage};
use crate::lan::game_info::{slot_set_map_availability, slot_set_state};
use crate::lan::message::ChatType;

impl LanApi {
    /// `LanGameOptionsMenuInit`'s lobby work.
    pub(super) fn game_options_menu_init(&mut self, now: u32) {
        if self
            .my_game()
            .is_some_and(|game| game.is_game_in_progress())
        {
            // Back from a game: pop straight to the lobby.
            self.menu = LanMenu::Lobby;
            self.emit(LanEvent::MenuChange {
                menu: LanMenu::Lobby,
            });
            self.run_menu_init(LanMenu::Lobby, now);
            return;
        }
        self.button_pushed = false;
        if self.my_game().is_none() {
            return;
        }
        if self.am_i_host() {
            let prefs = self.config.prefs.clone();
            let cache = self.cache.take();
            {
                let game = self.cur_mut();
                game.slot_mut(0).color = prefs.color;
                game.slot_mut(0).set_player_template(prefs.player_template);
                game.slot_mut(0).nat_behavior = iron_dunes_formats::game_info::FIREWALL_TYPE_SIMPLE;
                game.set_map(&prefs.map, cache.as_deref());
                game.info.starting_cash = prefs.starting_cash;
                game.info.superweapon_restriction = u16::from(prefs.superweapon_restricted);
                let mut lower = prefs.map.clone();
                lower.make_ascii_lowercase();
                if let Some(md) = cache.as_deref().and_then(|c| c.find_map(&lower)) {
                    slot_set_map_availability(game.slot_mut(0), true);
                    game.set_map_crc(md.crc, cache.as_deref());
                    game.set_map_size(md.file_size, cache.as_deref());
                    game.adjust_slots_for_map(cache.as_deref());
                }
            }
            self.cache = cache;
            self.emit(LanEvent::SlotListChanged);
            self.emit(LanEvent::GameOptionsChanged);
        } else {
            let cache = self.cache.take();
            {
                let game = self.cur_mut();
                let crc = game.info.map_crc;
                let size = game.info.map_size;
                game.set_map_crc(crc, cache.as_deref());
                game.set_map_size(size, cache.as_deref());
            }
            self.cache = cache;
            self.request_has_map();
            self.emit(LanEvent::SlotListChanged);
            self.emit(LanEvent::GameOptionsChanged);
        }
    }

    /// `handleColorSelection` for slot `index`.
    pub fn select_color(&mut self, index: usize, color: i32, now: u32) {
        let num_colors = self.config.game.limits.num_colors;
        let Some(game) = self.my_game_mut() else {
            return;
        };
        if index >= MAX_SLOTS || color == game.slot(index).color {
            return;
        }
        if color >= -1
            && color < num_colors
            && color != -1
            && (0..MAX_SLOTS).any(|i| i != index && game.slot(i).color == color)
        {
            return;
        }
        game.slot_mut(index).color = color;
        if game.am_i_host() {
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        } else {
            if !game.is_local_player(index) {
                return;
            }
            self.request_game_options(format!("Color={color}").as_bytes(), true, 0, now);
        }
    }

    /// `handlePlayerTemplateSelection` for slot `index`.
    pub fn select_player_template(&mut self, index: usize, player_template: i32, now: u32) {
        let Some(game) = self.my_game() else { return };
        if index >= MAX_SLOTS || player_template == game.slot(index).player_template {
            return;
        }
        let old = game.slot(index).player_template;
        let game = self.cur_mut();
        game.slot_mut(index).set_player_template(player_template);
        if old == PLAYERTEMPLATE_OBSERVER || player_template == PLAYERTEMPLATE_OBSERVER {
            game.slot_mut(index).start_pos = -1;
        }
        self.reset_accepted_current();
        if self.cur().am_i_host() {
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        } else {
            self.request_game_options(
                format!("PlayerTemplate={player_template}").as_bytes(),
                true,
                0,
                now,
            );
        }
    }

    /// `handleStartPositionSelection` for slot `index`.
    pub fn select_start_position(&mut self, index: usize, start_pos: i32, now: u32) {
        let Some(game) = self.my_game_mut() else {
            return;
        };
        if index >= MAX_SLOTS || start_pos == game.slot(index).start_pos {
            return;
        }
        if start_pos >= 0
            && (0..MAX_SLOTS).any(|i| i != index && game.slot(i).start_pos == start_pos)
        {
            return;
        }
        game.slot_mut(index).start_pos = start_pos;
        if game.am_i_host() {
            self.reset_accepted_current();
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        } else {
            let pos = game.slot(index).start_pos;
            self.request_game_options(format!("StartPos={pos}").as_bytes(), true, 0, now);
        }
    }

    /// `handleTeamSelection` for slot `index`.
    pub fn select_team(&mut self, index: usize, team: i32, now: u32) {
        let Some(game) = self.my_game_mut() else {
            return;
        };
        if index >= MAX_SLOTS || team == game.slot(index).team_number {
            return;
        }
        game.slot_mut(index).team_number = team;
        self.reset_accepted_current();
        if self.cur().am_i_host() {
            self.reset_accepted_current();
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        } else {
            self.request_game_options(format!("Team={team}").as_bytes(), true, 0, now);
        }
    }

    /// `LanMapSelectMenuSystem`'s `ButtonOK` (`LanMapSelectMenu.cpp:358-405`)
    /// and the `PostToLanGameOptions(SEND_GAME_OPTS)` it ends with
    /// (`LanGameOptionsMenu.cpp:1385-1406`): the host's game takes `map`,
    /// and when the map cache knows it, the host's has-map flag, its CRC and
    /// size, cleared start spots and slots opened or closed to its player
    /// count. Then every acceptance is withdrawn, every start spot cleared
    /// and the options broadcast. Only the host has the map select.
    pub fn select_map(&mut self, map: &[u8], now: u32) {
        if !self.am_i_host() {
            return;
        }
        let cache = self.cache.take();
        {
            let game = self.cur_mut();
            game.set_map(map, cache.as_deref());
            let lower = map.to_ascii_lowercase();
            if let Some(md) = cache.as_deref().and_then(|c| c.find_map(&lower)) {
                slot_set_map_availability(game.slot_mut(0), true);
                game.set_map_crc(md.crc, cache.as_deref());
                game.set_map_size(md.file_size, cache.as_deref());
                game.reset_start_spots();
                game.adjust_slots_for_map(cache.as_deref());
            }
        }
        self.cache = cache;
        self.reset_accepted_current();
        self.emit(LanEvent::GameOptionsChanged);
        self.emit(LanEvent::SlotListChanged);
        self.cur_mut().reset_start_spots();
        let options = self.generate_game_options_string();
        self.request_game_options(&options, true, 0, now);
    }

    /// `LanGameOptionsMenuSystem`'s `GCM_SELECTED` on `ComboBoxPlayer{index}`
    /// (`LanGameOptionsMenu.cpp:1165-1196`): the host opens, closes or puts
    /// a computer in another slot. A human there is removed
    /// (`OnPlayerLeave`, which re-sends the options); otherwise a change to
    /// or from a computer withdraws every acceptance, and the options go
    /// out. `SLOT_PLAYER` is not a choice.
    pub fn select_slot_state(&mut self, index: usize, state: SlotState, now: u32) {
        let labels = self.config.game.labels.clone();
        let Some(game) = self.my_game_mut() else {
            return;
        };
        if !game.am_i_host()
            || index >= MAX_SLOTS
            || index as i32 == game.local_slot_num()
            || state == SlotState::Player
        {
            return;
        }
        let current = game.slot(index).state;
        if current == SlotState::Player {
            let name = game.slot(index).name.clone();
            slot_set_state(game.slot_mut(index), state, &[], 0, &labels);
            self.reset_accepted_current();
            self.on_player_leave(&name, now);
        } else if current != state {
            let was_ai = game.slot(index).is_ai();
            slot_set_state(game.slot_mut(index), state, &[], 0, &labels);
            let is_ai = game.slot(index).is_ai();
            if was_ai || is_ai {
                self.reset_accepted_current();
            }
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        }
    }

    /// `handleStartingCashSelection` (`LanGameOptionsMenu.cpp:614-638`):
    /// `ComboBoxStartingCash`'s row, whose item data is the amount, becomes
    /// the game's starting cash and every acceptance is withdrawn; the host
    /// then broadcasts the options. Only the host's combo box is enabled
    /// (`LanGameOptionsMenuInit` disables the others'), and, as in retail,
    /// a joiner's local change is not sent.
    pub fn select_starting_cash(&mut self, starting_cash: u32, now: u32) {
        if self.my_game().is_none() {
            return;
        }
        self.cur_mut().info.starting_cash = starting_cash;
        self.reset_accepted_current();
        if self.cur().am_i_host() {
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        }
    }

    /// `handleLimitSuperweaponsClick` (`LanGameOptionsMenu.cpp:640-668`):
    /// `CheckboxLimitSuperweapons` checked is restriction 1, unchecked 0
    /// (the GUI offers only those, though the option holds any number);
    /// every acceptance is withdrawn and the host broadcasts the options.
    pub fn select_superweapon_restriction(&mut self, limited: bool, now: u32) {
        if self.my_game().is_none() {
            return;
        }
        self.cur_mut().info.superweapon_restriction = u16::from(limited);
        self.reset_accepted_current();
        if self.cur().am_i_host() {
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        }
    }

    /// `StartPressed`: the host's start button. Joiners press accept, which
    /// is [`LanApi::request_accept`].
    pub fn start_pressed(&mut self, now: u32) {
        if self.current_game.is_none() {
            return;
        }
        self.cur_mut().slot_mut(0).is_accepted = true;
        let is_host = self.am_i_host();
        let local_ip = self.local_ip;
        let system = |api: &mut Self, message: SystemMessage| {
            api.on_chat(
                "SYSTEM".encode_utf16().collect(),
                local_ip,
                None,
                ChatType::System,
                Some(message),
            );
        };

        // Not in retail: refuse while any human did not join with our
        // build and content checksums (see `LanConfig::check_crcs`).
        if self.config.check_crcs && is_host {
            let game = self.cur();
            let unmatched =
                (0..MAX_SLOTS).find(|i| game.slot(*i).is_human() && !game.lan_slots[*i].crcs_match);
            if let Some(i) = unmatched {
                let name = game.slot(i).name.clone();
                system(self, SystemMessage::ChecksumMismatch { name });
                return;
            }
        }

        let game = self.cur();
        let mut num_users = 0;
        let mut num_humans = 0;
        for slot in &game.info.slots {
            if slot.is_occupied() && slot.player_template != PLAYERTEMPLATE_OBSERVER {
                if slot.is_human() {
                    num_humans += 1;
                }
                num_users += 1;
            }
        }
        let md = self.cache().and_then(|c| c.find_map(&game.info.map));
        if md.as_ref().is_none_or(|md| md.num_players < num_users) {
            if is_host {
                let max = md.map_or(0, |md| md.num_players);
                system(self, SystemMessage::TooManyPlayers { max });
            }
            return;
        }
        if self.config.net_min_players != 0 && num_humans == 0 {
            if is_host {
                system(self, SystemMessage::NeedHumanPlayers);
            }
            return;
        }
        if num_users < self.config.net_min_players {
            if is_host {
                system(self, SystemMessage::NeedMorePlayers { count: num_users });
            }
            return;
        }
        let mut num_random = 0;
        let mut teams = std::collections::BTreeSet::new();
        for slot in &self.cur().info.slots {
            if slot.is_occupied() && slot.player_template != PLAYERTEMPLATE_OBSERVER {
                if slot.team_number >= 0 {
                    teams.insert(slot.team_number);
                } else {
                    num_random += 1;
                }
            }
        }
        let num_sides = num_random + teams.len() as i32;
        if num_sides < self.config.net_min_players {
            if is_host {
                system(self, SystemMessage::NeedMoreTeams);
            }
            return;
        }
        if num_sides < 2 {
            system(self, SystemMessage::SandboxMode);
        }

        let map = self.cur().info.map.clone();
        let will_transfer = self.would_map_transfer(&map);
        let mut is_ready = true;
        let mut all_have_map = true;
        for i in 0..MAX_SLOTS {
            let slot = self.cur().slot(i);
            if slot.is_human() && !slot.is_accepted {
                is_ready = false;
                if !will_transfer && !slot.has_map {
                    let name = slot.name.clone();
                    system(
                        self,
                        SystemMessage::PlayerNoMap {
                            name,
                            will_transfer,
                        },
                    );
                    all_have_map = false;
                }
            }
        }
        if is_ready {
            let labels = self.config.game.labels.clone();
            let game = self.cur_mut();
            for i in 0..MAX_SLOTS {
                if game.slot(i).state == SlotState::Open {
                    slot_set_state(game.slot_mut(i), SlotState::Closed, &[], 0, &labels);
                }
            }
            let seconds = self.config.start_countdown_seconds;
            if seconds != 0 {
                self.request_game_start_timer(seconds, now);
            } else {
                self.request_game_start(now);
            }
        } else if all_have_map {
            system(self, SystemMessage::NotifiedStartIntent);
            self.request_accept();
        }
    }
}
