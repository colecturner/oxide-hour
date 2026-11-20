// Based on EA's AI.cpp and AIGroup.cpp; see reference/ea-AI.cpp and
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AI::crc`'s `TAiData` and `AIGroup` blocks: the bytes `GameLogic::getCRC`
//! feeds to its light `XferCRC` after the pathfinder snapshot and before the
//! frame's result is returned (`reference/ea-AI.cpp:1001-1027`,
//! `AIGroup.cpp:3276-3300`).
//!
//! The caller writes the pathfinder first, then calls [`crc_ai`]; the AI
//! section is the last part of the frame digest. `AIPlayer`, `Team`,
//! `TerrainLogic` and the script engine add no bytes.
//!
//! With a [`CrcDebug`] sink the community build's section lines are
//! recorded (`reference/community-AI.cpp:962-1035`,
//! `reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:3322-3347`).
use crate::ai::group::AiGroups;
use crate::logic_crc::{with_crc_debug, CrcDebug};
use crate::object::INVALID_ID;
use oxide_hour_data::ai_data::AiData;
use oxide_hour_formats::ini::XferCrc;

/// `TAiData::crc`: 24 fields in the original's order
/// (`reference/ea-AI.cpp:953-981`). `m_wallHeight`,
/// `m_skirmishGroupFudgeValue` and the remaining non-CRC fields are absent,
/// and `m_enableRepulsors` is the single trailing `Bool`.
pub fn crc_ai_data(data: &AiData, crc: &mut XferCrc) {
    crc_ai_data_with_debug(data, crc, None);
}

/// [`crc_ai_data`] with the community build's TAiData line.
pub fn crc_ai_data_with_debug(data: &AiData, crc: &mut XferCrc, mut debug: Option<&mut CrcDebug>) {
    crc.xfer_f32(data.structure_seconds);
    crc.xfer_f32(data.team_seconds);
    crc.xfer_i32(data.resources_wealthy);
    crc.xfer_i32(data.resources_poor);
    crc.xfer_u32(data.force_idle_frames_count);
    crc.xfer_f32(data.structures_wealthy_mod);
    crc.xfer_f32(data.team_wealthy_mod);
    crc.xfer_f32(data.structures_poor_mod);
    crc.xfer_f32(data.team_poor_mod);
    crc.xfer_f32(data.team_resources_to_build);
    crc.xfer_f32(data.guard_inner_modifier_ai);
    crc.xfer_f32(data.guard_outer_modifier_ai);
    crc.xfer_f32(data.guard_inner_modifier_human);
    crc.xfer_f32(data.guard_outer_modifier_human);
    crc.xfer_u32(data.guard_chase_unit_frames);
    crc.xfer_u32(data.guard_enemy_scan_rate);
    crc.xfer_u32(data.guard_enemy_return_scan_rate);
    crc.xfer_f32(data.alert_range_modifier);
    crc.xfer_f32(data.aggressive_range_modifier);
    crc.xfer_f32(data.attack_priority_distance_modifier);
    crc.xfer_f32(data.max_recruit_distance);
    crc.xfer_f32(data.skirmish_base_defense_extra_distance);
    crc.xfer_f32(data.repulsed_distance);
    crc.xfer_bool(data.enable_repulsors);
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC after AI TAiData for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }
}

/// The `TAiData` chain in `AI::crc` order: `m_aiData` first, each
/// `m_next` after it (`reference/ea-AI.cpp:1003-1011`). The port keeps one
/// merged `AiData` for a stock game; a map's `AIData` overrides push links on
/// the head, so callers with overrides pass them newest first.
pub fn crc_ai_data_chain(chain: &[AiData], crc: &mut XferCrc) {
    crc_ai_data_chain_with_debug(chain, crc, None);
}

/// [`crc_ai_data_chain`] with the community build's TAiData lines.
pub fn crc_ai_data_chain_with_debug(
    chain: &[AiData],
    crc: &mut XferCrc,
    mut debug: Option<&mut CrcDebug>,
) {
    for data in chain {
        crc.xfer_ascii_string(b"MARKER:TAiData");
        crc_ai_data_with_debug(data, crc, debug.as_deref_mut());
    }
}

/// `AIGroup::crc`: marker, every member id in `m_memberList` order,
/// `m_memberListSize`, the stale `INVALID_ID` leader, `m_speed`, `m_dirty`
/// and `m_id` (`AIGroup.cpp:3276-3300`). A member id is transferred as an
/// `ObjectID`, four bytes, not a snapshot.
pub fn crc_ai_group(group: &crate::ai::group::AiGroup, crc: &mut XferCrc) {
    crc_ai_group_with_debug(group, crc, None);
}

/// [`crc_ai_group`] with the community build's per-field lines.
pub fn crc_ai_group_with_debug(
    group: &crate::ai::group::AiGroup,
    crc: &mut XferCrc,
    mut debug: Option<&mut CrcDebug>,
) {
    crc.xfer_ascii_string(b"MARKER:AIGroup");
    for &member in group.members() {
        crc.xfer_u32(member);
        if let Some(debug) = debug.as_mut() {
            debug.log(format!(
                "CRC after AI AIGroup m_memberList for frame {} is 0x{:08X}",
                debug.frame,
                crc.crc()
            ));
        }
    }
    crc.xfer_u32(group.member_list_size());
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC after AI AIGroup m_memberListSize for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }
    crc.xfer_u32(INVALID_ID);
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC after AI AIGroup m_leader for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }
    crc.xfer_f32(group.speed());
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC after AI AIGroup m_speed for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }
    crc.xfer_bool(group.dirty());
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC after AI AIGroup m_dirty for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }
    crc.xfer_u32(group.id());
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC after AI AIGroup m_id ({}) for frame {} is 0x{:08X}",
            group.id(),
            debug.frame,
            crc.crc()
        ));
    }
}

/// Every live group in `m_groupList` order; `AI::crc` skips null entries, and
/// the port has none.
pub fn crc_ai_groups(groups: &AiGroups, crc: &mut XferCrc) {
    with_crc_debug(|debug| crc_ai_groups_with_debug(groups, crc, debug));
}

/// [`crc_ai_groups`] with an explicit sink.
pub fn crc_ai_groups_with_debug(
    groups: &AiGroups,
    crc: &mut XferCrc,
    mut debug: Option<&mut CrcDebug>,
) {
    for group in groups.list() {
        crc_ai_group_with_debug(group, crc, debug.as_deref_mut());
    }
}

/// The two AI blocks `AI::crc` writes after its pathfinder snapshot
/// (`reference/ea-AI.cpp:1001-1027`): every `TAiData` link, then every live
/// `AIGroup` in creation order.
pub fn crc_ai(chain: &[AiData], groups: &AiGroups, crc: &mut XferCrc) {
    crc_ai_data_chain(chain, crc);
    crc_ai_groups(groups, crc);
}
