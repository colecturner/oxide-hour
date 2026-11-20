// `SKIRMISH_FOLLOW_APPROACH_PATH` and `SKIRMISH_MOVE_TO_APPROACH_PATH`: EA
// `ScriptActions::doTeamFollowSkirmishApproachPath` and
// `doTeamMoveToSkirmishApproachPath`. The team's center chooses a waypoint on
// the path the enemy player's multiplayer start index qualifies; following
// orders each member, moving orders the team's group. These tests use real
// INI, map waypoints, the script engine and the object factory.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object ApproachRanger
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn parameter() -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        parameter_type,
        string: name.to_vec(),
        ..parameter()
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script(name: &[u8], action: ScriptAction) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: true,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions: vec![action],
        false_actions: Vec::new(),
    }
}

fn side(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    human: bool,
) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(human));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn team(keys: &mut iron_dunes_core::name_key::NameKeyGenerator, name: &str, owner: &str) -> Dict {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString(name.into()));
    set(b"teamOwner", DictValue::AsciiString(owner.into()));
    dict
}

fn waypoint(id: u32, path_label: &[u8], x: f32, y: f32) -> Waypoint {
    Waypoint {
        id,
        name: Vec::new(),
        location: [x, y, 10.0],
        path_labels: [path_label.to_vec(), Vec::new(), Vec::new()],
        bi_directional: false,
        links: Vec::new(),
    }
}

/// A three-player map: the neutral player, `Player_1` whose scripts run, and
/// `Player_2` as its enemy. The `ApproachTeam` and `EmptyTeam` prototypes are
/// `Player_1`'s.
fn with_game<F>(scripts: Vec<Script>, waypoints: Vec<Waypoint>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, &ScriptList),
{
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides.sides.push(side(&mut keys, "", false));
    sides.sides.push(side(&mut keys, "Player_1", false));
    sides.sides.push(side(&mut keys, "Player_2", false));
    sides
        .teams
        .push(team(&mut keys, "ApproachTeam", "Player_1"));
    sides.teams.push(team(&mut keys, "EmptyTeam", "Player_1"));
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
    // A skirmish game's players are computers; `newGame` otherwise makes
    // the first named side human when none says it is. They are skirmish
    // AIs: only `AISkirmishPlayer::getAiEnemy` names an enemy, and a
    // campaign AI's is always none.
    for player in &mut players.players {
        player.set_player_type(PlayerType::Computer, true, false);
    }

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, &scripts);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(b"ApproachRanger")
        .expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
    list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|module| match &module.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module")
}

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai(list, object)
        .machine
        .as_ref()
        .expect("a state machine")
        .state
}

fn approach_team(ctx: &mut NewObjectContext<'_>) -> usize {
    ctx.teams
        .find_team(b"ApproachTeam", ctx.name_keys)
        .expect("the approach team")
}

/// The enemy is `Player_2`, whose start index 1 makes the path `Approach2`.
fn set_enemy(ctx: &mut NewObjectContext<'_>, enemy_start_index: i32) {
    ctx.players.players[1].mp_start_index = 0;
    ctx.players.players[2].mp_start_index = enemy_start_index;
    ctx.players.players[1].current_enemy = Some(2);
    // `getSkirmishEnemyPlayer` asks `getCurrentEnemy`, whose `getAiEnemy`
    // looks again once its five seconds are up; this enemy was acquired just
    // now, so the next look is five seconds away.
    if let Some(ai) = ctx.players.players[1].ai.as_mut() {
        ai.frame_to_check_enemy = ctx.frame + 5 * 30;
    }
}

/// Run the script list once for player 1, as the first frame of a game does.
fn run_scripts(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, scripts: &ScriptList) {
    let mut sides = vec![None; ctx.players.players.len()];
    sides[1] = Some(scripts);
    list.scripts = Some(script_engine::new_map(
        ctx.teams,
        ctx.name_keys,
        ctx.random,
        &sides,
    ));
    script_engine::update(list, ctx).unwrap();
}

fn follow_action(as_team: i32) -> ScriptAction {
    then(
        action::SKIRMISH_FOLLOW_APPROACH_PATH,
        vec![
            name_parameter(parameter::TEAM, b"ApproachTeam"),
            name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Approach"),
            int_parameter(as_team),
        ],
    )
}

fn move_action() -> ScriptAction {
    then(
        action::SKIRMISH_MOVE_TO_APPROACH_PATH,
        vec![
            name_parameter(parameter::TEAM, b"ApproachTeam"),
            name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Approach"),
        ],
    )
}

fn approach_waypoints() -> Vec<Waypoint> {
    vec![
        waypoint(1, b"Approach1", 105.0, 105.0),
        waypoint(2, b"Approach2", 705.0, 705.0),
    ]
}

#[test]
fn follow_approach_path_orders_each_member_individually() {
    let scripts = vec![script(b"FollowIndividually", follow_action(0))];
    with_game(scripts, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let first = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        let second = spawn(list, ctx, team, [705.0, 695.0, 10.0]);
        set_enemy(ctx, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        for unit in [first, second] {
            let AiStateId::FollowWaypointPath(follow) = state(list, unit) else {
                panic!(
                    "the unit is not following its waypoint path: {:?}",
                    state(list, unit)
                );
            };
            assert_eq!(follow.current_waypoint, Some(1));
            assert!(!follow.as_group);
            assert_eq!(ai(list, unit).last_command_source, CommandSource::Script);
        }
        assert_eq!(ctx.teams.teams[team].current_waypoint, None);
    });
}

#[test]
fn follow_approach_path_orders_each_member_as_a_team() {
    let scripts = vec![script(b"FollowAsTeam", follow_action(1))];
    with_game(scripts, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let first = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        let second = spawn(list, ctx, team, [705.0, 695.0, 10.0]);
        set_enemy(ctx, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        for unit in [first, second] {
            // Retail has one `AIFollowWaypointPathState` class whose
            // `m_moveAsGroup` flag distinguishes the two commands; this port
            // keeps that state and flag.
            let AiStateId::FollowWaypointPath(follow) = state(list, unit) else {
                panic!(
                    "the unit is not following its waypoint path: {:?}",
                    state(list, unit)
                );
            };
            assert_eq!(follow.current_waypoint, Some(1));
            assert!(follow.as_group);
            assert_eq!(ai(list, unit).last_command_source, CommandSource::Script);
        }
        assert_eq!(ctx.teams.teams[team].current_waypoint, Some(1));
    });
}

#[test]
fn move_to_approach_path_moves_the_group_to_the_waypoint() {
    let scripts = vec![script(b"MoveToApproach", move_action())];
    with_game(scripts, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let unit = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        set_enemy(ctx, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        let machine = ai(list, unit).machine.as_ref().expect("a state machine");
        assert_eq!(machine.goal_position, [705.0, 705.0, 10.0]);
        assert_eq!(ai(list, unit).last_command_source, CommandSource::Script);
    });
}

/// `getSkirmishEnemyPlayer` asks `m_currentPlayer->getCurrentEnemy()`, so a
/// skirmish AI whose five seconds are up looks for its enemy again then,
/// not only at its own update. Retail crafted d1 frame 8134: the GLA
/// player's re-look picks the enemy whose path is `Center1`, where the port
/// read the stale enemy and sent the team along `Center3`.
#[test]
fn the_approach_path_looks_for_the_enemy_again_when_due() {
    let scripts = vec![script(b"MoveToApproach", move_action())];
    with_game(scripts, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        set_enemy(ctx, 1);
        // The next look is due now.
        ctx.players.players[1]
            .ai
            .as_mut()
            .unwrap()
            .frame_to_check_enemy = ctx.frame;
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let frame = ctx.frame;

        run_scripts(list, ctx, scripts);

        let ai = ctx.players.players[1].ai.as_ref().unwrap();
        assert_eq!(ai.frame_to_check_enemy, frame + 5 * 30);
    });
}

#[test]
fn the_label_is_the_path_name_and_the_enemy_start_index_plus_one() {
    // With the enemy's start index 0 the same name and center must pick
    // `Approach1`, even though `Approach2` is beside the team.
    let scripts = vec![script(b"FollowFirstApproach", follow_action(0))];
    with_game(scripts, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let unit = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        set_enemy(ctx, 0);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        let AiStateId::FollowWaypointPath(follow) = state(list, unit) else {
            panic!(
                "the unit is not following its waypoint path: {:?}",
                state(list, unit)
            );
        };
        assert_eq!(follow.current_waypoint, Some(0));
    });
}

#[test]
fn a_missing_team_or_label_does_nothing() {
    let missing_team = vec![script(
        b"MissingTeam",
        then(
            action::SKIRMISH_FOLLOW_APPROACH_PATH,
            vec![
                name_parameter(parameter::TEAM, b"MissingTeam"),
                name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Approach"),
                int_parameter(0),
            ],
        ),
    )];
    with_game(missing_team, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let unit = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        set_enemy(ctx, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        assert!(ai(list, unit).is_idle());
        assert_eq!(ctx.teams.teams[team].current_waypoint, None);
    });

    let missing_label = vec![script(
        b"MissingLabel",
        then(
            action::SKIRMISH_FOLLOW_APPROACH_PATH,
            vec![
                name_parameter(parameter::TEAM, b"ApproachTeam"),
                name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Missing"),
                int_parameter(0),
            ],
        ),
    )];
    with_game(missing_label, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let unit = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        set_enemy(ctx, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        assert!(ai(list, unit).is_idle());
        assert_eq!(ctx.teams.teams[team].current_waypoint, None);
    });
}

#[test]
fn a_missing_enemy_or_empty_team_does_nothing() {
    let missing_enemy = vec![script(b"MissingEnemy", follow_action(0))];
    with_game(missing_enemy, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let unit = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        // No enemy and no human for the fallback: the original's
        // `getSkirmishEnemyPlayer` returns none.
        for player in &mut ctx.players.players {
            player.player_type = PlayerType::Computer;
            player.current_enemy = None;
        }
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        assert!(ai(list, unit).is_idle());
        assert_eq!(ctx.teams.teams[team].current_waypoint, None);
    });

    let empty_team = vec![script(
        b"EmptyTeam",
        then(
            action::SKIRMISH_MOVE_TO_APPROACH_PATH,
            vec![
                name_parameter(parameter::TEAM, b"EmptyTeam"),
                name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Approach"),
            ],
        ),
    )];
    with_game(empty_team, approach_waypoints(), |list, ctx, scripts| {
        let team = approach_team(ctx);
        let unit = spawn(list, ctx, team, [695.0, 705.0, 10.0]);
        let empty = ctx
            .teams
            .create_team(b"EmptyTeam", ctx.name_keys)
            .expect("the empty team");
        set_enemy(ctx, 1);
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts);

        assert!(ai(list, unit).is_idle());
        assert_eq!(ctx.teams.teams[empty].current_waypoint, None);
        assert_eq!(ctx.teams.teams[team].current_waypoint, None);
    });
}
