// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN lobby (`LanLobbyMenu.cpp`): opening and leaving it, rejoining
//! the last game, the name entry, the doctor and the no-host hint, chat, and
//! [`LanApi`]'s events each tick, which stand in for `LANAPICallbacks.cpp`.

use super::*;

/// The no-host message: the firewall's ports and this OS's way to open
/// them ([`oxide_hour_tools::lan_doctor::firewall_hint`], which the doctor
/// prints too), Wi-Fi isolation and direct connect, and the doctor.
pub(super) fn no_host_lines() -> Vec<String> {
    let ports = oxide_hour_tools::lan_doctor::DoctorOptions::default();
    let mut lines = vec![format!(
        "No game or player seen for {} s. If a friend is hosting, something between you \
         blocks the lobby:",
        NO_HOST_HINT_AFTER.as_secs()
    )];
    lines.extend(
        oxide_hour_tools::lan_doctor::firewall_hint(ports.lobby_port, ports.game_port)
            .into_iter()
            .map(|line| format!("- {line}")),
    );
    lines.push("- Type /doctor here for a network check.".to_owned());
    lines
}

/// The lobby lines that name the replay, desync report or recording error
/// a finished LAN game left behind.
pub(super) fn last_game_lines(
    replay: Option<&std::path::Path>,
    record_error: Option<&str>,
    desync_report: Option<&std::path::Path>,
) -> Vec<(String, [u8; 4])> {
    let mut lines = Vec::new();
    if let Some(path) = replay {
        lines.push((format!("Replay saved: {}", path.display()), SYSTEM_COLOUR));
    }
    if let Some(error) = record_error {
        lines.push((format!("Replay not saved: {error}"), ERROR_COLOUR));
    }
    if let Some(path) = desync_report {
        lines.push((format!("Desync report: {}", path.display()), ERROR_COLOUR));
    }
    lines
}

impl Setup {
    /// `ButtonNetwork`: `TheLAN` is made and the lobby comes up
    /// (`LanLobbyMenuInit`).
    pub(super) fn open_lan_lobby(&mut self) {
        self.lan_load();
        let mut config = self.lan_config();
        let address_line = if config.local_ip == 0 {
            let (ip, fallback) = choose_local_ip(probe_local_ip);
            config.local_ip = u32::from(ip);
            if fallback {
                (
                    format!("No LAN address found; using {ip}. Pass --lan-ip A.B.C.D."),
                    ERROR_COLOUR,
                )
            } else {
                (format!("Your LAN address: {ip}"), SYSTEM_COLOUR)
            }
        } else {
            let ip = std::net::Ipv4Addr::from(config.local_ip);
            (format!("Your LAN address: {ip} (--lan-ip)"), SYSTEM_COLOUR)
        };
        let cache = self
            .lan
            .cache
            .clone()
            .map(|c| Box::new(c) as Box<dyn MapCache>);
        let mut api = LanApi::new(config, cache);
        let (retail, why) = Self::lan_retail_profile();
        if retail {
            api.set_capabilities(Capabilities::default());
        }
        // `LanLobbyMenuInit`: the box shows the preferred name, cut to
        // `g_lanPlayerNameLength`, and `open_lobby` requests it.
        let mut default_name = api.config().prefs.user_name.clone();
        default_name.truncate(LAN_PLAYER_NAME_LENGTH);
        match api.open_lobby(now_ms()) {
            Ok(()) => {
                self.lan.name_entry = ChatEntry::with_max_len(LAN_PLAYER_NAME_LENGTH);
                self.lan
                    .name_entry
                    .set_text(&String::from_utf16_lossy(&default_name));
                self.lan.default_name = default_name;
                self.lan.name_focus = false;
                self.lan.name_edited = false;
                self.lan.lobby_since = Some(Instant::now());
                self.lan.no_host_told = false;
                self.lan.api = Some(api);
                self.lan.chat.clear();
                self.lan.profile_line = None;
                eprintln!("lan: {}", address_line.0);
                self.lan_chat(address_line.0, address_line.1);
                let profile = if retail {
                    format!("Network profile: Retail ({why}; no rejoin).")
                } else {
                    "Network profile: Enhanced with rejoin when every player runs Oxide Hour, \
                     else Retail (/profile retail changes it)."
                        .to_owned()
                };
                self.lan_chat(profile, SYSTEM_COLOUR);
                let files = LAST_GAME_FILES
                    .lock()
                    .map(|mut f| std::mem::take(&mut *f))
                    .unwrap_or_default();
                for (line, colour) in files {
                    self.lan_chat(line, colour);
                }
                self.lan_offer_rejoin();
                self.lan.selected_game = None;
                for layout in [&mut self.lan.lobby, &mut self.lan.options]
                    .into_iter()
                    .flatten()
                {
                    layout.open = None;
                }
                self.screen = Screen::Lan(LanScreen::Lobby);
            }
            Err(e) => {
                self.message = Some(format!("LAN\nThe lobby could not open its socket: {e}"));
            }
        }
    }

    /// The lobby's back: `delete TheLAN` (whose `reset` says goodbye) and
    /// the main menu.
    pub(super) fn leave_lan(&mut self) {
        if self.screen == Screen::Lan(LanScreen::Lobby) {
            self.lan_lobby_shutdown();
        }
        if let Some(mut api) = self.lan.api.take() {
            api.reset();
        }
        self.screen = Screen::Main { single: false };
    }

    /// Not in retail: a record of a game this viewer died in, still
    /// recent and played with rejoin, is offered in the lobby.
    pub(super) fn lan_offer_rejoin(&mut self) {
        let record = lan_rejoin::record_path()
            .and_then(|path| lan_rejoin::RejoinRecord::load(&path))
            .filter(|r| r.start.capabilities.has(CAP_REJOIN))
            .filter(|r| r.is_recent(lan_rejoin::unix_now()));
        if let Some(record) = &record {
            let line = format!(
                "Your last game (against {}) is still running: press Rejoin to return to it.",
                record.opponents()
            );
            eprintln!("lan: {line}");
            self.lan_chat(line, SYSTEM_COLOUR);
        }
        self.lan.rejoin = record;
    }

    /// "Rejoin last game": the shell starts the recorded game as a rejoin
    /// ([`run_lan`] then calls `rejoin_lan_game_with`). The lobby closes as
    /// for a start.
    pub(super) fn lan_rejoin(&mut self) -> Option<Action> {
        let record = self.lan.rejoin.take()?;
        eprintln!(
            "lan: rejoining the game of seed {} in slot {}",
            record.start.seed, record.start.local_slot
        );
        REJOIN_PENDING.store(true, Ordering::SeqCst);
        Some(self.lan_start(Box::new(record.start)))
    }

    /// A rejoin that failed before its game began: the lobby again, with
    /// the reason.
    pub(super) fn lan_rejoin_failed(&mut self) -> bool {
        let Some(reason) = REJOIN_FAILED.lock().ok().and_then(|mut f| f.take()) else {
            return false;
        };
        self.starting = false;
        self.lan.auto.rejoin_failed();
        self.open_lan_lobby();
        let line = format!("Rejoin failed: {reason}");
        self.lan_chat(line.clone(), ERROR_COLOUR);
        self.message = Some(format!("LAN\n{line}"));
        true
    }

    /// `LanLobbyMenuShutdown`'s preferences: the name box goes to
    /// `Network.ini`. Deviation: only once the box was edited, so a name
    /// from `--lan-name` (scripted runs) is never written.
    pub(super) fn lan_lobby_shutdown(&mut self) {
        self.lan.name_focus = false;
        if !std::mem::take(&mut self.lan.name_edited) {
            return;
        }
        let name = self.lan.name_entry.text().to_owned();
        match save_lan_name(&name) {
            Ok(()) => eprintln!("lan: saved the lobby name {name:?}"),
            Err(e) => eprintln!("lan: the lobby name was not saved: {e}"),
        }
    }

    /// `GEM_UPDATE_TEXT` on `TextEntryPlayerName`: the box's text is
    /// cleaned ([`sanitize_lobby_name`]) and put back, and the lobby
    /// announces it (`RequestSetName`), or `defaultName` for an empty box.
    pub(super) fn lan_name_changed(&mut self) {
        let name = sanitize_lobby_name(self.lan.name_entry.text());
        self.lan.name_entry.set_text(&name);
        self.lan.name_edited = true;
        let wide: Vec<u16> = if name.is_empty() {
            self.lan.default_name.clone()
        } else {
            name.encode_utf16().collect()
        };
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        api.request_set_name(&wide, now_ms());
        let events = api.take_events();
        self.lan_events(events);
    }

    /// Not in retail: the LAN doctor's checks
    /// ([`oxide_hour_tools::lan_doctor`]) as lines in the lobby's chat,
    /// with what this lobby has heard. The lobby holds UDP 8086, so the
    /// broadcast probes are left to `oxide-hour-tools lan-doctor`.
    pub(super) fn lan_doctor(&mut self) {
        use oxide_hour_tools::lan_doctor::{run, DoctorOptions, Level};
        let Some(api) = &self.lan.api else { return };
        let local = api.local_ip();
        let options = DoctorOptions {
            lobby_port: api.config().lobby_port,
            lobby_open: true,
            advertised: Some(std::net::Ipv4Addr::from(local)),
            ..DoctorOptions::default()
        };
        let others = api.lobby_players().iter().filter(|p| p.ip != local).count();
        let games = api.games().count();
        let broadcasts = api.config().broadcast_addrs.len();
        let report = run(&options);
        self.lan_chat("LAN doctor:".to_owned(), SYSTEM_COLOUR);
        for finding in &report.findings {
            let colour = match finding.level {
                Level::Warn | Level::Fail => ERROR_COLOUR,
                Level::Ok | Level::Info => SYSTEM_COLOUR,
            };
            eprintln!("lan doctor: [{}] {}", finding.level, finding.text);
            self.lan_chat(finding.text.clone(), colour);
        }
        let heard = if broadcasts == 0 {
            "This lobby sends no broadcasts (--lan-no-broadcast): use Direct Connect.".to_owned()
        } else if others == 0 && games == 0 {
            "This lobby has heard no other player: broadcast from them does not arrive. \
             For the full probe, close the lobby and run oxide-hour-tools lan-doctor."
                .to_owned()
        } else {
            format!("This lobby has heard {others} other players and {games} games.")
        };
        eprintln!("lan doctor: {heard}");
        self.lan_chat(heard, SYSTEM_COLOUR);
    }

    /// Not in retail: [`NO_HOST_HINT_AFTER`] in the lobby with no game
    /// and no other player heard suggests the doctor and direct connect,
    /// once per lobby.
    pub(super) fn lan_no_host_hint(&mut self) {
        if self.lan.no_host_told || self.screen != Screen::Lan(LanScreen::Lobby) {
            return;
        }
        let Some(api) = &self.lan.api else { return };
        if !self
            .lan
            .lobby_since
            .is_some_and(|t| t.elapsed() >= NO_HOST_HINT_AFTER)
        {
            return;
        }
        let local = api.local_ip();
        if api.games().count() > 0 || api.lobby_players().iter().any(|p| p.ip != local) {
            return;
        }
        self.lan.no_host_told = true;
        for line in no_host_lines() {
            eprintln!("lan: {line}");
            self.lan_chat(line, ERROR_COLOUR);
        }
    }

    pub(super) fn lan_chat(&mut self, line: String, colour: [u8; 4]) {
        self.lan.chat.push((line, colour));
        let excess = self.lan.chat.len().saturating_sub(CHAT_LINES);
        self.lan.chat.drain(..excess);
    }

    /// The shell tick: `TheLAN->update()` and its callbacks' work.
    pub fn lan_tick(&mut self) -> Option<Action> {
        if self.starting && self.lan_rejoin_failed() {
            return None;
        }
        if !self.in_lan() || self.starting {
            return None;
        }
        if let Some(action) = self.lan_auto_step() {
            return Some(action);
        }
        if self.starting {
            return None;
        }
        let events = self.lan.api.as_mut()?.update(now_ms());
        let action = self.lan_events(events);
        self.lan_no_host_hint();
        self.lan_profile_line();
        self.sync();
        action
    }

    /// Not in retail: the game options' chat says which network profile
    /// the game will play, each time that changes. The host knows every
    /// joiner's capabilities (`LanApi::request_game_start` combines them);
    /// a joiner learns the host's choice only with the start.
    pub(super) fn lan_profile_line(&mut self) {
        let Some(api) = &self.lan.api else { return };
        let Some(game) = api.my_game().filter(|_| !api.in_lobby()) else {
            self.lan.profile_line = None;
            return;
        };
        let line = if api.am_i_host() {
            let mut shared = api.capabilities().0;
            for slot in 1..MAX_SLOTS {
                if game.slot(slot).is_human() {
                    shared &= game.lan_slots[slot].capabilities;
                }
            }
            profile_text(Capabilities(shared))
        } else if api.capabilities().has(CAP_ENHANCED_NET) {
            "Network profile: Enhanced if the host's players all run Oxide Hour.".to_owned()
        } else {
            profile_text(api.capabilities())
        };
        if self.lan.profile_line.as_deref() != Some(line.as_str()) {
            self.lan.profile_line = Some(line.clone());
            self.lan_chat(line, SYSTEM_COLOUR);
        }
    }

    /// The `On*` callbacks' GUI work.
    pub(super) fn lan_events(&mut self, events: Vec<LanEvent>) -> Option<Action> {
        let mut action = None;
        let mut restore_slots = false;
        for event in events {
            match event {
                LanEvent::MenuChange { menu } => {
                    if self.screen == Screen::Lan(LanScreen::Lobby) && menu != LanMenu::Lobby {
                        self.lan_lobby_shutdown();
                    }
                    // `LanGameOptionsMenuInit` has applied the saved
                    // settings to a game we host; the saved slots follow.
                    restore_slots |= menu == LanMenu::GameOptions
                        && self.lan.api.as_ref().is_some_and(LanApi::am_i_host);
                    self.screen = Screen::Lan(match menu {
                        LanMenu::Lobby => LanScreen::Lobby,
                        LanMenu::GameOptions => LanScreen::GameOptions,
                    });
                    self.lan.selected_game = None;
                    // Each menu's init empties its `TextEntryChat`.
                    self.lan.entry.clear();
                }
                LanEvent::GameCreate { result } if result != ReturnType::Ok => {
                    let text = self.return_text(result);
                    self.lan_chat(text, ERROR_COLOUR);
                }
                LanEvent::GameJoin { result }
                    if result != ReturnType::Ok && result != ReturnType::Busy =>
                {
                    let title = self.fetch_or("LAN:JoinFailed", "Unable to join game");
                    let body = self.return_text(result);
                    self.lan_chat(body.clone(), ERROR_COLOUR);
                    self.message = Some(format!("{title}\n{body}"));
                }
                LanEvent::HostLeave => {
                    let text = self.fetch_or("LAN:HostLeft", "The host has left the game.");
                    self.lan_chat(text, ERROR_COLOUR);
                }
                LanEvent::PlayerJoin { name, .. } => {
                    let name = String::from_utf16_lossy(&name);
                    self.lan_chat(format!("{name} joined the game."), SYSTEM_COLOUR);
                }
                LanEvent::PlayerLeave { name } => {
                    let name = String::from_utf16_lossy(&name);
                    self.lan_chat(format!("{name} left the game."), SYSTEM_COLOUR);
                }
                LanEvent::Chat {
                    name,
                    ip,
                    message,
                    chat_type,
                } => {
                    let (name, message) = (
                        String::from_utf16_lossy(&name),
                        String::from_utf16_lossy(&message),
                    );
                    let line = chat_line(&name, &message, chat_type);
                    let local = self.lan.api.as_ref().map(LanApi::local_ip);
                    if Some(ip) != local {
                        lan_auto::lobby_chat_received(&line);
                    }
                    self.lan_chat(line, WHITE);
                }
                LanEvent::System(system) => {
                    let text = self.system_text(&system);
                    match system {
                        SystemMessage::ChecksumMismatch { .. } => {
                            self.message = Some(format!("LAN\n{text}"));
                        }
                        SystemMessage::JoinChecksumMismatch { .. } => {
                            // It follows the join's `GameJoin`: name the
                            // checksum in that message box.
                            let title = self.fetch_or("LAN:JoinFailed", "Unable to join game");
                            eprintln!("lan: {text}");
                            self.message = Some(format!("{title}\n{text}"));
                        }
                        _ => {}
                    }
                    self.lan_chat(text, SYSTEM_COLOUR);
                }
                LanEvent::SocketError => {
                    self.leave_lan();
                    self.message = Some("LAN\nThe lobby's network socket failed.".to_owned());
                }
                LanEvent::GameStart(start) => action = Some(self.lan_start(start)),
                _ => {}
            }
        }
        if restore_slots && action.is_none() {
            self.lan_restore_slots();
            if let Some(events) = self.lan.api.as_mut().map(LanApi::take_events) {
                action = self.lan_events(events);
            }
        }
        action
    }

    /// `getErrorStringFromReturnType`.
    pub(super) fn return_text(&self, result: ReturnType) -> String {
        let (label, fallback) = match result {
            ReturnType::Ok => ("LAN:OK", "OK"),
            ReturnType::Timeout => ("LAN:ErrorTimeout", "The request timed out."),
            ReturnType::GameFull => ("LAN:ErrorGameFull", "The game is full."),
            ReturnType::DuplicateName => (
                "LAN:ErrorDuplicateName",
                "Someone in the game has your name.",
            ),
            ReturnType::CrcMismatch => (
                "LAN:ErrorCRCMismatch",
                "Your game version or data does not match the host's.",
            ),
            ReturnType::GameStarted => ("LAN:ErrorGameStarted", "The game has started."),
            ReturnType::GameExists => ("LAN:ErrorGameExists", "That game already exists."),
            ReturnType::GameGone => ("LAN:ErrorGameGone", "The game is gone."),
            ReturnType::Busy => ("LAN:ErrorBusy", "Busy; try again."),
            ReturnType::SerialDupe => ("WOL:ChatErrorSerialDup", "Duplicate serial."),
            ReturnType::Unknown => ("LAN:ErrorUnknown", "Unknown error."),
        };
        let text = self.fetch_or(label, fallback);
        if result == ReturnType::CrcMismatch {
            // Name the cause plainly: the label's text is vague.
            format!("{text} (build or game data checksum mismatch)")
        } else {
            text
        }
    }

    /// The system texts the callbacks fetch.
    pub(super) fn system_text(&self, system: &SystemMessage) -> String {
        let wide = |name: &[u16]| String::from_utf16_lossy(name);
        let text = |label: &str, fallback: &str| self.fetch_or(label, fallback);
        match system {
            SystemMessage::HostNotResponding => {
                text("LAN:HostNotResponding", "The host is not responding.")
            }
            SystemMessage::PlayerDropped { name } => format_text(
                &text("LAN:PlayerDropped", "%ls has been dropped."),
                Some(&wide(name)),
                None,
            ),
            SystemMessage::HostWantsToStart => {
                text("GUI:HostWantsToStart", "The host wants to start the game.")
            }
            SystemMessage::PlayerNoMap {
                name,
                will_transfer,
            } => {
                let (label, fallback) = if *will_transfer {
                    (
                        "GUI:PlayerNoMapWillTransfer",
                        "%ls does not have the map; it will be sent.",
                    )
                } else {
                    ("GUI:PlayerNoMap", "%ls does not have the map.")
                };
                format_text(&text(label, fallback), Some(&wide(name)), None)
            }
            SystemMessage::LocalPlayerNoMap { will_transfer } => {
                if *will_transfer {
                    text(
                        "GUI:LocalPlayerNoMapWillTransfer",
                        "You do not have the map; it will be sent.",
                    )
                } else {
                    text("GUI:LocalPlayerNoMap", "You do not have the map.")
                }
            }
            SystemMessage::GameStartTimer { seconds } => {
                let (label, fallback) = if *seconds == 1 {
                    (
                        "LAN:GameStartTimerSingular",
                        "The game starts in %d second.",
                    )
                } else {
                    ("LAN:GameStartTimerPlural", "The game starts in %d seconds.")
                };
                format_text(&text(label, fallback), None, Some(*seconds))
            }
            SystemMessage::CouldNotTransferMap => {
                text("GUI:CouldNotTransferMap", "The map could not be sent.")
            }
            SystemMessage::TooManyPlayers { max } => format_text(
                &text("LAN:TooManyPlayers", "This map holds only %d players."),
                None,
                Some(*max),
            ),
            SystemMessage::NeedHumanPlayers => {
                text("GUI:NeedHumanPlayers", "The game needs a human player.")
            }
            SystemMessage::NeedMorePlayers { count } => format_text(
                &text("LAN:NeedMorePlayers", "Not enough players (%d)."),
                None,
                Some(*count),
            ),
            SystemMessage::NeedMoreTeams => text("LAN:NeedMoreTeams", "The game needs more teams."),
            SystemMessage::SandboxMode => text("GUI:SandboxMode", "Sandbox mode."),
            SystemMessage::NotifiedStartIntent => text(
                "GUI:NotifiedStartIntent",
                "The other players have been told you want to start.",
            ),
            SystemMessage::ChecksumMismatch { name } => format!(
                "{}'s build or game data checksum does not match yours; the game cannot start.",
                wide(name)
            ),
            SystemMessage::JoinChecksumMismatch { build, content } => {
                join_checksum_text(*build, *content)
            }
        }
    }

    /// `GEM_EDIT_DONE` on `TextEntryChat` (or `ButtonEmote`): the line goes
    /// out as `RequestChat`, which echoes it here.
    pub(super) fn lan_send_chat(&mut self, chat_type: ChatType) {
        let Some(line) = self.lan.entry.take_line() else {
            return;
        };
        // Not in retail: `/doctor` runs the LAN doctor and `/profile` picks
        // the network profile, instead of chatting.
        let text = String::from_utf16_lossy(&line);
        if text.eq_ignore_ascii_case("/doctor") {
            self.lan_doctor();
            return;
        }
        let lower = text.to_ascii_lowercase();
        if lower == "/profile" || lower.starts_with("/profile ") {
            self.lan_profile_command(&text["/profile".len()..]);
            return;
        }
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        api.request_chat(&line, chat_type);
        let events = api.take_events();
        self.lan_events(events);
    }

    pub(super) fn sync_lan_lobby(&mut self) {
        let Some(api) = &self.lan.api else { return };
        let games: Vec<_> = api.games().map(|(_, g)| game_row(g)).collect();
        let players = player_rows(api.lobby_players());
        // The caret shows in whichever box has the focus.
        let (name, entry) = if self.lan.name_focus {
            (
                self.lan.name_entry.shown(),
                self.lan.entry.text().to_owned(),
            )
        } else {
            (
                self.lan.name_entry.text().to_owned(),
                self.lan.entry.shown(),
            )
        };
        let selected = self.lan.selected_game.filter(|&r| r < games.len());
        self.lan.selected_game = selected;
        let chat = self.lan.chat.clone();
        let rejoin = self.lan.rejoin.is_some();
        let Some(l) = &mut self.lan.lobby else { return };
        if let Some(s) = l.state_of("TextEntryChat") {
            s.text = Some(entry);
        }
        if let Some(s) = l.state_of(REJOIN_BUTTON) {
            // The layout's own label ("Direct Connect") unless a rejoin
            // is offered.
            s.disabled = false;
            s.text = rejoin.then(|| "Rejoin last game".to_owned());
        }
        if let Some(s) = l.state_of("ListboxGames") {
            s.items = games;
            s.selected = selected;
        }
        if let Some(s) = l.state_of("ListboxPlayers") {
            s.items = players;
        }
        if let Some(s) = l.state_of("TextEntryPlayerName") {
            s.text = Some(name);
        }
        set_chat(l, "ListboxChatWindowLanLobby", chat);
    }
}
