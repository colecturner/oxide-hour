// Based on EA's GameLogic.cpp, AI.cpp and XferCRC.cpp; see
// reference/ea-GameLogic.cpp, reference/ea-AI.cpp and reference/ea-XferCRC.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::getCRC` with the light `XferCRC`: the frame digest retail
//! records as `MSG_LOGIC_CRC`, over objects, the game-logic random seed, the
//! partition manager, the player list and the AI, in that order
//! (`reference/ea-GameLogic.cpp:4012-4121`).
//!
//! The AI section is the pathfinder snapshot followed by the loaded
//! `TAiData` chain and every persistent `AIGroup`
//! (`reference/ea-AI.cpp:1001-1027`). The pathfinder lives in
//! [`crate::object::ObjectList`], so this function writes it. The chain comes
//! from the `AiData` the game loaded (`GameData::ai_data`, the value
//! `NewObjectContext::ai_data` uses) and from the map.ini override links the
//! caller keeps in load order: the original's `AI::newOverride` pushes each
//! parsed override ahead of the link it copied, so the chain is the overrides
//! newest first, then `ai_data` (`reference/ea-AI.cpp:383-410,421-437`).
//! AIGroups have no home in the port yet; the caller appends their
//! `MARKER:AIGroup` transfers after every `TAiData` link through the
//! `ai_groups` closure.
//!
//! `XferCRC` adds each transfer's whole 4-byte words and its 0-3 trailing
//! bytes separately, so the closure must make the same separate transfers
//! the original makes; concatenating a section into one slice would change
//! the digest. The final value is `XferCRC::getCRC`'s byte-swapped `htonl`.
use crate::art::object_crc::crc_object_list;
use crate::object::ObjectList;
use crate::player::PlayerList;
use crate::team::player_crc::crc_player_list;
use iron_dunes_core::random::Random;
use iron_dunes_data::ai_data::AiData;
use iron_dunes_data::weapon::WeaponStore;
use iron_dunes_formats::ini::XferCrc;

/// The marker before every linked `TAiData` (`reference/ea-AI.cpp:1012`).
pub const MARKER_TAI_DATA: &[u8] = b"MARKER:TAiData";
/// The marker before every persistent `AIGroup` (`reference/ea-AI.cpp:1023`).
pub const MARKER_AI_GROUP: &[u8] = b"MARKER:AIGroup";

/// `GameLogic::getCRC` in CRC mode: objects, seed, partition manager,
/// player list and AI, in retail order, and `XferCRC::getCRC`'s `htonl` of
/// the running value.
///
/// `ai_data` is the loaded `AIData` block. `ai_overrides` are map.ini
/// override links in load order (oldest first, as a port appends them); the
/// original's list is newest first, so they are written in reverse and then
/// `ai_data`. `ai_groups` appends the AIGroup transfers after the
/// `TAiData` chain, each `MARKER:AIGroup` followed by the group's fields.
pub fn logic_crc(
    list: &ObjectList,
    weapons: &WeaponStore,
    random: &Random,
    players: &PlayerList,
    ai_data: &AiData,
    ai_overrides: &[AiData],
    ai_groups: &mut dyn FnMut(&mut XferCrc),
) -> u32 {
    let mut crc = XferCrc::new();

    // "MARKER:Objects", then m_objList newest first
    // (`reference/ea-GameLogic.cpp:4054-4059`).
    crc_object_list(list, weapons, &mut crc);

    // GetGameLogicRandomSeedCRC, then xferUnsignedInt under XFER_CRC
    // (`reference/ea-GameLogic.cpp:4060-4073`).
    crc.xfer_u32(random.seed_crc());

    // "MARKER:ThePartitionManager" + PartitionManager::crc
    // (`reference/ea-GameLogic.cpp:4074-4076`).
    crc.xfer_ascii_string(b"MARKER:ThePartitionManager");
    list.partition.crc(&mut crc);

    // "MARKER:ThePlayerList" + PlayerList::crc
    // (`reference/ea-GameLogic.cpp:4096-4098`).
    crc.xfer_ascii_string(b"MARKER:ThePlayerList");
    crc_player_list(players, &mut crc);

    // "MARKER:TheAI", AI::crc's pathfinder snapshot, then the TAiData chain
    // and the AIGroups (`reference/ea-GameLogic.cpp:4104-4106`,
    // `reference/ea-AI.cpp:1001-1027`).
    crc.xfer_ascii_string(b"MARKER:TheAI");
    list.pathfinder.crc(&mut crc);
    // `m_aiData` is newest first: each override was copied ahead of the
    // link it overrode. The slice keeps load order, so walk it backwards.
    for override_data in ai_overrides.iter().rev() {
        write_taidata(override_data, &mut crc);
    }
    write_taidata(ai_data, &mut crc);
    ai_groups(&mut crc);

    // `XferCRC::getCRC` returns htonl(m_crc) (`reference/ea-XferCRC.cpp:179-184`).
    crc.crc()
}

/// `TAiData::crc` (`reference/ea-AI.cpp:953-981`): the marker, then the 24
/// fields in the original's order. `m_wallHeight`, the side info, the build
/// lists and the other non-CRC fields are not transferred.
pub fn write_taidata(data: &AiData, crc: &mut XferCrc) {
    crc.xfer_ascii_string(MARKER_TAI_DATA);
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
}
