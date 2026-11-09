// Based on EA's Player.cpp and PlayerList.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PlayerList::crc` and `Player::crc`: the players' part of the light CRC,
//! in retail 1.04's order. `PlayerList::crc` adds the count as an `Int`
//! then each player below it; `Player::crc` adds the battle-plan presence
//! `Bool`, the allocated plan bonuses, the skill points and the science
//! purchase points.
use crate::player::{Player, PlayerList};
use iron_dunes_formats::ini::XferCrc;

/// Add `PlayerList::crc` (`reference/ea-PlayerList.cpp:443-449`) to `crc`:
/// `m_playerCount` as an `Int`, then `m_players[0..m_playerCount]` in
/// order. The neutral player 0 is included; slots at or past the count are
/// not visited.
pub fn crc_player_list(players: &PlayerList, crc: &mut XferCrc) {
    crc.xfer_i32(players.player_count as i32);
    for i in 0..players.player_count {
        crc_player(&players.players[i], crc);
    }
}

/// `KindOfMaskType::xfer` in CRC mode (`reference/ea-BitFlagsIO.h:156-231`).
///
/// It first calls `Xfer::xferVersion`, which hashes the one-byte version
/// `1`, and then `xferUser(this, sizeof(this))`. On the 32-bit retail build
/// `sizeof(this)` is the pointer's four bytes, i.e. the first word of the
/// underlying `std::bitset`, whose bit 0 is `KindOf` index 0. So only the
/// low 32 mask bits are hashed, as one full big-endian word.
fn xfer_kind_of(crc: &mut XferCrc, mask: u128) {
    crc.xfer_u8(1);
    crc.xfer_u32(mask as u32);
}

/// Add `Player::crc` (`reference/ea-Player.cpp:3971-3992`) to `crc`.
///
/// The original first adds `m_battlePlanBonuses != NULL` as a `Bool` (one
/// byte in `XferCRC`, `reference/ea-BaseType.h:132`). When allocated it
/// adds the fields in `crc`'s order, which is not the struct's order:
/// armor scalar, sight range scalar, bombardment, hold-the-line,
/// search-and-destroy, valid kinds and invalid kinds. The allocation is
/// permanent once a strategy-center plan first activates; packing the last
/// plan only zeroes the fields, so the presence byte stays set.
///
/// The original then adds `m_skillPoints` and `m_sciencePurchasePoints`,
/// both `Int`s, and nothing else: `m_skillPointsModifier`, money, upgrades,
/// sciences, relations and the other `Player::xfer` fields are not in the
/// CRC.
fn crc_player(player: &Player, crc: &mut XferCrc) {
    crc.xfer_bool(player.battle_plan_bonuses.is_some());
    if let Some(bonus) = &player.battle_plan_bonuses {
        crc.xfer_f32(bonus.armor_scalar);
        crc.xfer_f32(bonus.sight_range_scalar);
        crc.xfer_i32(bonus.bombardment);
        crc.xfer_i32(bonus.hold_the_line);
        crc.xfer_i32(bonus.search_and_destroy);
        xfer_kind_of(crc, bonus.valid_kind_of);
        xfer_kind_of(crc, bonus.invalid_kind_of);
    }
    crc.xfer_i32(player.skill_points);
    crc.xfer_i32(player.science_purchase_points);
}
