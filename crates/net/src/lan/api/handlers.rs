// Based on EA's GameNetwork/LANAPIhandlers.cpp (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The lobby's message handlers (`LANAPIhandlers.cpp`): one `handle_*`
//! per incoming [`LanMessageType`], which [`LanApi::update`] dispatches.

use oxide_hour_formats::game_info::{GameSlot, SlotState, MAX_SLOTS, PLAYERTEMPLATE_OBSERVER};

use super::{
    read_capabilities, read_host_checksums, widen, write_host_checksums, GameId, LanApi, LanEvent,
    PendingAction, SystemMessage,
};
use crate::lan::game_info::{
    slot_set_state, slot_un_accept, LanGameInfo, LanPlayer, LanSlotExtra, NETWORK_BASE_PORT_NUMBER,
};
use crate::lan::message::{
    c_str, strncpy, ChatType, GameInfoBody, GameJoined, GameNotJoined, LanMessage, LanMessageType,
    ReturnType, LAN_MAX_OPTIONS_LENGTH, MAX_SERIAL_LENGTH,
};
use crate::profile::Capabilities;

impl LanApi {
    pub(super) fn handle_request_locations(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if self.in_lobby {
            let mut reply = LanMessage::new(LanMessageType::LobbyAnnounce);
            self.fill_in_lan_message(&mut reply);
            self.send_message(&reply, 0);
            self.last_resend_time = now;
        } else if self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
            let mut reply = LanMessage::new(LanMessageType::GameAnnounce);
            self.fill_in_lan_message(&mut reply);
            let mut body = GameInfoBody::zeroed();
            strncpy(
                &mut body.options,
                &self.generate_game_options_string(),
                LAN_MAX_OPTIONS_LENGTH,
            );
            body.game_name = Self::game_name_field(&self.cur().name);
            body.in_progress = self.cur().is_game_in_progress();
            reply.set_game_info(&body);
            self.send_message(&reply, 0);
        }
        self.refresh_player(
            sender,
            msg.name_str().to_vec(),
            widen(c_str(&msg.host_name)),
            widen(c_str(&msg.user_name)),
            now,
        );
    }

    fn lookup_or_add_game(&mut self, name: &[u16], now: u32) -> GameId {
        match self.lookup_game(name) {
            Some(id) => id,
            None => {
                let mut game = LanGameInfo::new(self.local_ip, now, self.config.game.clone());
                game.name = name.to_vec();
                self.add_game(game)
            }
        }
    }

    pub(super) fn handle_game_announce(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if sender == self.local_ip || self.my_game().is_some_and(|g| g.is_game_in_progress()) {
            return;
        }
        let body = msg.game_info();
        let name = c_str(&body.game_name).to_vec();
        let options = c_str(&body.options).to_vec();
        if sender == self.direct_connect_remote_ip {
            if self.current_game.is_none() {
                let id = self.lookup_or_add_game(&name, now);
                let success = self.parse_game_options_string(id, &options, now);
                if let Some(game) = self.game_mut(id) {
                    game.set_game_in_progress(body.in_progress);
                    game.is_direct_connect = body.is_direct_connect;
                    game.last_heard = now;
                }
                if !success {
                    self.remove_game(id);
                    return;
                }
                let ip = self.direct_connect_remote_ip;
                self.request_game_join(Some(id), ip, now);
            }
        } else {
            let id = self.lookup_or_add_game(&name, now);
            let success = self.parse_game_options_string(id, &options, now);
            if let Some(game) = self.game_mut(id) {
                game.set_game_in_progress(body.in_progress);
                game.is_direct_connect = body.is_direct_connect;
                game.last_heard = now;
            }
            if !success {
                self.remove_game(id);
            }
            self.on_game_list();
        }
    }

    pub(super) fn handle_lobby_announce(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        self.refresh_player(
            sender,
            msg.name_str().to_vec(),
            widen(c_str(&msg.host_name)),
            widen(c_str(&msg.user_name)),
            now,
        );
    }

    pub(super) fn handle_request_game_info(&mut self, sender: u32) {
        let Some(game) = self.my_game() else { return };
        if game.ip(0) == self.local_ip || (game.is_game_in_progress() && self.is_packet_router) {
            let mut reply = LanMessage::new(LanMessageType::GameAnnounce);
            self.fill_in_lan_message(&mut reply);
            let game = self.cur();
            let mut body = GameInfoBody::zeroed();
            strncpy(
                &mut body.options,
                &game.to_ascii_string(),
                LAN_MAX_OPTIONS_LENGTH,
            );
            body.game_name = Self::game_name_field(&game.name);
            body.in_progress = game.is_game_in_progress();
            body.is_direct_connect = game.is_direct_connect;
            reply.set_game_info(&body);
            self.send_message(&reply, sender);
        }
    }

    fn deny(&self, reply: &mut LanMessage, reason: ReturnType, sender: u32, game_name: [u16; 17]) {
        reply.message_type = LanMessageType::JoinDeny as u32;
        reply.set_game_not_joined(&GameNotJoined {
            game_name,
            game_ip: self.local_ip,
            player_ip: sender,
            reason: reason as u32,
        });
        if reason == ReturnType::CrcMismatch {
            write_host_checksums(reply, self.config.exe_crc, self.config.ini_crc);
        }
    }

    pub(super) fn handle_request_join(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        let mut response_ip = sender;
        let join = msg.game_to_join();
        if join.game_ip != self.local_ip {
            return;
        }
        let mut reply = LanMessage::new(LanMessageType::JoinDeny);
        self.fill_in_lan_message(&mut reply);
        // Deny messages other than "full" leave gameName unset in retail.
        let unset_name = [0u16; 17];
        if !self.in_lobby && self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
            if self.cur().is_game_in_progress() {
                self.deny(&mut reply, ReturnType::GameStarted, sender, unset_name);
            } else {
                let mut can_join = true;
                // A joiner without a capability block is a retail peer: its
                // checksums are retail's own and never equal ours, and its
                // game plays the Retail profile, which needs no check.
                let retail_joiner = read_capabilities(msg).is_none();
                let crcs_match = retail_joiner
                    || (join.ini_crc == self.config.ini_crc && join.exe_crc == self.config.exe_crc);
                // The CRC check retail 1.04 ships commented out
                // (`LANAPIhandlers.cpp:238-249`), enabled by `check_crcs`
                // between port peers.
                if self.config.check_crcs && !crcs_match {
                    self.deny(&mut reply, ReturnType::CrcMismatch, sender, unset_name);
                    can_join = false;
                }
                let joiner_serial = c_str(&join.serial);
                // Check for a duplicate serial.
                for player in 0..MAX_SLOTS {
                    if !can_join {
                        break;
                    }
                    let slot = self.cur().slot(player);
                    let serial: Vec<u8> = if player == 0 {
                        self.config.serial.clone()
                    } else if slot.is_human() {
                        let serial = self.cur().lan_slots[player].serial.clone();
                        if serial.is_empty() {
                            b"<Munkee>".to_vec()
                        } else {
                            serial
                        }
                    } else {
                        Vec::new()
                    };
                    if !serial.is_empty() {
                        // `strncmp(s, serial, g_maxSerialLength) == 0`.
                        let ours = c_str(&serial[..serial.len().min(MAX_SERIAL_LENGTH)]);
                        let theirs = &joiner_serial[..joiner_serial.len().min(MAX_SERIAL_LENGTH)];
                        if ours == theirs {
                            self.deny(&mut reply, ReturnType::SerialDupe, sender, unset_name);
                            can_join = false;
                        }
                    }
                }
                // Duplicate names (case-sensitive `compare`).
                for player in 0..MAX_SLOTS {
                    if !can_join {
                        break;
                    }
                    let slot = self.cur().slot(player);
                    if slot.is_human() && slot.name == msg.name_str() {
                        self.deny(&mut reply, ReturnType::DuplicateName, sender, unset_name);
                        can_join = false;
                    }
                }
                // Room: non-observer occupied slots against the map's spots.
                let num_players = (0..MAX_SLOTS)
                    .filter(|p| {
                        let slot = self.cur().slot(*p);
                        slot.is_occupied() && slot.player_template != PLAYERTEMPLATE_OBSERVER
                    })
                    .count() as i32;
                let map = self.cur().info.map.clone();
                let num_starting_spots = self
                    .cache()
                    .and_then(|c| c.find_map(&map))
                    .map_or(MAX_SLOTS as i32, |md| md.num_players);
                let mut joined = false;
                if num_players < num_starting_spots && can_join {
                    if let Some(player) =
                        (0..MAX_SLOTS).find(|p| self.cur().slot(*p).state == SlotState::Open)
                    {
                        reply.message_type = LanMessageType::JoinAccept as u32;
                        let name = msg.name_str().to_vec();
                        reply.set_game_joined(&GameJoined {
                            game_name: Self::game_name_field(&self.cur().name),
                            game_ip: self.local_ip,
                            player_ip: sender,
                            slot_position: player as i32,
                        });
                        let mut slot = GameSlot::default();
                        slot_set_state(
                            &mut slot,
                            SlotState::Player,
                            &name,
                            0,
                            &self.config.game.labels,
                        );
                        slot.ip = sender;
                        slot.port = NETWORK_BASE_PORT_NUMBER;
                        let extra = LanSlotExtra {
                            last_heard: now,
                            serial: joiner_serial.to_vec(),
                            crcs_match,
                            capabilities: read_capabilities(msg).map_or(0, |c| c.0),
                            ..LanSlotExtra::default()
                        };
                        self.cur_mut().set_slot(player, slot, extra);
                        self.on_player_join(player as i32, name, now);
                        response_ip = 0;
                        joined = true;
                    }
                }
                if can_join && !joined {
                    let game_name = Self::game_name_field(&self.cur().name);
                    self.deny(&mut reply, ReturnType::GameFull, sender, game_name);
                }
            }
        } else {
            self.deny(&mut reply, ReturnType::GameGone, sender, unset_name);
        }
        self.send_message(&reply, response_ip);
        let options = self.generate_game_options_string();
        self.request_game_options(&options, true, 0, now);
    }

    pub(super) fn handle_join_accept(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        let joined = msg.game_joined();
        if joined.player_ip != self.local_ip || self.pending_action != PendingAction::Join {
            return;
        }
        self.current_game = self.lookup_game(c_str(&joined.game_name));
        if self.current_game.is_none() {
            self.on_game_join(ReturnType::Unknown, now);
        } else {
            self.in_lobby = false;
            let name = self.name.clone();
            let (local_ip, labels) = (self.local_ip, self.config.game.labels.clone());
            let mut extra = LanSlotExtra::default();
            extra.set_login_ascii(&self.user_name);
            extra.set_host_ascii(&self.host_name);
            let cache = self.cache.take();
            {
                let game = self.cur_mut();
                let options = game.to_ascii_string();
                game.enter_game(now);
                game.parse_ascii_string(&options, cache.as_deref());
                let mut slot = GameSlot::default();
                slot_set_state(&mut slot, SlotState::Player, &name, 0, &labels);
                slot.ip = local_ip;
                slot.port = NETWORK_BASE_PORT_NUMBER;
                if (0..MAX_SLOTS as i32).contains(&joined.slot_position) {
                    game.set_slot(joined.slot_position as usize, slot, extra);
                }
                game.lan_slots[0].set_host_ascii(c_str(&msg.host_name));
                game.lan_slots[0].set_login_ascii(c_str(&msg.user_name));
            }
            self.cache = cache;
            // Retail stores "RemoteIP0" in the preferences here.
            let _ = sender;
            self.on_game_join(ReturnType::Ok, now);
        }
        self.pending_action = PendingAction::None;
        self.expiration = 0;
    }

    pub(super) fn handle_join_deny(&mut self, msg: &LanMessage, now: u32) {
        if msg.game_joined().player_ip == self.local_ip
            && self.pending_action == PendingAction::Join
        {
            let reason = ReturnType::from_u32(msg.game_not_joined().reason);
            self.on_game_join(reason, now);
            self.pending_action = PendingAction::None;
            self.expiration = 0;
            // Not in retail: say which checksum the host refused.
            if reason == ReturnType::CrcMismatch {
                if let Some((exe_crc, ini_crc)) = read_host_checksums(msg) {
                    self.emit(LanEvent::System(SystemMessage::JoinChecksumMismatch {
                        build: exe_crc != self.config.exe_crc,
                        content: ini_crc != self.config.ini_crc,
                    }));
                }
            }
        }
    }

    pub(super) fn handle_request_game_leave(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if !self.in_lobby && self.my_game().is_some_and(|g| !g.is_game_in_progress()) {
            let Some(player) = (0..MAX_SLOTS).find(|p| self.cur().ip(*p) == sender) else {
                return;
            };
            if player == 0 {
                self.on_host_leave();
                if let Some(id) = self.current_game {
                    self.remove_game(id);
                }
                self.current_game = None;
                let (ip, name) = (self.local_ip, self.name.clone());
                let (host, login) = (widen(&self.host_name), widen(&self.user_name));
                // Retail re-adds itself without calling OnNameChange.
                let position = self.lobby_players.iter().position(|p| p.ip == ip);
                let mut me = match position {
                    Some(position) => self.lobby_players.remove(position),
                    None => LanPlayer {
                        ip,
                        ..LanPlayer::default()
                    },
                };
                me.name = name;
                me.host = host;
                me.login = login;
                me.last_heard = now;
                self.add_player(me);
            } else {
                let labels = self.config.game.labels.clone();
                if self.am_i_host() {
                    let mut slot = GameSlot::default();
                    slot_set_state(&mut slot, SlotState::Open, &[], 0, &labels);
                    self.cur_mut()
                        .set_slot(player, slot, LanSlotExtra::default());
                }
                self.on_player_leave(msg.name_str(), now);
                if self.current_game.is_none() {
                    return;
                }
                slot_set_state(
                    self.cur_mut().slot_mut(player),
                    SlotState::Open,
                    &[],
                    0,
                    &labels,
                );
                self.reset_accepted_current();
                let options = self.generate_game_options_string();
                self.request_game_options(&options, false, sender, now);
            }
        } else if self.in_lobby {
            let name = c_str(&msg.game_to_leave().game_name).to_vec();
            if let Some(id) = self.lookup_game(&name) {
                self.remove_game(id);
                self.on_game_list();
            }
        }
    }

    pub(super) fn handle_request_lobby_leave(&mut self, sender: u32) {
        if self.in_lobby {
            if let Some(position) = self.lobby_players.iter().position(|p| p.ip == sender) {
                self.lobby_players.remove(position);
                self.on_player_list();
            }
        }
    }

    fn sender_in_current_game(&self, sender: u32) -> bool {
        self.my_game()
            .is_some_and(|g| (0..MAX_SLOTS).any(|p| g.ip(p) == sender))
    }

    pub(super) fn handle_set_accept(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if !self.in_lobby
            && self.my_game().is_some_and(|g| !g.is_game_in_progress())
            && self.sender_in_current_game(sender)
        {
            self.on_accept(sender, msg.accept().is_accepted, now);
        }
    }

    pub(super) fn handle_has_map(&mut self, msg: &LanMessage, sender: u32) {
        if self.in_lobby || self.current_game.is_none() {
            return;
        }
        let map = self.cur().info.map.clone();
        let status = msg.map_status();
        if self.map_name_crc(&map) != status.map_crc {
            return;
        }
        if self.sender_in_current_game(sender) {
            self.on_has_map(sender, status.has_map);
        }
    }

    pub(super) fn handle_chat(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        let chat = msg.chat();
        let text = c_str(&chat.message).to_vec();
        let chat_type = ChatType::from_u32(chat.chat_type);
        if self.in_lobby {
            if let Some(position) = self.lobby_players.iter().position(|p| p.ip == sender) {
                let (name, ip) = {
                    let p = &self.lobby_players[position];
                    (p.name.clone(), p.ip)
                };
                self.on_chat(name, ip, Some(text), chat_type, None);
                self.lobby_players[position].last_heard = now;
            }
        } else {
            if self.lookup_game(c_str(&chat.game_name)) != self.current_game {
                return;
            }
            if let Some(game) = self.my_game() {
                if let Some(p) = (0..MAX_SLOTS).find(|p| game.ip(*p) == sender) {
                    let ip = game.ip(p);
                    self.on_chat(msg.name_str().to_vec(), ip, Some(text), chat_type, None);
                }
            }
        }
    }

    fn host_may_start(&self, sender: u32) -> bool {
        !self.in_lobby
            && self
                .my_game()
                .is_some_and(|g| g.ip(0) == sender && !g.is_game_in_progress())
    }

    pub(super) fn handle_game_start(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if self.host_may_start(sender) {
            // Not in retail: what the host found every human shares, never
            // more than we advertised ourselves.
            let announced = read_capabilities(msg).unwrap_or_default();
            self.game_capabilities = Capabilities(announced.0 & self.capabilities.0);
            self.on_game_start(now);
        }
    }

    pub(super) fn handle_game_start_timer(&mut self, msg: &LanMessage, sender: u32) {
        if self.host_may_start(sender) {
            self.on_game_start_timer(msg.start_timer().seconds);
        }
    }

    pub(super) fn handle_game_options(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if self.in_lobby || !self.my_game().is_some_and(|g| !g.is_game_in_progress()) {
            return;
        }
        if let Some(player) = (0..MAX_SLOTS).find(|p| self.cur().ip(*p) == sender) {
            let options = c_str(&msg.game_options().options).to_vec();
            self.on_game_options(sender, player, &options, now);
        }
    }

    pub(super) fn handle_in_active(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        if self.in_lobby || self.my_game().is_none_or(|g| g.is_game_in_progress()) {
            return;
        }
        if !self.cur().am_i_host() {
            return;
        }
        let slot_num = self.cur().slot_num(msg.name_str());
        if slot_num < 0 {
            return;
        }
        let slot_num = slot_num as usize;
        if sender != self.cur().ip(slot_num) || sender == self.local_ip {
            return;
        }
        if self.game_start_time != 0 {
            return;
        }
        slot_un_accept(self.cur_mut().slot_mut(slot_num));
        let options = self.generate_game_options_string();
        self.request_game_options(&options, false, 0, now);
        self.emit(LanEvent::SlotListChanged);
    }
}
