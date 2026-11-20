//! `MSG_CREATE_FORMATION` and user formations: `AI::getNextFormationID`,
//! `Object::m_formationID`/`m_formationOffset`, `AIGroup::groupCreateFormation`
//! and the formation and tighten branches of `AIGroup::groupMoveToPosition`
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/System/GameLogicDispatch.cpp:885-894`,
//! `reference/.../GameLogic/AI/AIGroup.cpp:1040-1138,1552-1755,1821-1936,2593-2630`,
//! `reference/ea-AI.cpp:498-503`).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::group::{group_create_formation, group_tighten_to_position, AiGroups};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::dispatch::orders;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, NO_FORMATION_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
PlayerTemplate FactionChina
  Side = China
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
Locomotor Rotor
  MinSpeed = 1
  Surfaces = AIR
  Speed = 100
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = HOVER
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
Object Heli
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 8
End
";

/// A three-player game; the closure is handed player 1's team (the human's)
/// and player 2's team (its enemy), on level ground.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human, faction) in [
        ("", false, "FactionAmerica"),
        ("Human", true, "FactionAmerica"),
        ("Computer", false, "FactionChina"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(b"playerFaction", DictValue::AsciiString(faction.into()));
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
    players.players[1]
        .relations
        .insert(2, Relationship::Enemies);
    players.players[2]
        .relations
        .insert(1, Relationship::Enemies);
    let human = players.players[1].default_team.expect("the human's team");
    let enemy = players.players[2].default_team.expect("the enemy's team");
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, enemy)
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

fn machine_goal(list: &ObjectList, object: usize) -> [f32; 3] {
    ai_state(list, object)
        .machine
        .as_ref()
        .expect("a machine")
        .goal_position
}

fn create_formation(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, group: u32) {
    let mut transient = Some(group);
    let message = GameMessage::new(1094, 1);
    assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
    assert_eq!(transient, Some(group));
}

#[test]
fn formation_ids_start_after_reset_and_reset_rewinds_them() {
    // `AI::reset` consumes `NO_FORMATION_ID` once, so the first formation is
    // 1 (`reference/ea-AI.cpp:349-350,498-503`).
    let mut groups = AiGroups::new();
    assert_eq!(groups.next_formation_id(), 1);
    assert_eq!(groups.get_next_formation_id(), 1);
    assert_eq!(groups.get_next_formation_id(), 2);
    assert_eq!(groups.next_formation_id(), 3);

    groups.reset();
    assert_eq!(groups.next_formation_id(), 1);
    assert_eq!(groups.get_next_formation_id(), 1);
}

#[test]
fn create_formation_sets_ids_and_offsets_then_dissolves_them() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [300.0, 100.0, 0.0]);
        let group = list.create_team_ai_group(ctx, human);
        // `newObject` prepends to the team, so the newest is first.
        assert_eq!(list.ai_group_members(group), [second, first]);

        create_formation(list, ctx, group);
        assert_eq!(list.ai_groups.next_formation_id(), 2);
        assert_eq!(list.objects[second].formation_id, 1);
        assert_eq!(list.objects[first].formation_id, 1);
        assert_eq!(list.objects[second].formation_offset, [100.0, 0.0]);
        assert_eq!(list.objects[first].formation_offset, [-100.0, 0.0]);

        // The group already is a formation: the new id is allocated and then
        // discarded, and the members leave the formation
        // (`reference/.../AIGroup.cpp:2601-2628`).
        create_formation(list, ctx, group);
        assert_eq!(list.ai_groups.next_formation_id(), 3);
        assert_eq!(list.objects[second].formation_id, NO_FORMATION_ID);
        assert_eq!(list.objects[first].formation_id, NO_FORMATION_ID);
        assert_eq!(list.objects[second].formation_offset, [100.0, 0.0]);
        assert_eq!(list.objects[first].formation_offset, [-100.0, 0.0]);
    });
}

#[test]
fn a_single_member_that_is_already_a_formation_dissolves() {
    with_game(|list, ctx, human, _enemy| {
        let only = spawn(list, ctx, b"Rifleman", human, [100.0, 100.0, 0.0]);
        let group = list.create_team_ai_group(ctx, human);
        list.objects[only].formation_id = 7;
        list.objects[only].formation_offset = [0.0, 0.0];

        create_formation(list, ctx, group);
        assert_eq!(list.objects[only].formation_id, NO_FORMATION_ID);
        // The id is still allocated before the group is found to be one.
        assert_eq!(list.ai_groups.next_formation_id(), 2);
    });
}

#[test]
fn formation_move_keeps_each_members_stored_offset() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [300.0, 100.0, 0.0]);
        let group = list.create_team_ai_group(ctx, human);
        create_formation(list, ctx, group);

        // The ground path is longer than `MinDistanceForGroup`, so the
        // formation branch reaches `friend_moveFormationToPos`.
        let mut move_message = GameMessage::new(1068, 1);
        move_message.append_location_argument([500.0, 500.0, 0.0]);
        let mut transient = Some(group);
        assert!(orders::handle(list, ctx, &move_message, &mut transient).unwrap());

        // The path ends in the destination cell's adjusted point; each
        // member keeps its offset from the formation center.
        for (member, x) in [(second, 600.5), (first, 400.5)] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::MoveTo(_)
            ));
            assert_eq!(machine_goal(list, member), [x, 500.5, 0.0]);
            // A formation move does not clear the formation state, and a
            // formation member takes the group's slowest speed
            // (`AIStates.cpp:2059-2065`).
            assert_eq!(list.objects[member].formation_id, 1);
            // The INI's 30 units per second is 1 per frame.
            assert_eq!(ai_state(list, member).desired_speed, 1.0);
        }
    });
}

#[test]
fn a_gather_click_inside_the_scaled_box_tightens_the_group() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [140.0, 100.0, 0.0]);
        let group = list.create_team_ai_group(ctx, human);
        // The click is outside the members' box but inside the box scaled
        // by `GroupMoveClickToGatherAreaFactor` (`Line2D.cpp:354-366`).
        list.group_move_click_to_gather_factor = 2.0;

        let mut move_message = GameMessage::new(1068, 1);
        move_message.append_location_argument([90.0, 100.0, 0.0]);
        let mut transient = Some(group);
        assert!(orders::handle(list, ctx, &move_message, &mut transient).unwrap());

        // `groupTightenToPosition` sends every ground unit to the clicked
        // point itself, not to a spread individual destination, each in
        // `AI_MOVE_AND_TIGHTEN`.
        for member in [second, first] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::MoveAndTighten(_)
            ));
            assert_eq!(machine_goal(list, member), [90.0, 100.0, 0.0]);
            assert_eq!(
                ai_state(list, member).requested_destination,
                [90.0, 100.0, 0.0]
            );
        }
    });
}

#[test]
fn tighten_places_helicopters_around_the_click() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Heli", human, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Heli", human, [140.0, 100.0, 0.0]);
        group_tighten_to_position(
            list,
            ctx,
            &[second, first],
            [120.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();

        // `SimpleObjectIterator` heads its list and the stable sort keeps
        // equal distances in that order, so `first` is the first
        // helicopter: it takes the point, and `second` is 70 units from it
        // (`getHelicopterOffset`, `AIGroup.cpp:1821-1850`). Both are ordered
        // from the AI.
        assert_eq!(machine_goal(list, first), [120.0, 100.0, 0.0]);
        assert_eq!(machine_goal(list, second), [120.0, 170.0, 0.0]);
        assert_eq!(ai_state(list, first).last_command_source, CommandSource::Ai);
    });
}

#[test]
fn an_ordinary_waypoint_append_clears_a_formation() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [300.0, 100.0, 0.0]);
        let group = list.create_team_ai_group(ctx, human);
        group_create_formation(list, &[second, first]);
        assert_eq!(list.objects[first].formation_id, 1);

        // `addWaypoint` forces the non-formation path, whose loop clears the
        // formation id (`reference/.../AIGroup.cpp:1567-1571,1705`).
        let mut waypoint = GameMessage::new(1071, 1);
        waypoint.append_location_argument([400.0, 400.0, 0.0]);
        let mut transient = Some(group);
        assert!(orders::handle(list, ctx, &waypoint, &mut transient).unwrap());
        assert_eq!(list.objects[first].formation_id, NO_FORMATION_ID);
        assert_eq!(list.objects[second].formation_id, NO_FORMATION_ID);
    });
}
