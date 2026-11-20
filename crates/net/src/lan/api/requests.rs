// Based on EA's GameNetwork/LANAPI.cpp (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The lobby's `Request*` methods (`LANAPI.cpp`): what the local player
//! asks of the other lobbies (join, leave, announce, accept, chat, start).

use iron_dunes_formats::game_info::{GameSlot, SlotState, MAX_SLOTS};

use super::{trim_wide, widen, write_capabilities, GameId, LanApi, PendingAction, SystemMessage};
use crate::lan::game_info::{
    real_map_path_to_portable_map_path, slot_set_state, LanGameInfo, LanSlotExtra,
    NETWORK_BASE_PORT_NUMBER,
};
use crate::lan::message::{
    c_str, strncpy, wcsncpy, Accept, Chat, ChatType, GameInfoBody, GameOptions, GameToJoin,
    GameToLeave, LanMessage, LanMessageType, MapStatus, PlayerInfo, ReturnType, StartTimer,
    LAN_GAME_NAME_LENGTH, LAN_MAX_CHAT_LENGTH, LAN_MAX_OPTIONS_LENGTH, LAN_PLAYER_NAME_LENGTH,
    MAX_SERIAL_LENGTH,
};
use crate::profile::Capabilities;

impl LanApi {
    /// `RequestLocations`.
    pub fn request_locations(&mut self) {
        let mut msg = LanMessage::new(LanMessageType::RequestLocations);
        self.fill_in_lan_message(&mut msg);
        self.send_message(&msg, 0);
    }

    /// `RequestGameJoin`.
    pub fn request_game_join(&mut self, game: Option<GameId>, ip: u32, now: u32) {
        if self.pending_action != PendingAction::None
            && self.pending_action != PendingAction::JoinDirectConnect
        {
            self.on_game_join(ReturnType::Busy, now);
            return;
        }
        let Some(game_ip) = game.and_then(|id| self.game(id)).map(|g| g.ip(0)) else {
            self.on_game_join(ReturnType::GameGone, now);
            return;
        };
        let mut msg = LanMessage::new(LanMessageType::RequestJoin);
        self.fill_in_lan_message(&mut msg);
        let mut serial = [0u8; MAX_SERIAL_LENGTH];
        strncpy(&mut serial, &self.config.serial, MAX_SERIAL_LENGTH);
        serial[MAX_SERIAL_LENGTH - 1] = 0;
        msg.set_game_to_join(&GameToJoin {
            game_ip,
            exe_crc: self.config.exe_crc,
            ini_crc: self.config.ini_crc,
            serial,
        });
        write_capabilities(&mut msg, self.capabilities);
        self.send_message(&msg, ip);
        self.pending_action = PendingAction::Join;
        self.expiration = now.wrapping_add(self.action_timeout);
    }

    /// `RequestGameJoinDirectConnect`.
    pub fn request_game_join_direct_connect(&mut self, ip_address: u32, now: u32) {
        if self.pending_action != PendingAction::None {
            self.on_game_join(ReturnType::Busy, now);
            return;
        }
        if ip_address == 0 {
            self.on_game_join(ReturnType::GameGone, now);
            return;
        }
        self.direct_connect_remote_ip = ip_address;
        let mut msg = LanMessage::new(LanMessageType::RequestGameInfo);
        self.fill_in_lan_message(&mut msg);
        let mut player_name = [0u16; LAN_PLAYER_NAME_LENGTH + 1];
        let len = self.name.len().min(LAN_PLAYER_NAME_LENGTH);
        wcsncpy(&mut player_name, &self.name, len);
        player_name[len] = 0;
        msg.set_player_info(&PlayerInfo {
            ip: self.local_ip,
            player_name,
        });
        self.send_message(&msg, ip_address);
        self.pending_action = PendingAction::JoinDirectConnect;
        self.expiration = now.wrapping_add(self.action_timeout);
    }

    /// `RequestGameLeave`: the back button of the game options menu.
    pub fn request_game_leave(&mut self, now: u32) {
        let mut msg = LanMessage::new(LanMessageType::RequestGameLeave);
        self.fill_in_lan_message(&mut msg);
        msg.set_game_to_leave(&GameToLeave {
            game_name: Self::game_name_field(&self.current_name()),
        });
        self.send_message(&msg, 0);
        // Send immediately, before OnPlayerLeave below resets everything.
        self.pump_transport();

        if self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
            let name = self.name.clone();
            self.on_player_leave(&name, now);
            if let Some(id) = self.current_game {
                self.remove_game(id);
            }
            self.current_game = None;
            self.in_lobby = true;
        } else {
            self.pending_action = PendingAction::Leave;
            self.expiration = now.wrapping_add(self.action_timeout);
        }
    }

    /// `RequestGameAnnounce`.
    pub fn request_game_announce(&mut self) {
        let Some(game) = self.my_game().filter(|g| !g.is_direct_connect) else {
            return;
        };
        if game.ip(0) == self.local_ip || (game.is_game_in_progress() && self.is_packet_router) {
            let mut reply = LanMessage::new(LanMessageType::GameAnnounce);
            self.fill_in_lan_message(&mut reply);
            let game = self.cur();
            let mut body = GameInfoBody::zeroed();
            // `strncpy(options, gameOpts, 400)` with no explicit terminator.
            strncpy(
                &mut body.options,
                &game.to_ascii_string(),
                LAN_MAX_OPTIONS_LENGTH,
            );
            body.game_name = Self::game_name_field(&game.name);
            body.in_progress = game.is_game_in_progress();
            body.is_direct_connect = game.is_direct_connect;
            reply.set_game_info(&body);
            self.send_message(&reply, 0);
        }
    }

    /// `RequestAccept`: a joiner's accept button.
    pub fn request_accept(&mut self) {
        if self.in_lobby || self.current_game.is_none() {
            return;
        }
        let mut msg = LanMessage::new(LanMessageType::SetAccept);
        self.fill_in_lan_message(&mut msg);
        msg.set_accept(&Accept {
            game_name: Self::game_name_field(&self.current_name()),
            is_accepted: true,
        });
        self.send_message(&msg, 0);
    }

    /// The `CRC` of the portable map path that `RequestHasMap` sends and
    /// `handleHasMap` checks.
    pub(super) fn map_name_crc(&self, map: &[u8]) -> u32 {
        crate::crc::crc_of(&real_map_path_to_portable_map_path(
            map,
            &self.config.game.paths,
        ))
    }

    pub(super) fn would_map_transfer(&self, map: &[u8]) -> bool {
        match self.cache().and_then(|c| c.find_map(map)) {
            Some(md) => !md.is_official,
            None => true,
        }
    }

    /// `RequestHasMap`.
    pub fn request_has_map(&mut self) {
        if self.in_lobby || self.current_game.is_none() {
            return;
        }
        let game = self.cur();
        let local = game.local_slot_num();
        if local < 0 {
            return;
        }
        let has_map = game.slot(local as usize).has_map;
        let map = game.info.map.clone();
        let game_name = Self::game_name_field(&game.name);
        let mut msg = LanMessage::new(LanMessageType::MapAvailability);
        self.fill_in_lan_message(&mut msg);
        msg.set_map_status(&MapStatus {
            game_name,
            map_crc: self.map_name_crc(&map),
            has_map,
        });
        self.send_message(&msg, 0);
        if !has_map {
            let will_transfer = self.would_map_transfer(&map);
            let local_ip = self.local_ip;
            self.on_chat(
                "SYSTEM".encode_utf16().collect(),
                local_ip,
                None,
                ChatType::System,
                Some(SystemMessage::LocalPlayerNoMap { will_transfer }),
            );
        }
    }

    /// `RequestChat`.
    pub fn request_chat(&mut self, message: &[u16], chat_type: ChatType) {
        let mut msg = LanMessage::new(LanMessageType::Chat);
        self.fill_in_lan_message(&mut msg);
        let mut text = [0u16; LAN_MAX_CHAT_LENGTH + 1];
        wcsncpy(&mut text, message, LAN_MAX_CHAT_LENGTH);
        text[LAN_MAX_CHAT_LENGTH] = 0;
        msg.set_chat(&Chat {
            game_name: Self::game_name_field(&self.current_name()),
            chat_type: chat_type as u32,
            message: text,
        });
        self.send_message(&msg, 0);
        let name = self.name.clone();
        let local_ip = self.local_ip;
        self.on_chat(name, local_ip, Some(message.to_vec()), chat_type, None);
    }

    /// `RequestGameStart` (host only).
    pub fn request_game_start(&mut self, now: u32) {
        if self.in_lobby || !self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
            return;
        }
        let mut msg = LanMessage::new(LanMessageType::GameStart);
        self.fill_in_lan_message(&mut msg);
        // Not in retail: the capabilities every human shares.
        let game = self.cur();
        let mut shared = self.capabilities.0;
        for slot in 1..MAX_SLOTS {
            if game.slot(slot).is_human() {
                shared &= game.lan_slots[slot].capabilities;
            }
        }
        self.game_capabilities = Capabilities(shared);
        write_capabilities(&mut msg, self.game_capabilities);
        self.send_message(&msg, 0);
        self.pump_transport();
        self.on_game_start(now);
    }

    /// `ResetGameStartTimer`.
    pub fn reset_game_start_timer(&mut self) {
        self.game_start_time = 0;
        self.game_start_seconds = 0;
    }

    /// `RequestGameStartTimer` (host only).
    pub fn request_game_start_timer(&mut self, seconds: i32, now: u32) {
        if self.in_lobby || !self.my_game().is_some_and(|g| g.ip(0) == self.local_ip) {
            return;
        }
        self.game_start_time = now.wrapping_add(1000);
        self.game_start_seconds = if seconds != 0 { seconds - 1 } else { 0 };
        let mut msg = LanMessage::new(LanMessageType::GameStartTimer);
        msg.set_start_timer(&StartTimer { seconds });
        self.fill_in_lan_message(&mut msg);
        self.send_message(&msg, 0);
        self.pump_transport();
        self.on_game_start_timer(seconds);
    }

    /// `RequestGameOptions`. `is_public` is unused, as in retail.
    pub fn request_game_options(&mut self, options: &[u8], _is_public: bool, ip: u32, now: u32) {
        if self.current_game.is_none() {
            return;
        }
        let mut msg = LanMessage::new(LanMessageType::GameOptions);
        self.fill_in_lan_message(&mut msg);
        let mut body = GameOptions::zeroed();
        body.options = Self::options_field(options);
        body.options[LAN_MAX_OPTIONS_LENGTH] = 0;
        msg.set_game_options(&body);
        self.send_message(&msg, ip);
        self.last_gameopt = options.to_vec();
        let sent = c_str(&body.options).to_vec();
        let local_ip = self.local_ip;
        if let Some(player) = (0..MAX_SLOTS).find(|p| self.cur().ip(*p) == local_ip) {
            self.on_game_options(local_ip, player, &sent, now);
        }
    }

    /// `RequestGameCreate`: the lobby's host button.
    pub fn request_game_create(&mut self, game_name: &[u16], is_direct_connect: bool, now: u32) {
        if (!self.in_lobby || self.current_game.is_some()) && !is_direct_connect {
            self.on_game_create(ReturnType::Busy);
            return;
        }
        if self.pending_action != PendingAction::None {
            self.on_game_create(ReturnType::Busy);
            return;
        }
        self.in_lobby = false;
        let mut game = LanGameInfo::new(self.local_ip, now, self.config.game.clone());
        // `setSeed(GetTickCount())`, then `enterGame()` re-seeds in `reset`.
        game.info.seed = now as i32;
        game.enter_game(now);
        let mut name: Vec<u16> = format!("{:08X}{:08X}", self.local_ip, game.info.seed as u32)
            .encode_utf16()
            .collect();
        if game_name.is_empty() {
            name.extend_from_slice(&self.name);
        } else {
            name.extend_from_slice(game_name);
        }
        name.truncate(LAN_GAME_NAME_LENGTH);
        game.name = name;

        let mut slot = GameSlot::default();
        slot_set_state(
            &mut slot,
            SlotState::Player,
            &self.name,
            0,
            &self.config.game.labels,
        );
        slot.ip = self.local_ip;
        slot.port = NETWORK_BASE_PORT_NUMBER;
        let mut extra = LanSlotExtra::default();
        extra.set_login_ascii(&self.user_name);
        extra.set_host_ascii(&self.host_name);
        extra.crcs_match = true;
        game.set_slot(0, slot, extra);
        let map = self.config.prefs.map.clone();
        game.set_map(&map, self.cache());
        game.is_direct_connect = is_direct_connect;
        game.last_heard = now;
        let id = self.add_game(game);
        self.current_game = Some(id);
        self.on_game_create(ReturnType::Ok);
    }

    /// `RequestSetName`.
    pub fn request_set_name(&mut self, new_name: &[u16], now: u32) {
        let new_name = trim_wide(new_name);
        if self.pending_action != PendingAction::None {
            self.on_name_change();
            return;
        }
        self.last_resend_time = now;
        if self.in_lobby {
            self.name = new_name;
            let mut msg = LanMessage::new(LanMessageType::LobbyAnnounce);
            self.fill_in_lan_message(&mut msg);
            self.send_message(&msg, 0);
            let (ip, name) = (self.local_ip, self.name.clone());
            let (host, login) = (widen(&self.host_name), widen(&self.user_name));
            self.refresh_player(ip, name, host, login, now);
        }
    }

    /// `RequestLobbyLeave`.
    pub fn request_lobby_leave(&mut self, forced: bool) {
        let mut msg = LanMessage::new(LanMessageType::RequestLobbyLeave);
        self.fill_in_lan_message(&mut msg);
        self.send_message(&msg, 0);
        if forced {
            self.pump_transport();
        }
    }
}
