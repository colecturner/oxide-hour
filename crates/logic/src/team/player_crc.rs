// Based on EA's Player.cpp and PlayerList.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PlayerList::crc` and `Player::crc`: the players' part of the light CRC,
//! in retail 1.04's order. `PlayerList::crc` adds the count as an `Int`
//! then each player below it; `Player::crc` adds the battle-plan presence
//! `Bool`, the allocated plan bonuses, the skill points and the science
//! purchase points.
//!
//! With a [`CrcDebug`] sink the community build's
//! `Player %d[%ls] %s battle plans` line and, when a plan is allocated,
//! its `dumpBattlePlanBonuses()` line are recorded
//! (`reference/community-Player.cpp:4010-4037`).
use crate::logic_crc::{format_real_g, CrcDebug};
use crate::player::{BattlePlanBonuses, Player, PlayerList};
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_formats::ini::XferCrc;

/// Add `PlayerList::crc` (`reference/ea-PlayerList.cpp:443-449`) to `crc`:
/// `m_playerCount` as an `Int`, then `m_players[0..m_playerCount]` in
/// order. The neutral player 0 is included; slots at or past the count are
/// not visited.
pub fn crc_player_list(players: &PlayerList, crc: &mut XferCrc) {
    crc_player_list_with_debug(players, crc, None);
}

/// [`crc_player_list`] with the community build's player log lines.
pub fn crc_player_list_with_debug(
    players: &PlayerList,
    crc: &mut XferCrc,
    mut debug: Option<&mut CrcDebug>,
) {
    crc.xfer_i32(players.player_count as i32);
    for i in 0..players.player_count {
        crc_player_with_debug(&players.players[i], crc, debug.as_deref_mut());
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
fn crc_player_with_debug(player: &Player, crc: &mut XferCrc, mut debug: Option<&mut CrcDebug>) {
    let has_battle_plan = player.battle_plan_bonuses.is_some();
    crc.xfer_bool(has_battle_plan);
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "Player {}[{}] {} battle plans",
            player.index,
            String::from_utf16_lossy(&player.display_name),
            if has_battle_plan {
                "has"
            } else {
                "doesn't have"
            }
        ));
        if let Some(bonus) = &player.battle_plan_bonuses {
            debug.log(battle_plan_dump_line(player, bonus));
        }
    }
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

/// The community build's `dumpBattlePlanBonuses()` line
/// (`reference/community-Player.cpp:177-186,4018`). The original prints
/// `__FILE__` and `__LINE__`; the port uses the pinned source's name.
fn battle_plan_dump_line(player: &Player, bonus: &BattlePlanBonuses) -> String {
    format!(
        "dumpBattlePlanBonuses() Player.cpp:4018 m_battlePlanBonuses   Player {}[{}] object -1(<No Name>) armor:{}/{:08X} bombardment:{}, holdTheLine:{}, searchAndDestroy:{} sight:{}/{:08X}, valid:{} invalid:{}",
        player.index,
        String::from_utf16_lossy(&player.display_name),
        format_real_g(bonus.armor_scalar),
        bonus.armor_scalar.to_bits(),
        bonus.bombardment,
        bonus.hold_the_line,
        bonus.search_and_destroy,
        format_real_g(bonus.sight_range_scalar),
        bonus.sight_range_scalar.to_bits(),
        kind_of_mask_as_string(bonus.valid_kind_of),
        kind_of_mask_as_string(bonus.invalid_kind_of)
    )
}

/// `kindofMaskAsAsciiString`: set bit names joined by `|`, or
/// `KINDOF_INVALID` when empty (`reference/community-Player.cpp:160-176`).
fn kind_of_mask_as_string(mask: u128) -> String {
    let mut names = String::new();
    for (index, name) in KIND_OF_NAMES.iter().enumerate() {
        if mask & (1u128 << index) != 0 {
            if !names.is_empty() {
                names.push('|');
            }
            names.push_str(name);
        }
    }
    if names.is_empty() {
        "KINDOF_INVALID".to_string()
    } else {
        names
    }
}
