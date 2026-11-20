// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: when a game offers the port's secret unit
//! (`oxide_hour_logic::kaiju`), and the message that summons it. The
//! viewer, the bot and scripted runs all ask [`kaiju_armed`].
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_net::profile::{Capabilities, CAP_KAIJU};

/// The kind of game a client plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KaijuGame {
    /// A skirmish against the computer: only this program plays it.
    Skirmish,
    /// A LAN game, with the capabilities every human shares
    /// (`LanGameStart::capabilities`, the host's announcement).
    Lan(Capabilities),
    /// A campaign mission or a General's Challenge: not offered.
    Campaign,
    /// Watching a replay: its commands are the recording's.
    Replay,
}

/// Whether a client may summon in this game: a skirmish, or a LAN game
/// where every human runs a build of the same content
/// ([`CAP_KAIJU`]). A retail peer advertises no capabilities, so its
/// presence turns the summon off for the whole game.
pub fn kaiju_armed(game: KaijuGame) -> bool {
    match game {
        KaijuGame::Skirmish => true,
        KaijuGame::Lan(shared) => shared.has(CAP_KAIJU),
        KaijuGame::Campaign | KaijuGame::Replay => false,
    }
}

/// `MSG_IRONDUNES_SUMMON_KAIJU` from `player` at the ground point `at`.
pub fn summon_message(player: usize, at: [f32; 3]) -> GameMessage {
    let mut m = GameMessage::new(
        oxide_hour_logic::kaiju::MSG_IRONDUNES_SUMMON_KAIJU,
        player as i32,
    );
    m.append_location_argument(at);
    m
}
