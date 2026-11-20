//! The optional CRC debug sink: the community build's `-LogObjectCRCs`
//! text is recorded without changing any hashed bytes.
//!
//! See `crates/logic/src/logic_crc.rs`,
//! `reference/community-GameLogic.cpp:4184-4254`,
//! `reference/community-AIPathfind.cpp:7440-7493`,
//! `reference/community-AI.cpp:962-1035` and
//! `reference/community-Player.cpp:4010-4037`.

use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::ai_data::AiData;
use oxide_hour_data::weapon::WeaponStore;
use oxide_hour_formats::ini::XferCrc;
use oxide_hour_logic::ai::group::AiGroups;
use oxide_hour_logic::ai_crc::crc_ai_group_with_debug;
use oxide_hour_logic::logic_crc::{
    format_real_g, logic_crc, set_crc_debug, take_crc_debug, CrcDebug,
};
use oxide_hour_logic::object::ObjectList;
use oxide_hour_logic::pathfind::Pathfinder;
use oxide_hour_logic::player::PlayerList;
use oxide_hour_logic::team::player_crc::{crc_player_list, crc_player_list_with_debug};

#[test]
fn real_g_matches_c_printf() {
    assert_eq!(format_real_g(1.0), "1");
    assert_eq!(format_real_g(250.0), "250");
    assert_eq!(format_real_g(5000.0), "5000");
    assert_eq!(format_real_g(0.5), "0.5");
    assert_eq!(format_real_g(0.0001), "0.0001");
    assert_eq!(format_real_g(0.00001), "1e-05");
    assert_eq!(format_real_g(1_000_000.0), "1e+06");
    assert_eq!(format_real_g(1_234_567.0), "1.23457e+06");
    assert_eq!(format_real_g(-0.0), "-0");
    // The retail CRT rounds an exact tie away from zero (366648 frame 3816).
    assert_eq!(format_real_g(1945.625), "1945.63");
    assert_eq!(format_real_g(-0.125), "-0.125");
    assert_eq!(format_real_g(999_999.5), "1e+06");
    assert_eq!(format_real_g(1.0 / 3.0), "0.333333");
}

#[test]
fn pathfinder_debug_logs_every_community_field() {
    let pathfinder = Pathfinder::default();
    let mut plain = XferCrc::new();
    let plain_crc = pathfinder.crc(&mut plain);

    let mut crc = XferCrc::new();
    let mut debug = CrcDebug::new(100);
    let logged_crc = pathfinder.crc_with_debug(&mut crc, Some(&mut debug));
    assert_eq!(plain_crc, logged_crc);
    assert_eq!(debug.lines[0], "Pathfinder::crc() on frame 100");
    assert_eq!(debug.lines[1], "beginning CRC: 00000000");
    let fields = [
        "m_extent:",
        "m_isMapReady:",
        "m_isTunneling:",
        "m_ignoreObstacleID:",
        "m_queuedPathfindRequests:",
        "m_queuePRHead:",
        "m_queuePRTail:",
        "m_numWallPieces:",
        "m_wallPieces:",
        "m_wallHeight:",
        "m_cumulativeCellsAllocated:",
    ];
    assert_eq!(debug.lines.len(), 2 + fields.len());
    for (line, field) in debug.lines[2..].iter().zip(fields) {
        assert!(
            line.starts_with(field),
            "{line:?} does not start with {field:?}"
        );
    }
}

#[test]
fn ai_group_debug_logs_members_and_fields() {
    let mut groups = AiGroups::new();
    let group_id = groups.create_group();
    assert!(groups.add_member(group_id, 11));
    assert!(groups.add_member(group_id, 13));
    let group = groups.group(group_id).expect("the group exists");

    let mut crc = XferCrc::new();
    let mut debug = CrcDebug::new(100);
    crc_ai_group_with_debug(group, &mut crc, Some(&mut debug));
    assert_eq!(debug.lines.len(), 7);
    for line in &debug.lines[0..2] {
        assert!(line.starts_with("CRC after AI AIGroup m_memberList for frame 100 is 0x"));
    }
    assert!(debug.lines[2].starts_with("CRC after AI AIGroup m_memberListSize for frame 100 is 0x"));
    assert!(debug.lines[3].starts_with("CRC after AI AIGroup m_leader for frame 100 is 0x"));
    assert!(debug.lines[4].starts_with("CRC after AI AIGroup m_speed for frame 100 is 0x"));
    assert!(debug.lines[5].starts_with("CRC after AI AIGroup m_dirty for frame 100 is 0x"));
    assert!(debug.lines[6].starts_with(&format!(
        "CRC after AI AIGroup m_id ({group_id}) for frame 100 is 0x"
    )));
}

#[test]
fn player_debug_logs_battle_plan_presence_without_changing_the_crc() {
    let mut keys = NameKeyGenerator::new();
    let players = PlayerList::new(&mut keys);

    let mut plain = XferCrc::new();
    crc_player_list(&players, &mut plain);

    let mut crc = XferCrc::new();
    let mut debug = CrcDebug::new(100);
    crc_player_list_with_debug(&players, &mut crc, Some(&mut debug));
    assert_eq!(plain.crc(), crc.crc());
    assert_eq!(debug.lines, vec!["Player 0[] doesn't have battle plans"]);
}

#[test]
fn logic_crc_ambient_sink_records_the_community_section_order() {
    let list = ObjectList::default();
    let weapons = WeaponStore::default();
    let random = Random::new(0);
    let mut keys = NameKeyGenerator::new();
    let players = PlayerList::new(&mut keys);
    let ai_data = AiData::default();

    let plain = logic_crc(
        &list,
        &weapons,
        &random,
        &players,
        &ai_data,
        &[],
        &mut |_| {},
    );

    set_crc_debug(Some(CrcDebug::new(7)));
    let logged = logic_crc(
        &list,
        &weapons,
        &random,
        &players,
        &ai_data,
        &[],
        &mut |_| {},
    );
    let debug = take_crc_debug().expect("the sink is restored for the caller");
    assert_eq!(plain, logged);
    let expected = [
        "CRC at start of frame 7 is 0x00000000",
        "CRC after objects for frame 7 is 0x",
        "RandomSeed: ",
        "CRC after partition manager for frame 7 is 0x",
        "Player 0[] doesn't have battle plans",
        "CRC after PlayerList for frame 7 is 0x",
        "Pathfinder::crc() on frame 7",
        "beginning CRC: ",
        "m_extent:",
        "m_isMapReady:",
        "m_isTunneling:",
        "m_ignoreObstacleID:",
        "m_queuedPathfindRequests:",
        "m_queuePRHead:",
        "m_queuePRTail:",
        "m_numWallPieces:",
        "m_wallPieces:",
        "m_wallHeight:",
        "m_cumulativeCellsAllocated:",
        "CRC after AI pathfinder for frame 7 is 0x",
        "CRC after AI TAiData for frame 7 is 0x",
        "CRC after AI for frame 7 is 0x",
        "CRC for frame 7 is 0x",
    ];
    assert_eq!(debug.lines.len(), expected.len());
    for (line, prefix) in debug.lines.iter().zip(expected) {
        assert!(
            line.starts_with(prefix),
            "{line:?} does not start with {prefix:?}"
        );
    }
}
