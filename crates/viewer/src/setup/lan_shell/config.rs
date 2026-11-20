// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Loading the LAN screens and the player's LAN settings: the layouts,
//! `Network.ini`'s preferences and network profile, and the host's last game
//! settings restored into the slots.

use super::*;

impl Setup {
    /// The layouts, the map cache and the checksums, the first time the
    /// lobby opens. The game options' fixed combo box entries are the
    /// skirmish screen's (`InitSkirmishGameGadgets` filled them).
    pub(super) fn lan_load(&mut self) {
        if self.lan.loaded {
            return;
        }
        self.lan.loaded = true;
        self.lan.crcs = InstallPaths::from_env()
            .and_then(|paths| iron_dunes_tools::lan_game::lan_checksums(&paths))
            .map_err(|e| eprintln!("lan: no checksums: {e}"))
            .ok();
        if let Ok(mut crcs) = BUILD_CRCS.lock() {
            *crcs = self.lan.crcs;
        }
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        self.lan.lobby = Layout::load(fs, images, text, b"Window\\Menus\\LanLobbyMenu.wnd");
        self.lan.options = Layout::load(fs, images, text, b"Window\\Menus\\LanGameOptionsMenu.wnd");
        self.lan.direct =
            Layout::load(fs, images, text, b"Window\\Menus\\NetworkDirectConnect.wnd");
        self.lan.cache = Some(LanMapCache::load(fs));
        if let (Some(src), Some(dst)) = (&self.options, &mut self.lan.options) {
            let mut names = vec!["ComboBoxStartingCash".to_owned()];
            for slot in 0..MAX_SLOTS {
                names.push(format!("ComboBoxPlayerTemplate{slot}"));
                names.push(format!("ComboBoxTeam{slot}"));
            }
            for name in names {
                let Some(i) = src.find(&name) else { continue };
                let (items, data) = (src.state[i].items.clone(), src.state[i].item_data.clone());
                if let Some(s) = dst.state_of(&name) {
                    s.items = items;
                    s.item_data = data;
                }
            }
        }
    }

    /// The lobby's configuration: the command line's address, the skirmish
    /// screen's choices as the preferences, and the name: `--lan-name`,
    /// else `LANPreferences::getUserName` (`Network.ini`'s `UserName`, else
    /// the machine name), else the login name.
    pub(super) fn lan_config(&self) -> LanConfig {
        let args = lan_args();
        let login = login_name();
        let name = args
            .name
            .clone()
            .or_else(preferred_lan_name)
            .or_else(crate::play::machine_name)
            .unwrap_or_else(|| login.clone());
        let wide =
            |label: &str, fallback: &str| self.fetch_or(label, fallback).encode_utf16().collect();
        let defaults = LanConfig::default();
        let (exe_crc, ini_crc) = self.lan.crcs.unwrap_or((0, 0));
        let mut game = GameInfoConfig {
            labels: SlotLabels {
                open: wide("GUI:Open", "Open"),
                easy_ai: wide("GUI:EasyAI", "Easy Army"),
                medium_ai: wide("GUI:MediumAI", "Medium Army"),
                brutal_ai: wide("GUI:HardAI", "Hard Army"),
                closed: wide("GUI:Closed", "Closed"),
            },
            ..GameInfoConfig::default()
        };
        if !self.colour_names.is_empty() {
            game.limits.num_colors = self.colour_names.len() as i32;
        }
        LanConfig {
            local_ip: args.ip,
            bind_ip: if args.loopback {
                None
            } else {
                defaults.bind_ip
            },
            broadcast_addrs: if args.no_broadcast {
                Vec::new()
            } else if args.loopback {
                (1..=8).map(|n| 0x7F00_0000 | n).collect()
            } else {
                defaults.broadcast_addrs.clone()
            },
            user_name: login.into_bytes(),
            host_name: crate::play::machine_name()
                .unwrap_or_else(|| "unknown".to_owned())
                .into_bytes(),
            exe_crc,
            ini_crc,
            prefs: self.lan_preferences(name, &defaults.prefs),
            game,
            ..defaults
        }
    }

    /// `LANPreferences`' faction, colour, map, cash and superweapon limit
    /// (`getPreferredFaction` and the rest, each checked as retail checks
    /// it), else the skirmish screen's choices.
    pub(super) fn lan_preferences(
        &self,
        name: String,
        defaults: &LanPreferences,
    ) -> LanPreferences {
        let saved = lan_prefs::LanSettings::read(&lan_direct::read_prefs());
        let template = saved
            .player_template
            .filter(|&t| t == -1 || self.sides.iter().any(|(i, _)| *i == t))
            .unwrap_or(self.slots[0].player_template);
        let color = saved
            .color
            .filter(|&c| c == -1 || (0..self.colour_names.len() as i32).contains(&c))
            .unwrap_or(self.slots[0].color);
        let map = saved
            .map
            .map(|m| m.to_ascii_lowercase())
            .filter(|m| self.maps.iter().any(|e| e.file.eq_ignore_ascii_case(m)))
            .map(String::into_bytes)
            .or_else(|| {
                self.maps
                    .get(self.map)
                    .map(|m| m.file.to_ascii_lowercase().into_bytes())
            })
            .unwrap_or_else(|| defaults.map.clone());
        let cash = saved
            .starting_cash
            .filter(|c| self.cash.contains(c))
            .unwrap_or_else(|| self.cash.get(self.cash_choice).copied().unwrap_or(10000));
        LanPreferences {
            user_name: name.encode_utf16().collect(),
            player_template: template,
            color,
            map,
            starting_cash: cash,
            superweapon_restricted: saved
                .superweapon_restricted
                .unwrap_or(self.superweapons_limited),
        }
    }

    /// Not in retail: `--lan-retail`, else the saved `/profile` choice.
    pub(super) fn lan_retail_profile() -> (bool, &'static str) {
        if lan_args().retail {
            return (true, "--lan-retail");
        }
        let saved = lan_prefs::LanSettings::read(&lan_direct::read_prefs()).retail_profile;
        (saved == Some(true), "saved; /profile enhanced changes it")
    }

    /// Not in retail: `/profile retail|enhanced` in the lobby picks the
    /// network profile this viewer offers and saves it.
    pub(super) fn lan_profile_command(&mut self, choice: &str) {
        let retail = match choice.trim().to_ascii_lowercase().as_str() {
            "retail" => true,
            "enhanced" => false,
            _ => {
                let (retail, _) = Self::lan_retail_profile();
                let now = if retail { "Retail" } else { "Enhanced" };
                self.lan_chat(
                    format!("Network profile: {now}. Type /profile retail or /profile enhanced."),
                    SYSTEM_COLOUR,
                );
                return;
            }
        };
        let in_lobby = self.screen == Screen::Lan(LanScreen::Lobby);
        let Some(api) = self.lan.api.as_mut().filter(|_| in_lobby) else {
            self.lan_chat(
                "Change the profile in the lobby, before joining or hosting.".to_owned(),
                ERROR_COLOUR,
            );
            return;
        };
        api.set_capabilities(if retail {
            Capabilities::default()
        } else {
            Capabilities::LOCAL
        });
        let mut prefs = lan_direct::read_prefs();
        lan_prefs::LanSettings::save_profile(&mut prefs, retail);
        lan_direct::write_prefs(&prefs);
        let line = if retail {
            "Network profile: Retail from now on (no rejoin), saved."
        } else {
            "Network profile: Enhanced with rejoin from now on, when every player runs Iron \
             Dunes; saved."
        };
        self.lan_chat(line.to_owned(), SYSTEM_COLOUR);
    }

    /// `OnGameStart` (`starting`) and `OnPlayerLeave`: the game's settings
    /// go to `Network.ini` ([`lan_prefs`]).
    pub(super) fn lan_save_game_settings(&self, starting: bool) {
        let Some(game) = self.lan.api.as_ref().and_then(LanApi::my_game) else {
            return;
        };
        let Ok(local) = usize::try_from(game.local_slot_num()) else {
            return;
        };
        let info = &game.info;
        let host = game.am_i_host().then_some((
            info.map.as_slice(),
            info.starting_cash,
            info.superweapon_restriction > 0,
        ));
        let mut prefs = lan_direct::read_prefs();
        lan_prefs::LanSettings::save_game(&mut prefs, &info.slots, local, host, starting);
        lan_direct::write_prefs(&prefs);
    }

    /// Not in retail: a game we host gets the saved computer and closed
    /// slots back, on the slots the map left open.
    pub(super) fn lan_restore_slots(&mut self) {
        let saved = lan_prefs::LanSettings::read(&lan_direct::read_prefs()).slots;
        let now = now_ms();
        let Some(api) = self.lan.api.as_mut().filter(|a| a.am_i_host()) else {
            return;
        };
        for (i, slot) in saved {
            let open = api
                .my_game()
                .is_some_and(|g| g.slot(i).state == SlotState::Open);
            if !open || slot.state == SlotState::Open {
                continue;
            }
            api.select_slot_state(i, slot.state, now);
            if slot.state != SlotState::Closed {
                api.select_player_template(i, slot.player_template, now);
                api.select_color(i, slot.color, now);
                api.select_team(i, slot.team, now);
            }
        }
    }
}
