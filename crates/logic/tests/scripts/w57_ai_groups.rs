//! The persistent `AIGroup` registry and the AI part of the light logic CRC:
//! `AI::createGroup`/`destroyGroup` id allocation, `AIGroup::add`/`remove`
//! membership, and the `TAiData`/`AIGroup` transfer order retail's
//! `GameLogic::getCRC` feeds to `XferCRC` after the pathfinder
//! (`reference/ea-AI.cpp:447-478,953-1027`,
//! `reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:76-231,3276-3300`).
//!
//! The expected digests below were derived by applying `XferCRC::addCRC`
//! (`reference/ea-XferCRC.cpp:98-177`) to the exact transfer sequence in the
//! original, independently of the Rust implementation.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::ai_data::AiData;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{LoadType, XferCrc};
use oxide_hour_logic::ai::group::AiGroups;
use oxide_hour_logic::ai_crc::{crc_ai, crc_ai_data, crc_ai_data_chain, crc_ai_groups};
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

fn digest(groups: &AiGroups) -> u32 {
    let mut crc = XferCrc::new();
    crc_ai_groups(groups, &mut crc);
    crc.crc()
}

fn empty_ai_data() -> AiData {
    AiData::default()
}

#[test]
fn an_empty_registry_adds_no_bytes() {
    let groups = AiGroups::new();
    assert_eq!(digest(&groups), 0);
    let mut crc = XferCrc::new();
    crc_ai(&[], &groups, &mut crc);
    assert_eq!(crc.crc(), 0);
}

#[test]
fn ids_start_at_one_and_are_never_reused() {
    // `AI::reset` leaves `m_nextGroupID = 0`; `getNextGroupID` returns
    // `++m_nextGroupID`, so the first group is 1 (`reference/ea-AI.h:294`).
    let mut groups = AiGroups::new();
    assert_eq!(groups.next_group_id(), 0);
    assert_eq!(groups.create_group(), 1);
    assert_eq!(groups.create_group(), 2);
    assert_eq!(groups.create_group(), 3);
    assert_eq!(
        groups.list().iter().map(|g| g.id()).collect::<Vec<_>>(),
        [1, 2, 3]
    );

    // Destroying a group frees its slot in the list but never its id.
    assert!(groups.destroy_group(2));
    assert_eq!(
        groups.list().iter().map(|g| g.id()).collect::<Vec<_>>(),
        [1, 3]
    );
    assert_eq!(groups.create_group(), 4);
    assert_eq!(
        groups.list().iter().map(|g| g.id()).collect::<Vec<_>>(),
        [1, 3, 4]
    );

    // A new map rewinds the counter as `AI::reset` does.
    groups.reset();
    assert!(groups.is_empty());
    assert_eq!(groups.next_group_id(), 0);
    assert_eq!(groups.create_group(), 1);
}

#[test]
fn an_empty_group_hashes_marker_size_leader_speed_dirty_and_id() {
    // MARKER:AIGroup, zero member ids, m_memberListSize 0, stale
    // INVALID_ID leader, m_speed 0.0f, m_dirty false, m_id 1.
    let mut groups = AiGroups::new();
    let id = groups.create_group();
    assert_eq!(id, 1);
    assert_eq!(digest(&groups), 0x2216_5A3D);
}

#[test]
fn a_group_hashes_member_ids_before_its_size_and_identity() {
    // The digest covers the three groups created above: two empty groups
    // (ids 1 and 2) then group 3 with ids 5 and 9, m_memberListSize 2,
    // INVALID_ID leader, m_speed 0.0f (a newly added member only marks the
    // group dirty), m_dirty true, and m_id 3.
    let mut groups = AiGroups::new();
    for _ in 0..3 {
        groups.create_group();
    }
    assert!(groups.add_member(3, 5));
    assert!(groups.add_member(3, 9));
    let group = groups.group(3).expect("the third group");
    assert_eq!(group.members(), [5, 9]);
    assert_eq!(group.member_list_size(), 2);
    assert_eq!(group.speed(), 0.0);
    assert!(group.dirty());
    assert_eq!(digest(&groups), 0x213D_3FA7);
}

#[test]
fn groups_are_hashed_in_creation_order_not_id_order() {
    let mut groups = AiGroups::new();
    groups.create_group(); // 1
    groups.create_group(); // 2
    groups.add_member(1, 7);
    groups.add_member(2, 8);
    let mut crc = XferCrc::new();
    crc_ai_groups(&groups, &mut crc);
    let expected = {
        let mut expect = XferCrc::new();
        expect.xfer_ascii_string(b"MARKER:AIGroup");
        expect.xfer_u32(7);
        expect.xfer_u32(1);
        expect.xfer_u32(0);
        expect.xfer_f32(0.0);
        expect.xfer_bool(true);
        expect.xfer_u32(1);
        expect.xfer_ascii_string(b"MARKER:AIGroup");
        expect.xfer_u32(8);
        expect.xfer_u32(1);
        expect.xfer_u32(0);
        expect.xfer_f32(0.0);
        expect.xfer_bool(true);
        expect.xfer_u32(2);
        expect.crc()
    };
    assert_eq!(crc.crc(), expected);
}

#[test]
fn the_default_ai_data_hashes_twenty_four_fields() {
    // MARKER:TAiData then the 24 TAiData::crc fields, defaults from
    // `TAiData::TAiData` (`reference/ea-AI.cpp:900-948`).
    let mut crc = XferCrc::new();
    crc_ai_data_chain(std::slice::from_ref(&empty_ai_data()), &mut crc);
    assert_eq!(crc.crc(), 0x032E_02E0);

    // The chain adds the marker before each link; `crc_ai_data` alone is
    // only the snapshot body.
    let data = empty_ai_data();
    let mut chain = XferCrc::new();
    crc_ai_data_chain(std::slice::from_ref(&data), &mut chain);
    let mut expected = XferCrc::new();
    expected.xfer_ascii_string(b"MARKER:TAiData");
    crc_ai_data(&data, &mut expected);
    assert_eq!(chain.crc(), expected.crc());
}

#[test]
fn a_frame_ai_block_is_every_data_link_then_every_group() {
    // One default TAiData link followed by the empty id-1 group above:
    // exactly the bytes `AI::crc` writes after the pathfinder.
    let mut groups = AiGroups::new();
    groups.create_group();
    let data = empty_ai_data();
    let mut crc = XferCrc::new();
    crc_ai(std::slice::from_ref(&data), &groups, &mut crc);
    assert_eq!(crc.crc(), 0xE21C_B641);

    // The data block comes first even when the group list is not empty, and
    // the group marker is a fresh marker in both blocks.
    let mut only_groups = XferCrc::new();
    crc_ai_groups(&groups, &mut only_groups);
    assert_ne!(only_groups.crc(), crc.crc());
}

#[test]
fn a_distinct_ai_data_link_is_transferred_in_source_order() {
    let data = AiData {
        structure_seconds: 1.5,
        team_seconds: 2.5,
        resources_wealthy: 3,
        resources_poor: 4,
        force_idle_frames_count: 5,
        structures_wealthy_mod: 6.5,
        team_wealthy_mod: 7.5,
        structures_poor_mod: 8.5,
        team_poor_mod: 9.5,
        team_resources_to_build: 10.5,
        guard_inner_modifier_ai: 11.5,
        guard_outer_modifier_ai: 12.5,
        guard_inner_modifier_human: 13.5,
        guard_outer_modifier_human: 14.5,
        guard_chase_unit_frames: 15,
        guard_enemy_scan_rate: 16,
        guard_enemy_return_scan_rate: 17,
        alert_range_modifier: 18.5,
        aggressive_range_modifier: 19.5,
        attack_priority_distance_modifier: 20.5,
        max_recruit_distance: 21.5,
        skirmish_base_defense_extra_distance: 22.5,
        repulsed_distance: 23.5,
        enable_repulsors: true,
        ..AiData::default()
    };
    let mut crc = XferCrc::new();
    crc_ai_data_chain(std::slice::from_ref(&data), &mut crc);
    assert_eq!(crc.crc(), 0x0872_B0DF);
}

#[test]
fn fields_outside_tai_data_crc_do_not_change_the_digest() {
    fn one(data: &AiData) -> u32 {
        let mut crc = XferCrc::new();
        crc_ai_data(data, &mut crc);
        crc.crc()
    }
    let base = empty_ai_data();
    let base_crc = one(&base);

    // `m_wallHeight` and `m_skirmishGroupFudgeValue` sit between CRC fields
    // in the original and are not xfered by `TAiData::crc`; nor are the
    // group tuning values or the side/build lists.
    let ignored = AiData {
        wall_height: 5.0,
        skirmish_group_fudge_value: 2.0,
        force_skirmish_ai: true,
        rotate_skirmish_bases: true,
        attack_uses_line_of_sight: false,
        attack_ignore_insignificant_buildings: true,
        min_infantry_for_group: 7,
        min_vehicles_for_group: 8,
        min_distance_for_group: 9.0,
        distance_requires_group: 10.0,
        ..base.clone()
    };
    assert_eq!(one(&ignored), base_crc);

    // Each field that is xfered does change it.
    let mut changed = base.clone();
    changed.guard_enemy_scan_rate += 1;
    assert_ne!(one(&changed), base_crc);
    changed = base.clone();
    changed.repulsed_distance += 1.0;
    assert_ne!(one(&changed), base_crc);
    changed = base.clone();
    changed.enable_repulsors = true;
    assert_ne!(one(&changed), base_crc);
}

#[test]
fn adding_a_member_twice_keeps_the_new_occurrence_only() {
    // `AIGroup::add` pushes first, then `enterGroup` calls `leaveGroup`, whose
    // `remove` erases the first (older) occurrence; the pushed one stays.
    let mut groups = AiGroups::new();
    let id = groups.create_group();
    assert!(groups.add_member(id, 7));
    assert!(groups.add_member(id, 7));
    let group = groups.group(id).expect("still alive");
    assert_eq!(group.members(), [7]);
    assert_eq!(group.member_list_size(), 1);
    assert!(group.dirty());
}

#[test]
fn the_last_member_destroys_the_group() {
    let mut groups = AiGroups::new();
    let first = groups.create_group();
    let second = groups.create_group();
    assert!(groups.add_member(first, 11));
    assert!(groups.add_member(second, 12));

    // `AIGroup::remove` destroys an emptied group; the id stays consumed.
    assert!(groups.remove_member(first, 11));
    assert!(groups.group(first).is_none());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups.create_group(), 3);

    // Removing an object the group does not hold changes nothing.
    assert!(!groups.remove_member(second, 11));
    assert!(groups.group(second).is_some());
    assert!(!groups.remove_member(99, 12));
    assert!(!groups.destroy_group(99));
}

#[test]
fn an_object_moves_between_groups_and_empty_ones_are_destroyed() {
    // `Object::enterGroup` calls `leaveGroup` first, so an object is in at
    // most one group; the previous group is destroyed when this empties it.
    let mut groups = AiGroups::new();
    let first = groups.create_group();
    let second = groups.create_group();
    groups.add_member(first, 21);
    groups.add_member(first, 22);
    groups.add_member(second, 21); // 21 leaves `first`, which keeps 22
    assert_eq!(groups.group(first).expect("still has 22").members(), [22]);
    assert_eq!(groups.group(second).expect("has 21").members(), [21]);

    let third = groups.create_group();
    groups.add_member(third, 22); // 22 is `first`'s last member: destroy it
    assert!(groups.group(first).is_none());
    assert_eq!(groups.group(third).expect("has 22").members(), [22]);
}

// A small game: two players, a locomotive and three templates: one with an
// AI, one structure without an AI, and one neither.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Rock
  KindOf = SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50.0
    InitialHealth = 50.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 2
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let team = players.players[1].default_team.expect("a team");
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

#[test]
fn a_team_group_adds_ai_and_structures_in_team_list_order() {
    with_game(|list, ctx, team| {
        // `new_object` prepends each to the team's member list, as the
        // original's `Team::addTeamMember` does.
        let plain = spawn(list, ctx, b"Rock", team, [0.0; 3]);
        let bunker = spawn(list, ctx, b"Bunker", team, [20.0, 0.0, 0.0]);
        let rifle = spawn(list, ctx, b"Rifleman", team, [40.0, 0.0, 0.0]);
        assert_eq!(
            ctx.teams.teams[team].members,
            [rifle, bunker, plain],
            "newest first"
        );

        let mut groups = AiGroups::new();
        let id = groups.create_team_group(list, ctx, team);
        let group = groups.group(id).expect("the group");
        // Rock has no AI and is neither a structure nor always selectable,
        // so `AIGroup::add` refuses it; the order is the team list's.
        assert_eq!(
            group.members(),
            [list.objects[rifle].id, list.objects[bunker].id]
        );
        assert_eq!(group.member_list_size(), 2);
        assert!(group.dirty());
        // The object ids are the fixture's deterministic 1, 2, 3; the team
        // list order puts the rifle (3) before the bunker (2).
        assert_eq!(
            (
                list.objects[plain].id,
                list.objects[bunker].id,
                list.objects[rifle].id
            ),
            (1, 2, 3)
        );
        // MARKER:AIGroup, ids 3 and 2, size 2, INVALID_ID, speed 0.0f,
        // dirty true, id 1.
        assert_eq!(digest(&groups), 0x8C58_6812);

        // `AIGroup::getSpeed` recomputes once and clears the dirty bit; the
        // bunker has no AI and is skipped, leaving the rifle's locomotor
        // speed: 30 a second, stored as 1 a frame.
        assert_eq!(groups.get_speed(list, ctx, id), Some(1.0));
        let group = groups.group(id).expect("the group");
        assert_eq!(group.speed(), 1.0);
        assert!(!group.dirty());
        // The same bytes with m_speed 1.0f and m_dirty false.
        assert_eq!(digest(&groups), 0x8659_6A12);
    });
}

#[test]
fn adding_only_refuses_objects_without_an_ai_or_selectable_kind() {
    with_game(|list, ctx, team| {
        let bunker = spawn(list, ctx, b"Bunker", team, [0.0; 3]);
        let rifle = spawn(list, ctx, b"Rifleman", team, [20.0, 0.0, 0.0]);
        let plain = spawn(list, ctx, b"Rock", team, [40.0, 0.0, 0.0]);
        let mut groups = AiGroups::new();
        let id = groups.create_group();
        assert!(groups.add_object(list, ctx, id, rifle));
        assert!(groups.add_object(list, ctx, id, bunker));
        assert!(!groups.add_object(list, ctx, id, plain));
        assert_eq!(groups.group(id).expect("the group").members().len(), 2);
    });
}

#[test]
fn an_object_list_owns_the_registry_and_builds_team_groups() {
    with_game(|list, ctx, team| {
        let plain = spawn(list, ctx, b"Rock", team, [0.0; 3]);
        let bunker = spawn(list, ctx, b"Bunker", team, [20.0, 0.0, 0.0]);
        let rifle = spawn(list, ctx, b"Rifleman", team, [40.0, 0.0, 0.0]);

        // A fresh list is `AI::reset`: no groups and the counter at 0.
        assert!(list.ai_groups.is_empty());
        assert_eq!(list.ai_groups.next_group_id(), 0);

        let first = list.create_team_ai_group(ctx, team);
        assert_eq!(first, 1);
        assert_eq!(list.ai_group_members(first), [rifle, bunker]);
        assert_eq!(list.ai_group_of_object(rifle), Some(first));
        assert_eq!(list.ai_group_of_object(plain), None);
        assert_eq!(list.ai_groups.group(first).expect("the group").count(), 2);

        // A second team group moves the members out of the first, destroying
        // it once its list empties, and consumes the next id.
        let second = list.create_team_ai_group(ctx, team);
        assert_eq!(second, 2);
        assert!(list.ai_groups.group(first).is_none());
        assert_eq!(list.ai_group_of_object(rifle), Some(second));

        // `AIGroup::getSpeed`: the rifle's 30-a-second locomotor is 1 a
        // frame; the bunker has no AI and is skipped. Dirty is cleared.
        assert_eq!(list.recompute_ai_group_speed(ctx, second), Some(1.0));
        assert!(!list.ai_groups.group(second).expect("the group").dirty());

        // `Object::~Object`'s leaveGroup: the group dies with its last
        // member, and the id is not reused.
        list.leave_ai_group(rifle);
        assert!(list.ai_groups.group(second).is_some());
        list.leave_ai_group(bunker);
        assert!(list.ai_groups.group(second).is_none());
        assert_eq!(list.ai_groups.next_group_id(), 2);
    });
}
