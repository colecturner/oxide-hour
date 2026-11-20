// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Clicks and keys on the LAN screens.

use super::*;

impl Setup {
    /// A push button or list row of a LAN screen (`GBM_SELECTED`,
    /// `GLM_SELECTED`).
    pub(in crate::setup) fn lan_click(
        &mut self,
        screen: LanScreen,
        name: &str,
        row: Option<usize>,
    ) -> Option<Action> {
        let now = now_ms();
        match (screen, name) {
            (LanScreen::Multi, "ButtonNetwork") => {
                self.open_lan_lobby();
                return None;
            }
            (LanScreen::Multi, "ButtonMultiBack") => {
                self.screen = Screen::Main { single: false };
                return None;
            }
            (LanScreen::Lobby, "ButtonBack") => {
                self.leave_lan();
                return None;
            }
            (LanScreen::Lobby, "ListboxGames") => {
                self.lan.selected_game = row;
                return None;
            }
            (LanScreen::Lobby, "ButtonJoin") => {
                let api = self.lan.api.as_mut()?;
                let game = self
                    .lan
                    .selected_game
                    .and_then(|r| api.lookup_game_by_list_offset(r as i32));
                match game {
                    Some(id) => api.request_game_join(Some(id), 0, now),
                    None => {
                        let text = self.fetch_or("LAN:ErrorNoGameSelected", "No game selected.");
                        self.lan_chat(text, ERROR_COLOUR);
                    }
                }
            }
            (LanScreen::Lobby, REJOIN_BUTTON) => {
                if self.lan.rejoin.is_some() {
                    return self.lan_rejoin();
                }
                self.lan_lobby_shutdown();
                self.open_direct_connect();
                return None;
            }
            (LanScreen::DirectConnect, name) => return self.direct_click(name),
            (LanScreen::Lobby, "TextEntryPlayerName") => {
                self.lan.name_focus = true;
                return None;
            }
            (LanScreen::Lobby, "TextEntryChat") => {
                self.lan.name_focus = false;
                return None;
            }
            (LanScreen::Lobby, "ButtonClear") => {
                // The box emptied, then `GEM_UPDATE_TEXT` for it.
                self.lan.name_entry.clear();
                self.lan_name_changed();
                return None;
            }
            (LanScreen::Lobby, "ButtonHost") => {
                self.lan.api.as_mut()?.request_game_create(&[], false, now);
            }
            (LanScreen::GameOptions, "ButtonBack") => {
                self.lan_save_game_settings(false);
                self.lan.api.as_mut()?.request_game_leave(now);
            }
            (LanScreen::GameOptions, "ButtonStart") => {
                let api = self.lan.api.as_mut()?;
                if api.am_i_host() {
                    api.start_pressed(now);
                } else {
                    api.request_accept();
                }
            }
            (LanScreen::Lobby | LanScreen::GameOptions, "ButtonEmote") => {
                self.lan_send_chat(ChatType::Emote);
                return None;
            }
            (LanScreen::GameOptions, "ButtonSelectMap") => {
                // Only the host has the map select (the button is disabled
                // for the others).
                if !self.lan.api.as_ref()?.am_i_host() {
                    return None;
                }
                self.map_before = self.map;
                self.screen = Screen::Lan(LanScreen::MapSelect);
                self.open_map_list();
                return None;
            }
            (LanScreen::GameOptions, "CheckboxLimitSuperweapons") => {
                // `GBM_SELECTED` toggles the box, then
                // `handleLimitSuperweaponsClick`; only the host's is enabled.
                let api = self.lan.api.as_mut()?;
                let limited = api.my_game()?.info.superweapon_restriction != 0;
                if !api.am_i_host() {
                    return None;
                }
                api.select_superweapon_restriction(!limited, now);
            }
            (LanScreen::GameOptions, spot) if spot.starts_with("ButtonMapStartPosition") => {
                let position = spot["ButtonMapStartPosition".len()..].parse::<i32>().ok()?;
                self.lan_start_spot(position, false);
            }
            (LanScreen::MapSelect, "ListboxMap") => {
                // `GLM_SELECTED`: the preview follows the selection.
                self.map_row_selected(row);
                return None;
            }
            (LanScreen::MapSelect, "RadioButtonSystemMaps") => {
                self.show_map_dir(false);
                return None;
            }
            (LanScreen::MapSelect, "RadioButtonUserMaps") => {
                self.show_map_dir(true);
                return None;
            }
            (LanScreen::MapSelect, "ButtonOK") => self.lan_accept_map(),
            (LanScreen::MapSelect, "ButtonBack") => {
                self.map = self.map_before;
                self.screen = Screen::Lan(LanScreen::GameOptions);
                return None;
            }
            _ => return None,
        }
        let events = self.lan.api.as_mut().map(LanApi::take_events)?;
        self.lan_events(events)
    }

    /// A key on a LAN lobby screen, whose `TextEntryChat` has the focus:
    /// `true` when the entry took it. Enter on an empty line and Escape are
    /// left to the screen ([`Setup::enter`], [`Setup::escape`]).
    pub fn lan_key(&mut self, key: &Key, text: Option<&str>) -> bool {
        if self.starting || self.message.is_some() {
            return false;
        }
        if !matches!(
            self.screen,
            Screen::Lan(LanScreen::Lobby | LanScreen::GameOptions | LanScreen::DirectConnect)
        ) || self.lan.api.is_none()
        {
            return false;
        }
        if self.screen == Screen::Lan(LanScreen::DirectConnect) {
            let took = self.direct_key(key, text);
            self.sync();
            return took;
        }
        if self.lan.name_focus && self.screen == Screen::Lan(LanScreen::Lobby) {
            return match entry_key(&mut self.lan.name_entry, key, text) {
                EntryKey::Edited => {
                    self.lan_name_changed();
                    self.sync();
                    true
                }
                // Enter leaves the box: the focus goes back to the chat
                // (retail's `GEM_EDIT_DONE` for the name is commented
                // out; every edit already announced the name).
                EntryKey::Done => {
                    self.lan.name_focus = false;
                    self.sync();
                    true
                }
                EntryKey::Cancel | EntryKey::Ignored => false,
            };
        }
        let empty = self.lan.entry.text().trim().is_empty();
        match entry_key(&mut self.lan.entry, key, text) {
            EntryKey::Edited => {
                self.sync();
                true
            }
            EntryKey::Done if !empty => {
                self.lan_send_chat(ChatType::Normal);
                self.sync();
                true
            }
            EntryKey::Done | EntryKey::Cancel | EntryKey::Ignored => false,
        }
    }

    /// Enter on a LAN screen: the map select's OK.
    pub(in crate::setup) fn lan_enter(&mut self, screen: LanScreen) -> Option<Action> {
        if screen == LanScreen::MapSelect {
            self.lan_accept_map();
        }
        None
    }

    /// Escape on a LAN screen: its back button.
    pub(in crate::setup) fn lan_escape(&mut self, screen: LanScreen) {
        match screen {
            LanScreen::Multi => self.screen = Screen::Main { single: false },
            LanScreen::Lobby => self.leave_lan(),
            LanScreen::DirectConnect => self.direct_back(),
            LanScreen::GameOptions => {
                if let Some(api) = self.lan.api.as_mut() {
                    api.request_game_leave(now_ms());
                }
            }
            LanScreen::MapSelect => {
                self.map = self.map_before;
                self.screen = Screen::Lan(LanScreen::GameOptions);
            }
        }
    }
}
