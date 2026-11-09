//! `AIFollowWaypointPathState::update`'s temporary skirmish team `AIGroup`
//! (`reference/ea-AIStates.cpp:4166-4186`): one fresh group per update, added
//! through `AIGroup::add` so its members move out of the previous group, and
//! never destroyed. The old group empties and dies; the new one leaks and the
//! id counter advances.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_follow_waypoint_path_as_team;
use iron_dunes_logic::ai_player::{new_map, AiPlayer};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{AiKind, NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 25
  TurnRate = 500
  Acceleration = 100
  Braking = 150
End
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
";

fn waypoint(id: u32, name: &[u8], x: f32, y: f32) -> Waypoint {
    Waypoint {
        id,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }
}

fn with_game<F>(waypoints: Vec<Waypoint>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionChina".into()),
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
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    players.players[1].player_type = PlayerType::Computer;
    players.players[1].ai = Some(AiPlayer::new(AiKind::Skirmish));
    let team = players.players[1]
        .default_team
        .expect("the computer's team");
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
}

fn set_attitude(list: &mut ObjectList, unit: usize, attitude: i32) {
    let module = pathfind::ai_module(list, unit).expect("an AI module");
    let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
        panic!("an AI module");
    };
    state.attitude = attitude;
}

fn attack_follow_state(list: &ObjectList, unit: usize) -> bool {
    let module = pathfind::ai_module(list, unit).expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
        panic!("an AI module");
    };
    matches!(
        state.machine.as_ref().map(|machine| &machine.state),
        Some(AiStateId::FollowWaypointPath(follow)) if follow.attack_follow
    )
}

#[test]
fn an_attack_move_transition_still_creates_the_skirmish_team_group() {
    let rallies = vec![
        waypoint(1, b"Rally", 300.0, 200.0),
        waypoint(2, b"Next", 500.0, 200.0),
    ];
    with_game(rallies, |list, ctx, team| {
        let thing = ctx.things.find_index(b"Rifleman").unwrap();
        let unit = new_object(list, ctx, thing, Some(team), 0).unwrap();
        set_position(list, ctx, unit, [100.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        ai_follow_waypoint_path_as_team(list, ctx, unit, module, 0, CommandSource::Ai).unwrap();
        // `AIFollowWaypointPathState::update` issues an attack-follow command
        // when the mood matrix says so, then keeps running the old state's
        // update, including the skirmish group check below
        // (`reference/.../AIStates.cpp:4123-4186`).
        set_attitude(list, unit, 2);
        let start_id = list.ai_groups.next_group_id();
        let mut transitioned = false;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if attack_follow_state(list, unit) {
                transitioned = true;
                break;
            }
        }
        assert!(transitioned, "the attack-follow state was not entered");
        assert!(
            list.ai_groups.next_group_id() > start_id,
            "the skirmish group check did not run on the transition update"
        );
    });
}

#[test]
fn a_skirmish_team_follow_leaks_one_moving_group_per_update() {
    let rallies = vec![
        waypoint(1, b"Rally", 300.0, 200.0),
        waypoint(2, b"Next", 500.0, 200.0),
    ];
    with_game(rallies, |list, ctx, team| {
        let thing = ctx.things.find_index(b"Rifleman").unwrap();
        let spawn = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, y: f32| {
            let unit = new_object(list, ctx, thing, Some(team), 0).unwrap();
            set_position(list, ctx, unit, [100.0, y, 0.0]).unwrap();
            unit
        };
        let first = spawn(list, ctx, 180.0);
        let second = spawn(list, ctx, 220.0);
        let start_id = list.ai_groups.next_group_id();
        for unit in [first, second] {
            let module = pathfind::ai_module(list, unit).expect("an AI module");
            ai_follow_waypoint_path_as_team(list, ctx, unit, module, 0, CommandSource::Ai).unwrap();
        }
        // The units start asleep; run until the first update consumes a group.
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.ai_groups.next_group_id() != start_id {
                break;
            }
        }
        let first_group = list.ai_groups.next_group_id();
        assert!(first_group > start_id, "the branch did not create a group");
        assert!(list.ai_groups.group(first_group).is_some());
        assert_eq!(
            list.ai_groups.group(first_group).unwrap().members(),
            [list.objects[second].id, list.objects[first].id,],
            "the team's members, in team-list order"
        );
        for unit in [first, second] {
            assert_eq!(list.ai_group_of_object(unit), Some(first_group));
            assert!(matches!(ctx.teams.teams[team].members.as_slice(), [_, _]));
        }

        // The next update makes another group, moves both members into it,
        // and empties/destroys the previous one; the new group leaks.
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.ai_groups.next_group_id() != first_group {
                break;
            }
        }
        let second_group = list.ai_groups.next_group_id();
        assert!(second_group > first_group, "no second update ran");
        assert!(
            list.ai_groups.group(first_group).is_none(),
            "the emptied previous group must be destroyed"
        );
        assert!(list.ai_groups.group(second_group).is_some());
        assert_eq!(
            list.ai_groups.group(second_group).unwrap().members(),
            [list.objects[second].id, list.objects[first].id,]
        );
        for unit in [first, second] {
            assert_eq!(list.ai_group_of_object(unit), Some(second_group));
        }
    });
}
