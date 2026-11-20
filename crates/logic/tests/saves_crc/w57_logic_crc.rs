//! `GameLogic::getCRC`'s light CRC: section order and bytes, the stock
//! `AIData` chain, map.ini override links, caller-supplied AIGroups, and
//! `XferCRC`'s byte-swapped return.
//!
//! See `crates/logic/src/logic_crc.rs`, `reference/ea-GameLogic.cpp:4012-4121`,
//! `reference/ea-AI.cpp:142-168,953-1027`, `reference/ea-AIPathfind.cpp:11067-11106`
//! and `reference/ea-XferCRC.cpp:98-184`.

use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::ai_data::{parse_override_definition, AiData};
use oxide_hour_data::global_data::GlobalData;
use oxide_hour_data::weapon::WeaponStore;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{Ini, LoadType, XferCrc};
use oxide_hour_logic::logic_crc::{logic_crc, write_taidata, MARKER_AI_GROUP, MARKER_TAI_DATA};
use oxide_hour_logic::object::{ObjectList, INVALID_ID};
use oxide_hour_logic::partition::{PartitionManager, ShroudLevel};
use oxide_hour_logic::pathfind::{Pathfinder, PATHFIND_QUEUE_LEN};
use oxide_hour_logic::player::{PlayerList, MAX_PLAYER_COUNT};

/// `XferCRC::addCRC` over one `Xfer::xferImplementation` call, written from
/// the original rather than through [`XferCrc`]: whole words are native
/// little-endian values passed through `htonl`, and the 0-3 trailing bytes
/// are packed little-endian and added without another swap
/// (`reference/ea-XferCRC.cpp:98-168`).
fn add_transfer(crc: &mut u32, data: &[u8]) {
    let whole = data.len() / 4;
    for at in 0..whole {
        let native = u32::from_le_bytes(data[at * 4..at * 4 + 4].try_into().unwrap());
        add(crc, native.swap_bytes());
    }
    let rest = &data[whole * 4..];
    if !rest.is_empty() {
        let mut packed = 0u32;
        for (shift, &byte) in rest.iter().enumerate() {
            packed |= u32::from(byte) << (shift * 8);
        }
        add(crc, packed);
    }
}

fn add(crc: &mut u32, value: u32) {
    let hibit = *crc >> 31;
    *crc = (*crc << 1).wrapping_add(value).wrapping_add(hibit);
}

/// `XferCRC::getCRC`'s `htonl`.
fn finish(crc: u32) -> u32 {
    crc.swap_bytes()
}

/// A world with no objects, one shroud cell, one neutral player and a known
/// seed.
struct World {
    list: ObjectList,
    weapons: WeaponStore,
    random: Random,
    players: PlayerList,
}

fn world() -> World {
    let mut manager = PartitionManager::default();
    manager.init(
        &GlobalData {
            partition_cell_size: 1000.0,
            ..GlobalData::default()
        },
        None,
    );
    let mut list = ObjectList::default();
    list.partition = manager;
    World {
        list,
        weapons: WeaponStore::default(),
        random: Random::new(0x1234_5678),
        players: PlayerList::new(&mut NameKeyGenerator::new()),
    }
}

fn push(log: &mut Vec<Vec<u8>>, bytes: &[u8]) {
    log.push(bytes.to_vec());
}

fn push_i32(log: &mut Vec<Vec<u8>>, value: i32) {
    push(log, &value.to_le_bytes());
}

fn push_u32(log: &mut Vec<Vec<u8>>, value: u32) {
    push(log, &value.to_le_bytes());
}

/// Every transfer `TAiData::crc` makes (`reference/ea-AI.cpp:953-981`): the
/// marker, then 23 four-byte fields and one `Bool` byte. The field order is
/// checked against the parsed stock block in the fixture test.
fn ai_transfers(data: &AiData) -> Vec<Vec<u8>> {
    vec![
        MARKER_TAI_DATA.to_vec(),
        data.structure_seconds.to_le_bytes().to_vec(),
        data.team_seconds.to_le_bytes().to_vec(),
        data.resources_wealthy.to_le_bytes().to_vec(),
        data.resources_poor.to_le_bytes().to_vec(),
        data.force_idle_frames_count.to_le_bytes().to_vec(),
        data.structures_wealthy_mod.to_le_bytes().to_vec(),
        data.team_wealthy_mod.to_le_bytes().to_vec(),
        data.structures_poor_mod.to_le_bytes().to_vec(),
        data.team_poor_mod.to_le_bytes().to_vec(),
        data.team_resources_to_build.to_le_bytes().to_vec(),
        data.guard_inner_modifier_ai.to_le_bytes().to_vec(),
        data.guard_outer_modifier_ai.to_le_bytes().to_vec(),
        data.guard_inner_modifier_human.to_le_bytes().to_vec(),
        data.guard_outer_modifier_human.to_le_bytes().to_vec(),
        data.guard_chase_unit_frames.to_le_bytes().to_vec(),
        data.guard_enemy_scan_rate.to_le_bytes().to_vec(),
        data.guard_enemy_return_scan_rate.to_le_bytes().to_vec(),
        data.alert_range_modifier.to_le_bytes().to_vec(),
        data.aggressive_range_modifier.to_le_bytes().to_vec(),
        data.attack_priority_distance_modifier
            .to_le_bytes()
            .to_vec(),
        data.max_recruit_distance.to_le_bytes().to_vec(),
        data.skirmish_base_defense_extra_distance
            .to_le_bytes()
            .to_vec(),
        data.repulsed_distance.to_le_bytes().to_vec(),
        vec![u8::from(data.enable_repulsors)],
    ]
}

/// The stock Zero Hour `Data/INI/Default/AIData.ini` values of the 24 hashed
/// fields, plus `WallHeight` and `SkirmishGroupFudgeDistance`, which
/// `TAiData::crc` does not transfer. Durations are in milliseconds as the
/// file writes them; `parseDurationUnsignedInt` rounds frames up.
const STOCK_AIDATA: &str = "\
AIData
  StructureSeconds = 0.0
  TeamSeconds = 10
  Wealthy = 7000
  Poor = 2000
  StructuresWealthyRate = 2.0
  StructuresPoorRate = 0.6
  TeamsWealthyRate = 2.0
  TeamsPoorRate = 0.6
  TeamResourcesToStart = 0.1
  GuardInnerModifierAI = 1.1
  GuardOuterModifierAI = 1.333
  GuardInnerModifierHuman = 1.8
  GuardOuterModifierHuman = 2.2
  GuardChaseUnitsDuration = 10000
  GuardEnemyScanRate = 500
  GuardEnemyReturnScanRate = 1000
  AlertRangeModifier = 1.1
  AggressiveRangeModifier = 1.5
  AttackPriorityDistanceModifier = 100.0
  MaxRecruitRadius = 500.0
  SkirmishBaseDefenseExtraDistance = 150.0
  ForceIdleMSEC = 67
  EnableRepulsors = Yes
  RepulsedDistance = 150.0
  WallHeight = 43
  SkirmishGroupFudgeDistance = 5.0
End
";

fn stock_ai_data() -> AiData {
    AiData {
        structure_seconds: 0.0,
        team_seconds: 10.0,
        resources_wealthy: 7000,
        resources_poor: 2000,
        // 67 msec * 30/1000 = 2.01 frames, rounded up.
        force_idle_frames_count: 3,
        structures_wealthy_mod: 2.0,
        team_wealthy_mod: 2.0,
        structures_poor_mod: 0.6,
        team_poor_mod: 0.6,
        team_resources_to_build: 0.1,
        guard_inner_modifier_ai: 1.1,
        guard_outer_modifier_ai: 1.333,
        guard_inner_modifier_human: 1.8,
        guard_outer_modifier_human: 2.2,
        // 10000, 500 and 1000 msec.
        guard_chase_unit_frames: 300,
        guard_enemy_scan_rate: 15,
        guard_enemy_return_scan_rate: 30,
        wall_height: 43.0,
        alert_range_modifier: 1.1,
        aggressive_range_modifier: 1.5,
        attack_priority_distance_modifier: 100.0,
        skirmish_group_fudge_value: 5.0,
        max_recruit_distance: 500.0,
        skirmish_base_defense_extra_distance: 150.0,
        repulsed_distance: 150.0,
        enable_repulsors: true,
        ..AiData::default()
    }
}

/// The exact `TAiData::crc` transfers for the stock values, hand-written
/// from the file and the source field order.
fn stock_ai_transfers() -> Vec<Vec<u8>> {
    vec![
        MARKER_TAI_DATA.to_vec(),
        0.0f32.to_le_bytes().to_vec(),
        10.0f32.to_le_bytes().to_vec(),
        7000i32.to_le_bytes().to_vec(),
        2000i32.to_le_bytes().to_vec(),
        3u32.to_le_bytes().to_vec(),
        2.0f32.to_le_bytes().to_vec(),
        2.0f32.to_le_bytes().to_vec(),
        0.6f32.to_le_bytes().to_vec(),
        0.6f32.to_le_bytes().to_vec(),
        0.1f32.to_le_bytes().to_vec(),
        1.1f32.to_le_bytes().to_vec(),
        1.333f32.to_le_bytes().to_vec(),
        1.8f32.to_le_bytes().to_vec(),
        2.2f32.to_le_bytes().to_vec(),
        300u32.to_le_bytes().to_vec(),
        15u32.to_le_bytes().to_vec(),
        30u32.to_le_bytes().to_vec(),
        1.1f32.to_le_bytes().to_vec(),
        1.5f32.to_le_bytes().to_vec(),
        100.0f32.to_le_bytes().to_vec(),
        500.0f32.to_le_bytes().to_vec(),
        150.0f32.to_le_bytes().to_vec(),
        150.0f32.to_le_bytes().to_vec(),
        vec![1],
    ]
}

/// Every transfer a default pathfinder makes, in `Pathfinder::crc`'s order
/// (`reference/ea-AIPathfind.cpp:11067-11106`): the zero extent (four
/// `Int`s), two `Bool`s, the obsolete `Int`, the ignored obstacle,
/// `PATHFIND_QUEUE_LEN` IDs, head and tail, the wall count, the aliased
/// count 128 times, the wall height and the cumulative cells.
fn push_default_pathfinder(log: &mut Vec<Vec<u8>>) {
    for _ in 0..4 {
        push_i32(log, 0);
    }
    push(log, &[0]);
    push(log, &[0]);
    push_i32(log, 0);
    push_u32(log, INVALID_ID);
    for _ in 0..PATHFIND_QUEUE_LEN {
        push_u32(log, INVALID_ID);
    }
    push_i32(log, 0);
    push_i32(log, 0);
    push_i32(log, 0);
    for _ in 0..128 {
        push_i32(log, 0);
    }
    push(log, &0.0f32.to_le_bytes());
    push_i32(log, 0);
}

/// The whole light-CRC transfer log for [`world`], with the AI transfers
/// appended after the pathfinder as the caller supplies them.
fn expected_log(world: &World, ai: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut log = Vec::new();
    push(&mut log, b"MARKER:Objects");
    push(&mut log, &world.random.seed_crc().to_le_bytes());
    push(&mut log, b"MARKER:ThePartitionManager");

    // One cell: the 16 players' `ShroudLevel`s as one 64-byte block, then
    // x and y, each through its own transfer (`PartitionCell::crc`).
    let shroud = ShroudLevel {
        current: 1,
        active: 0,
    };
    let mut shroud_bytes = Vec::with_capacity(4 * MAX_PLAYER_COUNT);
    for _ in 0..MAX_PLAYER_COUNT {
        shroud_bytes.extend_from_slice(&shroud.current.to_le_bytes());
        shroud_bytes.extend_from_slice(&shroud.active.to_le_bytes());
    }
    push(&mut log, &shroud_bytes);
    push(&mut log, &0i16.to_le_bytes());
    push(&mut log, &0i16.to_le_bytes());

    push(&mut log, b"MARKER:ThePlayerList");
    push_i32(&mut log, world.players.player_count as i32);
    for i in 0..world.players.player_count {
        let player = &world.players.players[i];
        push(&mut log, &[0]);
        push_i32(&mut log, player.skill_points);
        push_i32(&mut log, player.science_purchase_points);
    }

    push(&mut log, b"MARKER:TheAI");
    push_default_pathfinder(&mut log);
    for chunk in ai {
        push(&mut log, chunk);
    }
    log
}

fn digest_log(log: &[Vec<u8>]) -> u32 {
    let mut crc = 0u32;
    for chunk in log {
        add_transfer(&mut crc, chunk);
    }
    finish(crc)
}

#[test]
fn stock_aidata_parses_into_the_exact_taidata_crc_bytes() {
    let mut data = GameData::default();
    data.load_ini(STOCK_AIDATA.as_bytes(), LoadType::Overwrite, None)
        .unwrap();

    // Every hashed field maps to the parsed value with the source's type:
    // Real for the reals, Int for Wealthy/Poor, UnsignedInt for durations
    // and the Bool as one byte.
    assert_eq!(data.ai_data, stock_ai_data());
    assert_eq!(data.ai_data.force_idle_frames_count, 3);
    assert_eq!(data.ai_data.guard_chase_unit_frames, 300);
    assert_eq!(data.ai_data.guard_enemy_scan_rate, 15);
    assert_eq!(data.ai_data.guard_enemy_return_scan_rate, 30);

    let expected = stock_ai_transfers();
    assert_eq!(expected.len(), 25, "one marker and 24 crc fields");
    assert_eq!(expected[0], MARKER_TAI_DATA);
    let bytes: usize = expected.iter().map(Vec::len).sum();
    assert_eq!(bytes, 14 + 23 * 4 + 1);
    assert_eq!(ai_transfers(&data.ai_data), expected);

    let mut actual = XferCrc::new();
    write_taidata(&data.ai_data, &mut actual);
    assert_eq!(actual.crc(), digest_log(&expected));

    // WallHeight and SkirmishGroupFudgeDistance are parsed but not hashed.
    let mut other = data.ai_data.clone();
    other.wall_height = 999.0;
    other.skirmish_group_fudge_value = 999.0;
    let mut other_crc = XferCrc::new();
    write_taidata(&other, &mut other_crc);
    assert_eq!(other_crc.crc(), actual.crc());
}

#[test]
fn a_parsed_map_override_is_hashed_ahead_of_the_base_link() {
    let mut data = GameData::default();
    data.load_ini(STOCK_AIDATA.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let base = data.ai_data.clone();

    // `INI_LOAD_CREATE_OVERRIDES` + `AI::newOverride`: copy the current
    // head, then parse the block over the copy. Omitted fields keep the
    // copied values.
    let text = b"AIData\n  Wealthy = 9000\nEnd\n";
    let mut ini = Ini::new(text, LoadType::CreateOverrides, None);
    let mut override_link: Option<AiData> = None;
    ini.parse_blocks(|block, ini| {
        if block == b"AIData" {
            override_link = Some(parse_override_definition(
                ini,
                &base,
                &data.sciences,
                &mut data.name_keys,
            )?);
        }
        Ok(())
    })
    .unwrap();
    let link = override_link.expect("the AIData block parsed");
    assert_eq!(link.resources_wealthy, 9000);
    assert_eq!(link.resources_poor, base.resources_poor);
    assert_eq!(link.guard_enemy_scan_rate, base.guard_enemy_scan_rate);

    let world = world();
    let mut ai_log = ai_transfers(&link);
    ai_log.extend(ai_transfers(&base));
    let expected = digest_log(&expected_log(&world, &ai_log));
    let actual = logic_crc(
        &world.list,
        &world.weapons,
        &world.random,
        &world.players,
        &base,
        std::slice::from_ref(&link),
        &mut |_| {},
    );
    assert_eq!(actual, expected);
    assert_ne!(
        actual,
        logic_crc(
            &world.list,
            &world.weapons,
            &world.random,
            &world.players,
            &base,
            &[],
            &mut |_| {},
        )
    );
}

#[test]
fn a_tiny_world_matches_the_hand_computed_add_crc_over_its_exact_sections() {
    let world = world();
    let base = AiData::default();
    let log = expected_log(&world, &ai_transfers(&base));
    let expected = digest_log(&log);

    let actual = logic_crc(
        &world.list,
        &world.weapons,
        &world.random,
        &world.players,
        &base,
        &[],
        &mut |_| {},
    );
    assert_eq!(actual, expected);
    assert_eq!(actual, 0xCC1A_B3F6);

    // The section bytes themselves: the empty object section is the marker
    // alone; the partition section is one shroud block and a zero coordinate
    // pair; the player section is count 1 and a zero neutral player.
    assert_eq!(log[0], b"MARKER:Objects");
    assert_eq!(log[1], world.random.seed_crc().to_le_bytes());
    assert_eq!(log[2], b"MARKER:ThePartitionManager");
    assert_eq!(log[3].len(), 64);
    assert_eq!(log[3][..4], [1, 0, 0, 0]);
    assert_eq!(log[4], [0, 0]);
    assert_eq!(log[5], [0, 0]);
    assert_eq!(log[6], b"MARKER:ThePlayerList");
    assert_eq!(log[7], 1i32.to_le_bytes());
    assert_eq!(log[8], [0]);
    assert_eq!(log[9], 0i32.to_le_bytes());
    assert_eq!(log[10], 0i32.to_le_bytes());
    assert_eq!(log[11], b"MARKER:TheAI");
}

#[test]
fn the_loaded_chain_writes_overrides_newest_first_then_the_base_link() {
    let world = world();
    let base = AiData {
        resources_wealthy: 7000,
        ..AiData::default()
    };
    let first_override = AiData {
        resources_wealthy: 4000,
        ..base.clone()
    };
    let second_override = AiData {
        resources_wealthy: 9000,
        ..base.clone()
    };

    // The slice keeps load order. `AI::newOverride` copies each new parse
    // ahead of the previous head, so the chain is second, first, base.
    let mut ai_log = Vec::new();
    ai_log.extend(ai_transfers(&second_override));
    ai_log.extend(ai_transfers(&first_override));
    ai_log.extend(ai_transfers(&base));

    let expected = digest_log(&expected_log(&world, &ai_log));
    let actual = logic_crc(
        &world.list,
        &world.weapons,
        &world.random,
        &world.players,
        &base,
        &[first_override.clone(), second_override.clone()],
        &mut |_| {},
    );
    assert_eq!(actual, expected);
    assert_ne!(
        actual,
        logic_crc(
            &world.list,
            &world.weapons,
            &world.random,
            &world.players,
            &base,
            &[],
            &mut |_| {}
        )
    );
    // Swapping the load order swaps the chain order.
    assert_ne!(
        actual,
        logic_crc(
            &world.list,
            &world.weapons,
            &world.random,
            &world.players,
            &base,
            &[second_override, first_override],
            &mut |_| {}
        )
    );
}

#[test]
fn caller_supplied_aigroups_follow_the_taidata_chain() {
    let world = world();
    let base = AiData::default();
    let mut ai_log = ai_transfers(&base);

    // `AIGroup::crc`: marker, each member ID (stale INVALID_ID for null
    // entries), m_memberListSize, leader, speed, dirty and id.
    let members = [11u32, INVALID_ID, 13];
    ai_log.push(MARKER_AI_GROUP.to_vec());
    for member in members {
        ai_log.push(member.to_le_bytes().to_vec());
    }
    ai_log.push(3u32.to_le_bytes().to_vec());
    ai_log.push(INVALID_ID.to_le_bytes().to_vec());
    ai_log.push(4.5f32.to_le_bytes().to_vec());
    ai_log.push(vec![1]);
    ai_log.push(7u32.to_le_bytes().to_vec());

    let expected = digest_log(&expected_log(&world, &ai_log));
    let actual = logic_crc(
        &world.list,
        &world.weapons,
        &world.random,
        &world.players,
        &base,
        &[],
        &mut |crc| {
            crc.xfer_ascii_string(MARKER_AI_GROUP);
            for member in members {
                crc.xfer_u32(member);
            }
            crc.xfer_u32(3);
            crc.xfer_u32(INVALID_ID);
            crc.xfer_f32(4.5);
            crc.xfer_bool(true);
            crc.xfer_u32(7);
        },
    );
    assert_eq!(actual, expected);
}

#[test]
fn a_dequeued_request_advances_the_hashed_ring_head_and_clears_its_slot() {
    let mut pathfinder = Pathfinder::default();
    for id in [7u32, 8, 9] {
        pathfinder.queue.push(id);
    }
    assert_eq!(pathfinder.take_request(), Some(7));
    assert_eq!(pathfinder.take_request(), Some(8));
    assert_eq!(pathfinder.queue, vec![9]);
    assert_eq!(pathfinder.queue_head, 2);

    // Retail's ring after two dequeues: slots 0 and 1 cleared, slot 2 holds
    // 9, all other slots invalid, head 2 and tail 3
    // (`reference/ea-AIPathfind.cpp:5928-5942`).
    let mut ring = vec![INVALID_ID; PATHFIND_QUEUE_LEN];
    ring[2] = 9;
    let mut expected = 0u32;
    for value in [0i32, 0, 0, 0] {
        add_transfer(&mut expected, &value.to_le_bytes());
    }
    add_transfer(&mut expected, &[0]);
    add_transfer(&mut expected, &[0]);
    add_transfer(&mut expected, &0i32.to_le_bytes());
    add_transfer(&mut expected, &INVALID_ID.to_le_bytes());
    for id in &ring {
        add_transfer(&mut expected, &id.to_le_bytes());
    }
    add_transfer(&mut expected, &2i32.to_le_bytes());
    add_transfer(&mut expected, &3i32.to_le_bytes());
    add_transfer(&mut expected, &0i32.to_le_bytes());
    for _ in 0..128 {
        add_transfer(&mut expected, &0i32.to_le_bytes());
    }
    add_transfer(&mut expected, &0.0f32.to_le_bytes());
    add_transfer(&mut expected, &0i32.to_le_bytes());

    let mut crc = XferCrc::new();
    pathfinder.crc(&mut crc);
    assert_eq!(crc.crc(), finish(expected));

    // The old FIFO reading (head 0, entries packed at the front) is a
    // different digest after a dequeue, which is the retail mismatch this
    // ring state fixes.
    let mut old_style = pathfinder.clone();
    old_style.queue_head = 0;
    let mut crc = XferCrc::new();
    old_style.crc(&mut crc);
    assert_ne!(crc.crc(), finish(expected));

    // Wrapping is modulo the 512-slot ring, as the original's increment is.
    let mut wrapped = Pathfinder {
        queue_head: (PATHFIND_QUEUE_LEN - 1) as i32,
        queue: vec![42],
        ..Pathfinder::default()
    };
    assert_eq!(wrapped.take_request(), Some(42));
    assert_eq!(wrapped.queue_head, 0);
    assert!(wrapped.take_request().is_none());
    assert_eq!(wrapped.queue_head, 0);
}
