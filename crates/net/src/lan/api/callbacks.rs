// Based on EA's GameNetwork/LANAPICallbacks.cpp (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The lobby's `On*` callbacks (`LANAPICallbacks.cpp`): the lobby
//! decisions retail mixes with GUI work. The GUI half becomes
//! [`LanEvent`]s.

use iron_dunes_formats::game_info::{MAX_SLOTS, PLAYERTEMPLATE_MIN, PLAYERTEMPLATE_OBSERVER};

use super::{
    after_separator, c_atoi, split_key, LanApi, LanEvent, LanGameStart, SystemMessage,
    FIREWALL_TYPE_DESTINATION_PORT_DELTA,
};
use crate::lan::game_info::{slot_set_map_availability, slot_un_accept, NETWORK_BASE_PORT_NUMBER};
use crate::lan::message::{ChatType, ReturnType};
use crate::profile::{NetProfile, CAP_ENHANCED_NET};

impl LanApi {
    pub(super) fn on_accept(&mut self, ip: u32, status: bool, now: u32) {
        if self.am_i_host() {
            let found = (0..MAX_SLOTS).find(|i| self.cur().ip(*i) == ip);
            if let Some(i) = found {
                let slot = self.cur_mut().slot_mut(i);
                if status {
                    slot.is_accepted = true;
                } else {
                    slot_un_accept(slot);
                }
                let options = self.generate_game_options_string();
                self.request_game_options(&options, false, 0, now);
                self.emit(LanEvent::SlotListChanged);
            }
        } else if self.cur().ip(0) == ip {
            let local_ip = self.local_ip;
            self.on_chat(
                "SYSTEM".encode_utf16().collect(),
                local_ip,
                None,
                ChatType::System,
                Some(SystemMessage::HostWantsToStart),
            );
        }
        self.emit(LanEvent::Accept {
            ip,
            accepted: status,
        });
    }

    pub(super) fn on_has_map(&mut self, ip: u32, status: bool) {
        if !self.am_i_host() {
            return;
        }
        let Some(i) = (0..MAX_SLOTS).find(|i| self.cur().ip(*i) == ip) else {
            return;
        };
        slot_set_map_availability(self.cur_mut().slot_mut(i), status);
        if !status {
            let map = self.cur().info.map.clone();
            let will_transfer = self.would_map_transfer(&map);
            let name = self.cur().slot(i).name.clone();
            let local_ip = self.local_ip;
            self.on_chat(
                "SYSTEM".encode_utf16().collect(),
                local_ip,
                None,
                ChatType::System,
                Some(SystemMessage::PlayerNoMap {
                    name,
                    will_transfer,
                }),
            );
        }
        self.emit(LanEvent::HasMap {
            ip,
            has_map: status,
        });
        self.emit(LanEvent::SlotListChanged);
    }

    pub(super) fn on_game_start_timer(&mut self, seconds: i32) {
        self.emit(LanEvent::GameStartTimer { seconds });
        let local_ip = self.local_ip;
        self.on_chat(
            "SYSTEM".encode_utf16().collect(),
            local_ip,
            None,
            ChatType::System,
            Some(SystemMessage::GameStartTimer { seconds }),
        );
    }

    pub(super) fn on_game_start(&mut self, now: u32) {
        if self.current_game.is_none() {
            return;
        }
        // Retail saves PlayerTemplate, Color and (host) Map preferences here.
        self.is_in_lan_menu = false;
        let map = self.cur().info.map.clone();
        let have_map = match self.cache() {
            Some(cache) => cache.find_map(&map).is_some(),
            None => true,
        };
        if !have_map {
            let name = self.name.clone();
            self.on_player_leave(&name, now);
            if let Some(id) = self.current_game {
                self.remove_game(id);
            }
            self.current_game = None;
            self.in_lobby = true;
            self.on_chat(
                Vec::new(),
                0,
                None,
                ChatType::System,
                Some(SystemMessage::CouldNotTransferMap),
            );
            return;
        }
        self.cur_mut().start_game(0);
        let game = self.cur();
        let start = LanGameStart {
            game: game.info.clone(),
            options: game.to_ascii_string(),
            local_slot: game.local_slot_num(),
            local_ip: self.local_ip,
            local_port: NETWORK_BASE_PORT_NUMBER,
            seed: game.info.seed,
            capabilities: self.game_capabilities,
            net_profile: if self.game_capabilities.has(CAP_ENHANCED_NET) {
                NetProfile::Enhanced
            } else {
                NetProfile::Retail
            },
        };
        self.emit(LanEvent::GameStart(Box::new(start)));
    }

    pub(super) fn on_game_options(&mut self, ip: u32, slot_index: usize, options: &[u8], now: u32) {
        if self.current_game.is_none() || self.cur().ip(slot_index) != ip {
            return;
        }
        if self.cur().is_game_in_progress() {
            return;
        }
        if slot_index == 0 && !self.cur().am_i_host() {
            let id = self.current_game.expect("current game");
            self.cur_mut().last_heard = now;
            let old_options = self.cur().to_ascii_string();
            if self.parse_game_options_string(id, options, now) {
                self.emit(LanEvent::SlotListChanged);
                self.emit(LanEvent::GameOptionsChanged);
            }
            let local_ip = self.local_ip;
            let booted = !self
                .my_game()
                .is_some_and(|g| (1..MAX_SLOTS).any(|p| g.ip(p) == local_ip));
            if booted {
                self.parse_game_options_string(id, &old_options, now);
                let name = self.name.clone();
                self.on_player_leave(&name, now);
            }
            return;
        }

        // User/host updates.
        let (key, rest) = split_key(options);
        if key == b"User" {
            self.cur_mut().lan_slots[slot_index].set_login_ascii(after_separator(rest));
            return;
        } else if key == b"Host" {
            self.cur_mut().lan_slots[slot_index].set_host_ascii(after_separator(rest));
            return;
        }

        // Player requests (side, color, etc).
        if !(self.am_i_host() && self.local_ip != ip) {
            return;
        }
        self.cur_mut().set_player_last_heard(slot_index, now);
        if options == b"HELLO" {
            return;
        }
        let val = c_atoi(after_separator(rest));
        let limits = self.config.game.limits;
        let mut change = false;
        let mut should_unaccept = false;
        let game = self.cur_mut();
        let template = game.slot(slot_index).player_template;
        if key == b"Color" {
            if val >= -1
                && val < limits.num_colors
                && val != game.slot(slot_index).color
                && template != PLAYERTEMPLATE_OBSERVER
            {
                let available = val == -1
                    || !(0..MAX_SLOTS).any(|i| i != slot_index && game.slot(i).color == val);
                if available {
                    game.slot_mut(slot_index).color = val;
                }
                change = true;
            }
        } else if key == b"PlayerTemplate" {
            if val >= PLAYERTEMPLATE_MIN && val < limits.player_template_count && val != template {
                let slot = game.slot_mut(slot_index);
                slot.set_player_template(val);
                if val == PLAYERTEMPLATE_OBSERVER {
                    slot.color = -1;
                    slot.start_pos = -1;
                    slot.team_number = -1;
                }
                change = true;
                should_unaccept = true;
            }
        } else if key == b"StartPos" && template != PLAYERTEMPLATE_OBSERVER {
            if val >= -1 && val < MAX_SLOTS as i32 && val != game.slot(slot_index).start_pos {
                let available = val == -1
                    || !(0..MAX_SLOTS).any(|i| i != slot_index && game.slot(i).start_pos == val);
                if available {
                    game.slot_mut(slot_index).start_pos = val;
                }
                change = true;
                should_unaccept = true;
            }
        } else if key == b"Team" {
            if val >= -1
                && val < (MAX_SLOTS / 2) as i32
                && val != game.slot(slot_index).team_number
                && template != PLAYERTEMPLATE_OBSERVER
            {
                game.slot_mut(slot_index).team_number = val;
                change = true;
                should_unaccept = true;
            }
        } else if key == b"NAT" {
            // FIREWALL_TYPE_SIMPLE ..= FIREWALL_TYPE_DESTINATION_PORT_DELTA.
            if (1..=FIREWALL_TYPE_DESTINATION_PORT_DELTA).contains(&val) {
                game.slot_mut(slot_index).nat_behavior = val;
                change = true;
            }
        }
        if change {
            if should_unaccept {
                self.reset_accepted_current();
            }
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
            self.emit(LanEvent::SlotListChanged);
        }
    }

    pub(super) fn on_player_join(&mut self, slot: i32, name: Vec<u16>, now: u32) {
        if self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
            self.reset_accepted_current();
            let options = self.generate_game_options_string();
            self.request_game_options(&options, true, 0, now);
        }
        self.emit(LanEvent::PlayerJoin { slot, name });
        self.emit(LanEvent::SlotListChanged);
    }

    pub(super) fn on_game_join(&mut self, result: ReturnType, now: u32) {
        self.emit(LanEvent::GameJoin { result });
        if result == ReturnType::Ok {
            self.button_pushed = true;
            self.shell_push_game_options();
            let prefs = self.config.prefs.clone();
            let requests = [
                format!("PlayerTemplate={}", prefs.player_template).into_bytes(),
                format!("Color={}", prefs.color).into_bytes(),
                [b"User=".as_slice(), &self.user_name].concat(),
                [b"Host=".as_slice(), &self.host_name].concat(),
                format!(
                    "NAT={}",
                    iron_dunes_formats::game_info::FIREWALL_TYPE_SIMPLE
                )
                .into_bytes(),
            ];
            for options in requests {
                self.request_game_options(&options, true, 0, now);
            }
        }
    }

    pub(super) fn on_host_leave(&mut self) {
        if self.in_lobby || self.current_game.is_none() {
            return;
        }
        self.emit(LanEvent::HostLeave);
        self.button_pushed = true;
        self.shell_pop_to_lobby();
    }

    pub(super) fn on_player_leave(&mut self, player: &[u16], now: u32) {
        if self.in_lobby || self.my_game().is_none_or(|g| g.is_game_in_progress()) {
            return;
        }
        if self.name == player {
            // We're leaving; retail saves preferences, then pops.
            self.button_pushed = true;
            self.shell_pop_to_lobby();
        } else {
            self.emit(LanEvent::PlayerLeave {
                name: player.to_vec(),
            });
            if self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
                // Force a new slot list send.
                self.last_resend_time = 0;
                self.emit(LanEvent::SlotListChanged);
                let options = self.generate_game_options_string();
                self.request_game_options(&options, true, 0, now);
            }
        }
    }

    pub(super) fn on_game_list(&mut self) {
        if self.in_lobby {
            self.emit(LanEvent::GameList);
        }
    }

    pub(super) fn on_game_create(&mut self, result: ReturnType) {
        self.emit(LanEvent::GameCreate { result });
        if result == ReturnType::Ok {
            self.button_pushed = true;
            self.shell_push_game_options();
            self.request_lobby_leave(false);
        }
    }

    pub(super) fn on_player_list(&mut self) {
        if self.in_lobby {
            self.emit(LanEvent::PlayerList);
        }
    }

    /// `OnNameChange` only refreshes the player list.
    pub(super) fn on_name_change(&mut self) {
        self.on_player_list();
    }

    /// `OnChat`. Either `message` is the chat text or `system` names the
    /// system text retail would fetch.
    pub(super) fn on_chat(
        &mut self,
        name: Vec<u16>,
        ip: u32,
        message: Option<Vec<u16>>,
        chat_type: ChatType,
        system: Option<SystemMessage>,
    ) {
        match system {
            Some(system) => self.emit(LanEvent::System(system)),
            None => self.emit(LanEvent::Chat {
                name,
                ip,
                message: message.unwrap_or_default(),
                chat_type,
            }),
        }
    }
}
