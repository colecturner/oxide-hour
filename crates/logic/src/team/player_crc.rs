// Based on EA's Player.cpp and PlayerList.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PlayerList::crc` and `Player::crc`: the players' part of the light CRC,
//! in retail 1.04's order. `PlayerList::crc` adds the count as an `Int`
//! then each player below it; `Player::crc` adds the battle-plan presence
//! `Bool`, the skill points and the science purchase points.
use crate::player::{Player, PlayerList};
use iron_dunes_formats::ini::XferCrc;

/// Add `PlayerList::crc` (`reference/ea-PlayerList.cpp:443-449`) to `crc`:
/// `m_playerCount` as an `Int`, then `m_players[0..m_playerCount]` in
/// order. The neutral player 0 is included; slots at or past the count are
/// not visited.
pub fn crc_player_list(players: &PlayerList, crc: &mut XferCrc) {
    crc.xfer(&(players.player_count as i32).to_le_bytes());
    for i in 0..players.player_count {
        crc_player(&players.players[i], crc);
    }
}

/// Add `Player::crc` (`reference/ea-Player.cpp:3971-3992`) to `crc`.
///
/// The original first adds `m_battlePlanBonuses != NULL` as a `Bool` (one
/// byte in `XferCRC`, `reference/ea-BaseType.h:132`) and, only when it is
/// set, the bonuses' armor scalar, sight range scalar, bombardment,
/// hold-the-line, search-and-destroy, valid kinds and invalid kinds. This
/// port does not model `m_battlePlanBonuses`, so the presence flag is
/// always false and no bonus state follows. That is retail-identical for a
/// game without a strategy center battle plan, but a battle-plan game would
/// hash its bonuses too (an unresolved difference, see COMPATIBILITY.md).
///
/// The original then adds `m_skillPoints` and `m_sciencePurchasePoints`,
/// both `Int`s, and nothing else: `m_skillPointsModifier`, money, upgrades,
/// sciences, relations and the other `Player::xfer` fields are not in the
/// CRC.
fn crc_player(player: &Player, crc: &mut XferCrc) {
    crc.xfer(&[0]);
    crc.xfer(&player.skill_points.to_le_bytes());
    crc.xfer(&player.science_purchase_points.to_le_bytes());
}
