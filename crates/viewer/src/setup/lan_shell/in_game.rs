// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What the LAN shell draws over a running game: the in-game chat line
//! and received lines, the desync and resync notices, and the network status
//! banner (waiting on a player, catching up).

use super::*;

/// The desync of the LAN game running: the frame its CRCs disagreed on.
/// The logic thread sets it; the window draws [`draw_desync`] from it.
pub(super) static DESYNC: Mutex<Option<u32>> = Mutex::new(None);

pub(super) fn set_desync(frame: Option<u32>) {
    if let Ok(mut desync) = DESYNC.lock() {
        *desync = frame;
    }
}

/// Retail's `CRCMismatch.wnd` stand-in: a banner across the top of the
/// game while a desync has been detected.
pub fn draw_desync(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let Some(at) = DESYNC.lock().ok().and_then(|d| *d) else {
        return;
    };
    let scale = 2.0 * h / 800.0;
    let line = format!("DESYNC DETECTED AT FRAME {at}");
    let tw = crate::hud::HudFrame::text_width(&line, scale);
    let tall = 30.0 * scale;
    frame.rect(0.0, h * 0.12, w, tall, [0.4, 0.0, 0.0, 0.85]);
    frame.text(
        (w - tw) / 2.0,
        h * 0.12 + 18.0 * scale,
        scale,
        &line,
        [1.0, 1.0, 1.0, 1.0],
    );
}

/// The LAN game's drawing over the world: the desync banner, the
/// disconnect banner, the in-game chat and the network panel
/// ([`lan_overlay`]).
pub fn draw_overlay(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    draw_desync(frame, w, h);
    draw_net_status(frame, w, h);
    draw_game_chat(frame, w, h);
    lan_overlay::draw(frame, w, h);
    lan_overlay::draw_resync(frame, w, h);
}

/// Set when desync recovery replaced the logic: the game's client state
/// derived from the old logic (animations, effects, fog ghosts) is
/// rebuilt ([`take_resynced`]).
pub(super) static RESYNCED: AtomicBool = AtomicBool::new(false);

/// Whether desync recovery replaced the logic since the last call.
pub fn take_resynced() -> bool {
    RESYNCED.swap(false, Ordering::SeqCst)
}

/// `InGameChatType`: who an in-game line goes to. (`INGAME_CHAT_PLAYERS`,
/// the line to oneself, has no key.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatScope {
    Everyone,
    Allies,
}

/// How long `TheInGameUI` shows a message.
pub(super) const GAME_CHAT_SHOWN: std::time::Duration = std::time::Duration::from_secs(10);

/// The most chat lines shown at once.
pub(super) const GAME_CHAT_LINES: usize = 6;

/// The in-game chat of the LAN game running. The window thread types into
/// it and draws it; the logic thread sends what was typed through the
/// game's `Network` and adds what arrives.
#[derive(Debug)]
pub(super) struct GameChat {
    /// A LAN game is running.
    pub(super) active: bool,
    /// `InGameChat.wnd`'s line while it is open, and its chat type.
    pub(super) typing: Option<(ChatEntry, ChatScope)>,
    /// Lines typed and not yet sent.
    pub(super) outgoing: Vec<(Vec<u16>, ChatScope)>,
    /// `TheInGameUI->messageColor`'s lines: the text, its colour and when
    /// it arrived.
    pub(super) lines: Vec<(String, [f32; 4], Instant)>,
}

impl GameChat {
    pub(super) const fn new() -> Self {
        Self {
            active: false,
            typing: None,
            outgoing: Vec::new(),
            lines: Vec::new(),
        }
    }

    /// `ToggleInGameChat` and the chat line's keys: `true` when the chat
    /// took the key (no hotkey may see it).
    pub(super) fn key(&mut self, key: &Key, text: Option<&str>, pressed: bool) -> bool {
        if !self.active {
            return false;
        }
        let Some((mut entry, scope)) = self.typing.take() else {
            // `MSG_META_CHAT_EVERYONE` and `MSG_META_CHAT_ALLIES` open it.
            let scope = match key {
                Key::Named(NamedKey::Enter) if pressed => ChatScope::Everyone,
                Key::Named(NamedKey::Backspace) if pressed => ChatScope::Allies,
                _ => return false,
            };
            self.typing = Some((ChatEntry::default(), scope));
            return true;
        };
        if !pressed {
            self.typing = Some((entry, scope));
            return true;
        }
        match entry_key(&mut entry, key, text) {
            // Enter sends what is there (if anything) and hides the line.
            EntryKey::Done => {
                if let Some(line) = entry.take_line() {
                    self.outgoing.push((line, scope));
                }
            }
            EntryKey::Cancel => {}
            EntryKey::Edited | EntryKey::Ignored => self.typing = Some((entry, scope)),
        }
        true
    }

    pub(super) fn add_line(&mut self, line: String, colour: [f32; 4], now: Instant) {
        self.lines.push((line, colour, now));
        let excess = self.lines.len().saturating_sub(GAME_CHAT_LINES);
        self.lines.drain(..excess);
    }
}

pub(super) static GAME_CHAT: Mutex<GameChat> = Mutex::new(GameChat::new());

pub(super) fn game_chat<R>(f: impl FnOnce(&mut GameChat) -> R) -> Option<R> {
    GAME_CHAT.lock().ok().map(|mut chat| f(&mut chat))
}

/// A key in a LAN game: `true` when the in-game chat took it. Enter opens
/// the line to everyone, Backspace to allies; while it is open every key
/// (pressed or `pressed == false` released) is the chat's, Enter sends and
/// Escape closes it.
pub fn game_chat_key(key: &Key, text: Option<&str>, pressed: bool) -> bool {
    game_chat(|chat| chat.key(key, text, pressed)).unwrap_or(false)
}

/// A line typed by automation, as if typed and sent.
pub(crate) fn queue_game_chat(line: &str, scope: ChatScope) {
    game_chat(|chat| chat.outgoing.push((line.encode_utf16().collect(), scope)));
}

/// The chat lines still shown, newest last, over the top left of the game,
/// and the open line at the bottom.
pub(super) fn draw_game_chat(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let now = Instant::now();
    let Some((lines, typing)) = game_chat(|chat| {
        chat.lines
            .retain(|(_, _, at)| now.duration_since(*at) < GAME_CHAT_SHOWN);
        (chat.lines.clone(), chat.typing.clone())
    }) else {
        return;
    };
    let scale = 1.4 * h / 800.0;
    let step = 16.0 * scale;
    for (k, (line, colour, _)) in lines.iter().enumerate() {
        let y = h * 0.2 + step * k as f32;
        frame.text(
            10.0 * scale + 1.0,
            y + 1.0,
            scale,
            line,
            [0.0, 0.0, 0.0, 0.8],
        );
        frame.text(10.0 * scale, y, scale, line, *colour);
    }
    if let Some((entry, scope)) = typing {
        let to = match scope {
            ChatScope::Everyone => "Everyone",
            ChatScope::Allies => "Allies",
        };
        let line = format!("{to}: {}", entry.shown());
        let y = h * 0.72;
        frame.rect(0.0, y - step, w * 0.6, step * 1.5, [0.0, 0.0, 0.0, 0.7]);
        frame.text(10.0 * scale, y, scale, &line, [1.0, 1.0, 1.0, 1.0]);
    }
}

/// `ToggleInGameChat`'s player mask: every slot with a player for
/// everyone (nobody is muted), else the slots whose players and ours are
/// allies both ways, and ours.
pub(super) fn chat_mask(live: &mut LiveFrame<'_, '_>, scope: ChatScope) -> i32 {
    use iron_dunes_logic::player::Relationship;
    let local = live.human;
    let mut mask = 0;
    for slot in 0..MAX_SLOTS {
        let key = live
            .ctx
            .name_keys
            .name_to_key(format!("player{slot}").as_bytes());
        let Some(player) = live.ctx.players.find_player_with_name_key(key) else {
            continue;
        };
        let players = &live.ctx.players;
        let towards = |from: usize, to: usize| {
            players.players[to]
                .default_team
                .map_or(Relationship::Neutral, |team| {
                    players.players[from].get_relationship(live.ctx.teams, team)
                })
        };
        let to = match scope {
            ChatScope::Everyone => true,
            ChatScope::Allies => {
                player == local
                    || (towards(player, local) == Relationship::Allies
                        && towards(local, player) == Relationship::Allies)
            }
        };
        if to {
            mask |= 1 << slot;
        }
    }
    mask
}

/// `ConnectionManager::processChat`'s display: `[name] text` in the
/// sender's colour, when the mask holds our slot. (Every player is active
/// and nobody muted, so the observer and mute checks always pass.)
pub(super) fn show_game_chat(
    live: &mut LiveFrame<'_, '_>,
    local_slot: i32,
    from_slot: u32,
    name: &[u16],
    text: &[u16],
    player_mask: i32,
) -> Option<String> {
    let line = format!(
        "[{}] {}",
        String::from_utf16_lossy(name),
        String::from_utf16_lossy(text)
    );
    if local_slot < 0 || (1 << local_slot) & player_mask == 0 {
        return None;
    }
    let key = live
        .ctx
        .name_keys
        .name_to_key(format!("player{from_slot}").as_bytes());
    let colour = live
        .ctx
        .players
        .find_player_with_name_key(key)
        .map_or([1.0; 4], |p| {
            let c = live.ctx.players.players[p].color;
            let channel = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
            [channel(16), channel(8), channel(0), 1.0]
        });
    game_chat(|chat| chat.add_line(line.clone(), colour, Instant::now()));
    Some(line)
}

/// The LAN game's connection state as the window shows it: retail's
/// disconnect screen (`DisconnectMenu`) as a banner over the game, and the
/// rejoin's progress. While the game is frozen on a missing player,
/// `run_lan_game_with` keeps calling the frame callback as `idle`, so the
/// network's events (`DisconnectScreenOn`, `RejoinStarted`, ...) arrive
/// as they happen.
#[derive(Debug)]
pub(super) struct NetStatus {
    /// A LAN game is running.
    pub(super) active: bool,
    /// Each slot's name.
    pub(super) names: Vec<String>,
    /// The other human players' names.
    pub(super) others: String,
    /// The disconnect screen is up.
    pub(super) disconnect_screen: bool,
    /// The player rejoining.
    pub(super) rejoining: Option<String>,
    /// We are rejoining: loading and re-simulating up to the game's frame.
    pub(super) catching_up: bool,
}

impl NetStatus {
    pub(super) const fn new() -> Self {
        Self {
            active: false,
            names: Vec::new(),
            others: String::new(),
            disconnect_screen: false,
            rejoining: None,
            catching_up: false,
        }
    }

    pub(super) fn for_game(start: &LanGameStart) -> Self {
        let names: Vec<String> = start.game.slots.iter().map(|s| s.name_text()).collect();
        let others: Vec<&str> = start
            .game
            .slots
            .iter()
            .enumerate()
            .filter(|&(i, s)| s.is_human() && i as i32 != start.local_slot)
            .map(|(i, _)| names[i].as_str())
            .collect();
        let others = if others.is_empty() {
            "the other players".to_owned()
        } else {
            others.join(", ")
        };
        Self {
            active: true,
            names,
            others,
            ..Self::new()
        }
    }

    pub(super) fn name(&self, slot: u32) -> String {
        self.names
            .get(slot as usize)
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| format!("Player {}", slot + 1))
    }

    /// A network event: the state it changes, and the line it shows, if
    /// any.
    pub(super) fn event(
        &mut self,
        event: &iron_dunes_net::connection_manager::NetEvent,
    ) -> Option<String> {
        use iron_dunes_net::connection_manager::NetEvent;
        match event {
            NetEvent::DisconnectScreenOn => {
                self.disconnect_screen = true;
                None
            }
            NetEvent::DisconnectScreenOff => {
                self.disconnect_screen = false;
                self.rejoining = None;
                None
            }
            NetEvent::RejoinStarted { slot, frame } => {
                let name = self.name(*slot);
                self.rejoining = Some(name.clone());
                Some(format!("{name} is rejoining at frame {frame}..."))
            }
            NetEvent::PlayerRejoined { slot } => {
                self.rejoining = None;
                self.disconnect_screen = false;
                Some(format!("{} rejoined", self.name(*slot)))
            }
            NetEvent::RejoinFailed { slot } => {
                self.rejoining = None;
                Some(format!("Rejoin failed for {}", self.name(*slot)))
            }
            NetEvent::RejoinedGame { frame } => Some(format!("Rejoined the game at frame {frame}")),
            NetEvent::PlayerLeftGame { slot, name } => {
                let name = String::from_utf16_lossy(name);
                let name = if name.is_empty() {
                    self.name(*slot)
                } else {
                    name
                };
                Some(format!("{name} left the game"))
            }
            _ => None,
        }
    }

    /// The banner while the game waits on its network.
    pub(super) fn banner(&self) -> Option<String> {
        if !self.active {
            return None;
        }
        if let Some(name) = &self.rejoining {
            return Some(format!("{name} is reconnecting - catching up..."));
        }
        self.disconnect_screen
            .then(|| format!("{} disconnected - waiting (reconnecting...)", self.others))
    }
}

pub(super) static NET_STATUS: Mutex<NetStatus> = Mutex::new(NetStatus::new());

pub(super) fn net_status<R>(f: impl FnOnce(&mut NetStatus) -> R) -> Option<R> {
    NET_STATUS.lock().ok().map(|mut status| f(&mut status))
}

/// The shell's loading banner while we rejoin a game, in place of
/// "Loading...".
pub fn catch_up_text() -> Option<String> {
    net_status(|s| s.catching_up)
        .unwrap_or(false)
        .then(|| "Rejoining the game: catching up...".to_owned())
}

/// The disconnect banner over the game.
pub(super) fn draw_net_status(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let Some(line) = net_status(|s| s.banner()).flatten() else {
        return;
    };
    let scale = 1.6 * h / 800.0;
    let tw = crate::hud::HudFrame::text_width(&line, scale);
    let tall = 30.0 * scale;
    let y = h * 0.3;
    frame.rect(0.0, y, w, tall, [0.0, 0.0, 0.0, 0.8]);
    frame.text(
        (w - tw) / 2.0,
        y + 19.0 * scale,
        scale,
        &line,
        [1.0, 0.85, 0.3, 1.0],
    );
}

/// The colour of the network's lines in the game chat.
pub(super) const NET_LINE_COLOUR: [f32; 4] = [1.0, 0.9, 0.4, 1.0];
