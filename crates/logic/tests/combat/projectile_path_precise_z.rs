// A projectile on the last segment of an `aiFollowPath` or
// `aiFollowWaypointPath` makes its current locomotor precise in height;
// leaving either state clears it. The source is
// reference/ea-AIStates.cpp:3253-3312 (`AIFollowPathState::onEnter`),
// :3332-3414 (`AIFollowPathState::update`), :3315-3329 (its `onExit`),
// :3866-3900 (`AIFollowWaypointPathState::computeGoal`), :4014-4097
// (its `onEnter`) and :4100-4111 (its `onExit`), with
// reference/ea-Locomotor.h:335 (`setUsePreciseZPos`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::{ai_follow_path, ai_follow_waypoint_path, ai_move_to_position};
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::locomotor::PRECISE_Z_POS;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object TestShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 1
  GeometryHeight = 1
End
Object TestTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// A three-player game; the closure is handed player 1's (human) team on
/// level ground with the waypoints the original's terrain has.
fn with_game<F>(waypoints: &[Waypoint], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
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
    let human_team = players.players[1]
        .default_team
        .expect("the human player's team");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = waypoints;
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
    f(&mut list, &mut ctx, human_team);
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

fn current_flags(list: &ObjectList, object: usize) -> u32 {
    let state = ai_state(list, object);
    let current = state.current_locomotor.expect("a current locomotor");
    state.locomotor_set.locomotors[current].flags
}

fn has_precise_z(list: &ObjectList, object: usize) -> bool {
    current_flags(list, object) & PRECISE_Z_POS != 0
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

/// `AIFollowPathState::onEnter` sets precise height on the last segment
/// (`nextPos == NULL`) only for a projectile; a vehicle on the same path
/// keeps its locomotor as it was.
#[test]
fn only_a_projectile_on_a_one_segment_path_gets_precise_height() {
    with_game(&[], |list, ctx, team| {
        let shell = spawn(list, ctx, b"TestShell", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, shell);
        assert!(
            !has_precise_z(list, shell),
            "the locomotor starts imprecise"
        );
        ai_follow_path(
            list,
            ctx,
            shell,
            module,
            vec![[140.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("a projectile follows a one-segment path");
        assert!(
            has_precise_z(list, shell),
            "the last segment makes the projectile's height precise"
        );

        let tank = spawn(list, ctx, b"TestTank", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, tank);
        assert!(!has_precise_z(list, tank), "the locomotor starts imprecise");
        ai_follow_path(
            list,
            ctx,
            tank,
            module,
            vec![[140.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("a vehicle follows a one-segment path");
        assert!(
            !has_precise_z(list, tank),
            "only a projectile becomes precise"
        );
    });
}

/// `AIFollowPathState::update` leaves the first segment alone and sets
/// precise height when the move reaches the last segment.
#[test]
fn a_projectile_becomes_precise_on_the_last_segment_of_a_longer_path() {
    with_game(&[], |list, ctx, team| {
        let shell = spawn(list, ctx, b"TestShell", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, shell);
        ai_follow_path(
            list,
            ctx,
            shell,
            module,
            vec![[140.0, 100.0, 0.0], [180.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("a projectile follows a two-segment path");
        assert!(
            !has_precise_z(list, shell),
            "the first segment is not the last"
        );
        // Find the path the entry asked for, then stand at its first point
        // so the move ends and the state goes on to the last segment.
        for _ in 0..4 {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            if ai_state(list, shell).path.is_some() {
                break;
            }
        }
        let path = ai_state(list, shell).path.as_ref().expect("a path");
        let last = path.nodes[path.last().expect("a path node")].position;
        set_position(list, ctx, shell, last).unwrap();
        // The AI module's first update is not necessarily due on frame 0.
        for _ in 0..4 {
            oxide_hour_logic::frame::update_objects(list, ctx).unwrap();
            if matches!(
                &ai_state(list, shell)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::FollowPath(state) if state.index != 0
            ) {
                break;
            }
        }
        let AiStateId::FollowPath(state) = &ai_state(list, shell)
            .machine
            .as_ref()
            .expect("a machine")
            .state
        else {
            panic!(
                "{:?}",
                ai_state(list, shell).machine.as_ref().unwrap().state
            );
        };
        assert_eq!(state.index, 1, "the last segment is next");
        assert!(
            has_precise_z(list, shell),
            "the last segment makes the projectile's height precise"
        );
    });
}

/// `AIFollowWaypointPathState::computeGoal` sets precise height when the
/// waypoint has no next one (`hasNextWaypoint` false), and its `onExit`
/// clears it.
#[test]
fn a_projectile_following_a_single_waypoint_gets_and_loses_precise_height() {
    let waypoints = [Waypoint {
        id: 1,
        name: Vec::new(),
        location: [140.0, 100.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }];
    with_game(&waypoints, |list, ctx, team| {
        let shell = spawn(list, ctx, b"TestShell", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, shell);
        ai_follow_waypoint_path(list, ctx, shell, module, 0, CommandSource::Ai)
            .expect("a projectile follows a single waypoint");
        assert!(has_precise_z(list, shell), "the only waypoint is the last");

        ai_move_to_position(
            list,
            ctx,
            shell,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's move takes the projectile off the waypoint path");
        assert!(
            !has_precise_z(list, shell),
            "leaving the waypoint path clears the projectile's precise height"
        );
    });
}

/// `AIFollowPathState::onExit` clears precise height when another command
/// takes the machine out of the followed path.
#[test]
fn leaving_a_followed_path_clears_a_projectiles_precise_height() {
    with_game(&[], |list, ctx, team| {
        let shell = spawn(list, ctx, b"TestShell", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, shell);
        ai_follow_path(
            list,
            ctx,
            shell,
            module,
            vec![[140.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("a projectile follows a one-segment path");
        assert!(has_precise_z(list, shell));

        ai_move_to_position(
            list,
            ctx,
            shell,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's move takes the projectile out of the path");
        assert!(
            matches!(
                ai_state(list, shell)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::MoveTo(_)
            ),
            "the move left the followed path"
        );
        assert!(
            !has_precise_z(list, shell),
            "leaving the path clears the projectile's precise height"
        );
    });
}
