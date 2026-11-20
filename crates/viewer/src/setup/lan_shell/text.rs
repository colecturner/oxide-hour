// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Text helpers of the lobby: the chat entry line, the game and player list
//! rows, lobby name cleaning, `Network.ini`'s quoted-printable names and the
//! saved player name, and the formatted system messages.

use super::*;

/// A one-line `GadgetTextEntry`: what the keys type, up to its `MAXLEN`
/// UTF-16 units (by default the chat message's `LAN_MAX_CHAT_LENGTH`, the
/// `TextEntryChat` gadgets' `MAXLEN`), with `GEM_EDIT_DONE`'s trimmed line
/// on Enter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatEntry {
    pub(super) text: String,
    /// `MAXLEN`; 0 is `LAN_MAX_CHAT_LENGTH`.
    pub(super) max_len: usize,
}

impl ChatEntry {
    /// An entry whose `TEXTENTRYDATA` has `MAXLEN: max_len`.
    pub fn with_max_len(max_len: usize) -> Self {
        Self {
            text: String::new(),
            max_len,
        }
    }

    pub(super) fn max_len(&self) -> usize {
        if self.max_len == 0 {
            LAN_MAX_CHAT_LENGTH
        } else {
            self.max_len
        }
    }

    /// The line typed so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// `GadgetTextEntrySetText`, cut to `MAXLEN`.
    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.type_text(text);
    }

    /// Typed text; control characters (Enter, Tab, Backspace's own
    /// character) are not text.
    pub fn type_text(&mut self, typed: &str) {
        let max_len = self.max_len();
        for c in typed.chars().filter(|c| !c.is_control()) {
            if self.text.encode_utf16().count() + c.len_utf16() > max_len {
                break;
            }
            self.text.push(c);
        }
    }

    pub fn backspace(&mut self) {
        self.text.pop();
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// `GEM_EDIT_DONE`: the line, emptied, and trimmed (`txtInput.trim()`);
    /// `None` when nothing is left to send.
    pub fn take_line(&mut self) -> Option<Vec<u16>> {
        let line = std::mem::take(&mut self.text);
        let line = line.trim();
        (!line.is_empty()).then(|| line.encode_utf16().collect())
    }

    /// The line as the gadget draws it, with the caret.
    pub(super) fn shown(&self) -> String {
        format!("{}_", self.text)
    }
}

/// What a key does to a [`ChatEntry`] with the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKey {
    /// The key typed or erased.
    Edited,
    /// Enter.
    Done,
    /// Escape.
    Cancel,
    /// Not the entry's key.
    Ignored,
}

/// A winit key (with the text it types) on a focused entry.
pub fn entry_key(entry: &mut ChatEntry, key: &Key, text: Option<&str>) -> EntryKey {
    match key {
        Key::Named(NamedKey::Enter) => EntryKey::Done,
        Key::Named(NamedKey::Escape) => EntryKey::Cancel,
        Key::Named(NamedKey::Backspace) => {
            entry.backspace();
            EntryKey::Edited
        }
        Key::Named(NamedKey::Space) => {
            entry.type_text(" ");
            EntryKey::Edited
        }
        Key::Character(c) => {
            entry.type_text(text.unwrap_or(c.as_str()));
            EntryKey::Edited
        }
        _ => EntryKey::Ignored,
    }
}

/// `OnChat`'s line in the chat window, by chat type.
pub fn chat_line(name: &str, message: &str, chat_type: ChatType) -> String {
    match chat_type {
        ChatType::Normal => format!("[{name}] {message}"),
        ChatType::Emote => format!("{name} {message}"),
        ChatType::System => message.to_owned(),
    }
}

/// `LANDisplayGameList`'s row of a game: its host's name, in brackets while
/// the game is in progress.
pub fn game_row(game: &LanGameInfo) -> (String, [u8; 4]) {
    let name = String::from_utf16_lossy(game.player_name(0));
    if game.is_game_in_progress() {
        (format!("[{name}]"), IN_PROGRESS_COLOUR)
    } else {
        (name, WHITE)
    }
}

/// `OnPlayerList`'s rows: each lobby player's name, in the lobby's order.
pub fn player_rows(players: &[LanPlayer]) -> Vec<(String, [u8; 4])> {
    players
        .iter()
        .map(|p| (String::from_utf16_lossy(&p.name), WHITE))
        .collect()
}

/// `GEM_UPDATE_TEXT` on `TextEntryPlayerName` (`LanLobbyMenuSystem`): the
/// typed name without its leading blanks (`iswspace`), cut to
/// `g_lanPlayerNameLength` (12, also the gadget's `MAXLEN`), then one
/// trailing `,`, `:` and `;` removed in that order, since the game options
/// string splits on them. Characters are otherwise free, as the gadget's
/// `TEXTENTRYDATA` (no `ALPHANUMERICALONLY` or `ASCIIONLY`) allows.
pub fn sanitize_lobby_name(text: &str) -> String {
    let is_space = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(char::is_whitespace);
    let mut units: Vec<u16> = text.encode_utf16().skip_while(is_space).collect();
    units.truncate(LAN_PLAYER_NAME_LENGTH);
    for separator in *b",:;" {
        if units.last() == Some(&u16::from(separator)) {
            units.pop();
        }
    }
    String::from_utf16_lossy(&units)
}

/// `LANPreferences`' file, `Network.ini`, beside `Options.ini` as retail
/// keeps both in the user data directory.
pub(super) fn network_prefs_path() -> Option<std::path::PathBuf> {
    Some(crate::menus::options_path()?.with_file_name("Network.ini"))
}

/// `UnicodeStringToQuotedPrintable`: each UTF-16 unit's two bytes, low
/// first, an alphanumeric byte as itself and any other as `_` and two
/// upper-case hex digits. Deviation: retail's signed `char` turns a byte
/// of 0x80 or more into a string end; this writes it as `_XY` too, which
/// [`quoted_printable_to_unicode`] (like retail's decoder) reads back.
pub fn unicode_to_quoted_printable(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for unit in text.encode_utf16() {
        for byte in unit.to_le_bytes() {
            if byte.is_ascii_alphanumeric() {
                out.push(byte as char);
            } else {
                out.push('_');
                out.push(HEX[usize::from(byte >> 4)] as char);
                out.push(HEX[usize::from(byte & 15)] as char);
            }
        }
    }
    out
}

/// `QuotedPrintableToUnicodeString`: the bytes paired into UTF-16 units,
/// low byte first; an odd last byte is a unit of its own, and the text
/// ends at a zero unit.
pub fn quoted_printable_to_unicode(text: &str) -> String {
    // `_` and up to two hex digits (any other character counting as 0)
    // give one byte; a lone `_` at the end ends the text. Unlike
    // `QuotedPrintableToAsciiString`, a zero byte does not end it: it is
    // the high half of most units.
    let digit = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    };
    let src = text.as_bytes();
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < src.len() {
        if src[i] == b'_' {
            let Some(&high) = src.get(i + 1) else {
                break;
            };
            let mut c = digit(high);
            i += 1;
            if let Some(&low) = src.get(i + 1) {
                c = (c << 4) | digit(low);
                i += 1;
            }
            bytes.push(c);
        } else {
            bytes.push(src[i]);
        }
        i += 1;
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from(pair[0]) | pair.get(1).map_or(0, |&hi| u16::from(hi) << 8))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// `LANPreferences::getUserName`: `UserName` in `Network.ini`, trimmed;
/// `None` when it is missing or blank (retail then takes the machine name).
pub(super) fn preferred_lan_name() -> Option<String> {
    let text = std::fs::read_to_string(network_prefs_path()?).ok()?;
    let prefs = crate::menus::Prefs::parse(&text);
    let name = quoted_printable_to_unicode(prefs.entries.get("UserName")?);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// `LanLobbyMenuShutdown`: `prefs["UserName"]` is the name box, written
/// back with the file's other entries.
pub(super) fn save_lan_name(name: &str) -> io::Result<()> {
    let path = network_prefs_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no configuration directory"))?;
    let mut prefs = std::fs::read_to_string(&path)
        .map(|text| crate::menus::Prefs::parse(&text))
        .unwrap_or_default();
    prefs
        .entries
        .insert("UserName".to_owned(), unicode_to_quoted_printable(name));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, prefs.to_text())
}

/// The refused joiner's line: which of the host's checksums differ from
/// ours (`exe_crc` the build, `ini_crc` the game data).
pub fn join_checksum_text(build: bool, content: bool) -> String {
    match (build, content) {
        (true, false) => "Build mismatch: the host runs a different Iron Dunes build \
                          (its simulation source differs). Play with the same build."
            .to_owned(),
        (false, true) => "Content mismatch: the host's game data differs from yours \
                          (INI files, multiplayer scripts or mod archives). Use the same \
                          install and mod."
            .to_owned(),
        (true, true) => "Build and content mismatch: the host runs a different Iron Dunes \
                         build and different game data."
            .to_owned(),
        (false, false) => "The host refused your build or game data checksum.".to_owned(),
    }
}

/// A text's first `%ls`/`%s` replaced by `name` and first `%d` by `number`.
pub(super) fn format_text(text: &str, name: Option<&str>, number: Option<i32>) -> String {
    let mut out = text.to_owned();
    if let Some(name) = name {
        out = if out.contains("%ls") {
            out.replacen("%ls", name, 1)
        } else {
            out.replacen("%s", name, 1)
        };
    }
    if let Some(n) = number {
        out = out.replacen("%d", &n.to_string(), 1);
    }
    out
}

/// The network profile and rejoin that `caps` give a game.
pub fn profile_text(caps: Capabilities) -> String {
    let profile = if caps.has(CAP_ENHANCED_NET) {
        "Enhanced"
    } else {
        "Retail"
    };
    let rejoin = if caps.has(CAP_REJOIN) {
        "rejoin on"
    } else {
        "no rejoin"
    };
    format!("Network profile: {profile} ({rejoin}).")
}

/// The chat window's lines, scrolled to the last.
pub(super) fn set_chat(layout: &mut Layout, name: &str, lines: Vec<(String, [u8; 4])>) {
    let Some(i) = layout.find(name) else { return };
    let shown = layout.rows_shown(i, 800.0, 600.0).max(1);
    let s = &mut layout.state[i];
    s.scroll = lines.len().saturating_sub(shown);
    s.items = lines;
}
