// Based on EA's NetworkDirectConnect.cpp and LanLobbyMenu.cpp
// (`LANPreferences::getRemoteIPEntry`) and the Menus/NetworkDirectConnect.wnd
// layout (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Direct connect: the LAN lobby's `ButtonDirectConnect` opens
//! `NetworkDirectConnect.wnd`, where one player hosts a direct-connect game
//! (`HostDirectConnectGame`: `RequestGameCreate(<local IP>, TRUE)`) and the
//! other types the host's address and joins it
//! (`JoinDirectConnectGame`: `RequestGameJoinDirectConnect`). A
//! direct-connect game sends every lobby message by unicast to its players,
//! so it works where broadcast does not (another subnet, a firewall that
//! drops broadcasts, Wi-Fi isolation that still passes unicast). As in
//! retail, both players use this screen: a joiner's direct join to a host
//! of an ordinary LAN game gets the game but then only hears the host's
//! broadcasts.
//!
//! The remembered addresses are `Network.ini`'s `RemoteIP0..` and
//! `NumRemoteIPs` (`PopulateRemoteIPComboBox`, `UpdateRemoteIPList`): the
//! address joined goes first, others follow without duplicates.
//!
//! Deviations: `ComboboxRemoteIP` is editable in retail; the shell's combo
//! box draws only its selected row, so row 0 is the line being typed and
//! the remembered addresses follow it, a row choosing its address. Enter in
//! the address box presses Join. The keys go to the address box until
//! `EditPlayerName` is clicked (Enter gives them back).

use super::{
    now_ms, sanitize_lobby_name, save_lan_name, ChatEntry, EntryKey, LanScreen, SYSTEM_COLOUR,
    WHITE,
};
use crate::setup::{Action, Screen, Setup};
use std::net::Ipv4Addr;
use winit::keyboard::Key;

/// `ComboboxRemoteIP`'s `MAXCHARS`.
pub const REMOTE_IP_MAX_CHARS: usize = 16;

/// `JoinDirectConnectGame`'s address: the entry up to a `(` (the
/// remembered label) or a `:`, as four numbers.
pub fn parse_remote_ip(text: &str) -> Option<Ipv4Addr> {
    let ip = text.split(['(', ':']).next()?.trim();
    ip.parse().ok()
}

/// `Network.ini`'s remembered addresses, `RemoteIP0` first.
pub fn remote_ips(prefs: &crate::menus::Prefs) -> Vec<String> {
    let count = prefs
        .entries
        .get("NumRemoteIPs")
        .and_then(|n| n.trim().parse::<usize>().ok())
        .unwrap_or(0);
    (0..count)
        .filter_map(|i| prefs.entries.get(&format!("RemoteIP{i}")).cloned())
        .filter(|e| !e.is_empty())
        .collect()
}

/// `UpdateRemoteIPList`: `ip` first, then the others whose address
/// differs, renumbered.
pub fn remember_remote_ip(prefs: &mut crate::menus::Prefs, ip: Ipv4Addr) {
    let mut list = vec![ip.to_string()];
    for entry in remote_ips(prefs) {
        if parse_remote_ip(&entry) != Some(ip) {
            list.push(entry);
        }
    }
    prefs.entries.retain(|k, _| !k.starts_with("RemoteIP"));
    for (i, entry) in list.iter().enumerate() {
        prefs.entries.insert(format!("RemoteIP{i}"), entry.clone());
    }
    prefs
        .entries
        .insert("NumRemoteIPs".to_owned(), list.len().to_string());
}

pub(super) fn read_prefs() -> crate::menus::Prefs {
    super::network_prefs_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| crate::menus::Prefs::parse(&text))
        .unwrap_or_default()
}

pub(super) fn write_prefs(prefs: &crate::menus::Prefs) {
    let Some(path) = super::network_prefs_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, prefs.to_text()) {
        eprintln!("lan: {} was not written: {e}", path.display());
    }
}

impl Setup {
    /// `ButtonDirectConnect`: `RequestLobbyLeave(FALSE)` and the direct
    /// connect screen (`NetworkDirectConnectInit`: the name, the
    /// remembered addresses, our address).
    pub(super) fn open_direct_connect(&mut self) {
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        api.request_lobby_leave(false);
        self.lan.remote_ips = remote_ips(&read_prefs());
        self.lan.ip_entry = ChatEntry::with_max_len(REMOTE_IP_MAX_CHARS);
        if let Some(first) = self.lan.remote_ips.first() {
            let ip = parse_remote_ip(first).map(|ip| ip.to_string());
            self.lan.ip_entry.set_text(ip.as_deref().unwrap_or(first));
        }
        self.lan.name_focus = false;
        self.screen = Screen::Lan(LanScreen::DirectConnect);
        self.sync();
    }

    /// The name box's name as `RequestSetName` takes it, saved as retail's
    /// Host, Join and Back do (`prefs["UserName"]`).
    fn direct_name(&mut self) -> Vec<u16> {
        let name = sanitize_lobby_name(self.lan.name_entry.text());
        if let Err(e) = save_lan_name(&name) {
            eprintln!("lan: the lobby name was not saved: {e}");
        }
        if name.is_empty() {
            self.lan.default_name.clone()
        } else {
            name.encode_utf16().collect()
        }
    }

    /// `HostDirectConnectGame`.
    fn direct_host(&mut self) -> Option<Action> {
        let name = self.direct_name();
        let api = self.lan.api.as_mut()?;
        let ip = Ipv4Addr::from(api.local_ip());
        let now = now_ms();
        api.request_set_name(&name, now);
        let game_name: Vec<u16> = ip.to_string().encode_utf16().collect();
        eprintln!("lan: hosting a direct connect game at {ip}");
        api.request_game_create(&game_name, true, now);
        let events = api.take_events();
        self.lan_events(events)
    }

    /// `JoinDirectConnectGame`.
    fn direct_join(&mut self) -> Option<Action> {
        let text = self.lan.ip_entry.text().to_owned();
        let Some(ip) = parse_remote_ip(&text) else {
            self.message = Some(
                "Direct Connect\nType the host's address as four numbers, e.g. 192.168.1.20."
                    .to_owned(),
            );
            return None;
        };
        let name = self.direct_name();
        let mut prefs = read_prefs();
        remember_remote_ip(&mut prefs, ip);
        write_prefs(&prefs);
        self.lan.remote_ips = remote_ips(&prefs);
        let api = self.lan.api.as_mut()?;
        let now = now_ms();
        api.request_set_name(&name, now);
        eprintln!("lan: joining the direct connect game at {ip}");
        api.request_game_join_direct_connect(u32::from(ip), now);
        let events = api.take_events();
        self.lan_chat(format!("Asking {ip} for its game..."), SYSTEM_COLOUR);
        self.lan_events(events)
    }

    /// `ButtonBack`: the name saved and requested, then the lobby again
    /// (`TheShell->pop()`, whose `LanLobbyMenuInit` re-runs).
    pub(super) fn direct_back(&mut self) {
        let _ = self.direct_name();
        self.leave_lan();
        self.open_lan_lobby();
    }

    /// A press on the direct connect screen.
    pub(super) fn direct_click(&mut self, name: &str) -> Option<Action> {
        match name {
            "ButtonHost" => self.direct_host(),
            "ButtonJoin" => self.direct_join(),
            "ButtonBack" => {
                self.direct_back();
                None
            }
            "EditPlayerName" => {
                self.lan.name_focus = true;
                None
            }
            _ => None,
        }
    }

    /// A remembered address chosen in `ComboboxRemoteIP` (row 0 is the
    /// line being typed).
    pub(super) fn direct_combo_selected(&mut self, item: usize) {
        self.lan.name_focus = false;
        if let Some(entry) = item
            .checked_sub(1)
            .and_then(|k| self.lan.remote_ips.get(k))
            .cloned()
        {
            let ip = parse_remote_ip(&entry).map_or(entry, |ip| ip.to_string());
            self.lan.ip_entry.set_text(&ip);
        }
    }

    /// A key on the direct connect screen: `true` when an entry took it.
    pub(super) fn direct_key(&mut self, key: &Key, text: Option<&str>) -> bool {
        if self.lan.name_focus {
            return match super::entry_key(&mut self.lan.name_entry, key, text) {
                EntryKey::Edited => true,
                EntryKey::Done => {
                    self.lan.name_focus = false;
                    true
                }
                EntryKey::Cancel | EntryKey::Ignored => false,
            };
        }
        match super::entry_key(&mut self.lan.ip_entry, key, text) {
            EntryKey::Edited => true,
            EntryKey::Done => {
                // A join's events start nothing yet: no action to return.
                let _ = self.direct_join();
                true
            }
            EntryKey::Cancel | EntryKey::Ignored => false,
        }
    }

    /// The direct connect screen's gadgets.
    pub(super) fn sync_direct(&mut self) {
        let local = self
            .lan
            .api
            .as_ref()
            .map(|api| Ipv4Addr::from(api.local_ip()).to_string());
        let (name, ip) = if self.lan.name_focus {
            (
                self.lan.name_entry.shown(),
                self.lan.ip_entry.text().to_owned(),
            )
        } else {
            (
                self.lan.name_entry.text().to_owned(),
                self.lan.ip_entry.shown(),
            )
        };
        let mut rows = vec![(ip, WHITE)];
        rows.extend(self.lan.remote_ips.iter().map(|e| (e.clone(), WHITE)));
        let Some(l) = &mut self.lan.direct else {
            return;
        };
        if let Some(s) = l.state_of("EditPlayerName") {
            s.text = Some(name);
        }
        if let Some(s) = l.state_of("StaticLocalIP") {
            s.text = local;
        }
        if let Some(s) = l.state_of("ComboboxRemoteIP") {
            s.items = rows;
            s.selected = Some(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_parse_as_join_direct_connect_game_reads_them() {
        assert_eq!(
            parse_remote_ip("192.168.1.20"),
            Some(Ipv4Addr::new(192, 168, 1, 20))
        );
        assert_eq!(
            parse_remote_ip("10.0.0.2(Bob)"),
            Some(Ipv4Addr::new(10, 0, 0, 2))
        );
        assert_eq!(
            parse_remote_ip(" 10.0.0.3:Bob"),
            Some(Ipv4Addr::new(10, 0, 0, 3))
        );
        assert_eq!(parse_remote_ip("10.0.0"), None);
        assert_eq!(parse_remote_ip(""), None);
    }

    #[test]
    fn the_joined_address_goes_first_without_duplicates() {
        let mut prefs = crate::menus::Prefs::parse(
            "NumRemoteIPs = 2\nRemoteIP0 = 10.0.0.2\nRemoteIP1 = 10.0.0.3:Bob\nUserName = B_00\n",
        );
        remember_remote_ip(&mut prefs, Ipv4Addr::new(10, 0, 0, 3));
        assert_eq!(remote_ips(&prefs), ["10.0.0.3", "10.0.0.2"]);
        remember_remote_ip(&mut prefs, Ipv4Addr::new(10, 0, 0, 9));
        assert_eq!(remote_ips(&prefs), ["10.0.0.9", "10.0.0.3", "10.0.0.2"]);
        assert_eq!(
            prefs.entries.get("UserName").map(String::as_str),
            Some("B_00")
        );
    }
}
