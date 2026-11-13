//! The team and player script actions that change status: a team's
//! sequential timer, stealth, AI production priority, skill points, idle
//! supply trucks, and the two actions the original leaves as no-ops. They
//! dispatch through the real script engine, with teams from the sides list
//! and objects made by the object factory.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::OBJECT_STATUS_SCRIPT_UNSTEALTHED;
use iron_dunes_logic::script_engine::{self, SequentialScript};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::rc::Rc;

const TEMPLATES: &str = "\
Rank 1
  SkillPointsNeeded = 0
End
Rank 2
  SkillPointsNeeded = 200
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor TankTracks
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  TurnRate = 180
  Acceleration = 100
  Braking = 100
End
Locomotor TruckTracks
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  TurnRate = 180
  Acceleration = 100
  Braking = 100
End
Object AmericaTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL TankTracks
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
  GeometryHeight = 8
End
Object AmericaSupplyTruck
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_Supply
    MaxBoxes = 2
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL TruckTracks
  Geometry = BOX
  GeometryMajorRadius = 12
  GeometryMinorRadius = 8
  GeometryHeight = 8
End
";

fn parameter(parameter_type: i32) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter_type)
    }
}

fn int_parameter(value: i32) -> Parameter {
    Parameter {
        int: value,
        ..parameter(parameter::INT)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script(name: &[u8], actions: Vec<ScriptAction>) -> Script {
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
        actions,
        false_actions: Vec::new(),
    }
}

fn script_list(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![script(b"StatusActions", actions)],
        groups: Vec::new(),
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

fn team(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    owner: &str,
    singleton: bool,
    priority: Option<(i32, i32, i32)>,
) -> Dict {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString(name.into()));
    set(b"teamOwner", DictValue::AsciiString(owner.into()));
    set(b"teamIsSingleton", DictValue::Bool(singleton));
    if let Some((priority, success, failure)) = priority {
        set(b"teamProductionPriority", DictValue::Int(priority));
        set(
            b"teamProductionPrioritySuccessIncrease",
            DictValue::Int(success),
        );
        set(
            b"teamProductionPriorityFailureDecrease",
            DictValue::Int(failure),
        );
    }
    dict
}

/// A new game with the neutral player, human `Player_1` and computer
/// `Player_2`, their default teams, and the script teams.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList {
        sides: vec![
            side(&mut keys, "", false),
            side(&mut keys, "Player_1", true),
            side(&mut keys, "Player_2", false),
        ],
        teams: Vec::new(),
    };
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_1", "Player_1", true, None));
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_2", "Player_2", true, None));
    sides.teams.push(team(
        &mut keys,
        "PriorityTeam",
        "Player_1",
        false,
        Some((10, 5, 3)),
    ));
    sides
        .teams
        .push(team(&mut keys, "SpinTeam", "Player_1", false, None));
    sides
        .teams
        .push(team(&mut keys, "UntouchedTeam", "Player_1", false, None));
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
    assert!(players.players[1].default_team.is_some());
    assert!(players.players[2].default_team.is_some());

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn make_busy(list: &mut ObjectList, object: usize) {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let machine = ai.machine.as_mut().expect("an AI machine");
    machine.state = AiStateId::Busy;
}

fn ai_is_idle(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.is_idle()
}

fn install_scripts(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, scripts: &ScriptList) {
    let mut sides = vec![None; ctx.players.players.len()];
    sides[1] = Some(scripts);
    list.scripts = Some(script_engine::new_map(
        ctx.teams,
        ctx.name_keys,
        ctx.random,
        &sides,
    ));
}

/// Run the script list once for player 1, as the first frame of a game does.
fn run_scripts(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    scripts: &ScriptList,
) -> std::io::Result<()> {
    install_scripts(list, ctx, scripts);
    script_engine::update(list, ctx)
}

#[test]
fn team_spin_for_framecount_sets_its_team_timer_and_leaves_an_absent_team_alone() {
    with_game(|list, ctx| {
        let spin = ctx.teams.find_team(b"SpinTeam", ctx.name_keys).unwrap();
        let untouched = ctx
            .teams
            .find_team(b"UntouchedTeam", ctx.name_keys)
            .unwrap();
        let spinner = spawn(list, ctx, b"AmericaTank", spin, [20.0, 20.0, 0.0]);
        let other = spawn(list, ctx, b"AmericaTank", untouched, [40.0, 20.0, 0.0]);
        // A team's sequential timer is held while the team is not idle, so
        // the action's exact value is observable in this update.
        make_busy(list, spinner);
        make_busy(list, other);
        assert!(!ai_is_idle(list, spinner));

        let spin_script = Rc::new(script(
            b"SpinSequence",
            vec![then(
                action::TEAM_SPIN_FOR_FRAMECOUNT,
                vec![
                    name_parameter(parameter::TEAM, b"SpinTeam"),
                    int_parameter(90),
                ],
            )],
        ));
        let untouched_script = Rc::new(script(
            b"UntouchedSequence",
            vec![then(
                action::TEAM_SPIN_FOR_FRAMECOUNT,
                vec![
                    name_parameter(parameter::TEAM, b"UntouchedTeam"),
                    int_parameter(55),
                ],
            )],
        ));
        // The absent team's normal script action must not pick another
        // team's sequential script.
        let scripts = script_list(vec![then(
            action::TEAM_SPIN_FOR_FRAMECOUNT,
            vec![
                name_parameter(parameter::TEAM, b"MissingTeam"),
                int_parameter(45),
            ],
        )]);
        install_scripts(list, ctx, &scripts);
        list.scripts
            .as_mut()
            .unwrap()
            .sequential_scripts
            .push(SequentialScript {
                team: Some(spin),
                object: INVALID_ID,
                script: spin_script,
                current_instruction: -1,
                times_to_loop: 0,
                frames_to_wait: 0,
                dont_advance_instruction: false,
                next: None,
            });
        list.scripts
            .as_mut()
            .unwrap()
            .sequential_scripts
            .push(SequentialScript {
                team: Some(untouched),
                object: INVALID_ID,
                script: untouched_script,
                current_instruction: -1,
                times_to_loop: 0,
                frames_to_wait: -1,
                dont_advance_instruction: false,
                next: None,
            });
        script_engine::update(list, ctx).unwrap();

        let scripts = list.scripts.as_ref().unwrap();
        let spin_at = scripts
            .sequential_scripts
            .iter()
            .position(|s| s.team == Some(spin))
            .expect("the spin team's sequential script");
        let untouched_at = scripts
            .sequential_scripts
            .iter()
            .position(|s| s.team == Some(untouched))
            .expect("the untouched team's sequential script");
        assert_eq!(scripts.sequential_scripts[spin_at].frames_to_wait, 90);
        assert_eq!(scripts.sequential_scripts[untouched_at].frames_to_wait, -1);
        assert_eq!(
            scripts.sequential_scripts[untouched_at].current_instruction,
            -1
        );
    });
}

#[test]
fn team_set_stealth_enabled_sets_then_clears_the_unstealthed_bit_on_every_member() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let first = spawn(list, ctx, b"AmericaTank", team, [10.0, 10.0, 0.0]);
        let second = spawn(list, ctx, b"AmericaTank", team, [20.0, 10.0, 0.0]);
        assert_eq!(list.objects[first].script_status, 0);
        assert_eq!(list.objects[second].script_status, 0);

        let disable = script_list(vec![then(
            action::TEAM_SET_STEALTH_ENABLED,
            vec![
                name_parameter(parameter::TEAM, b"teamPlayer_1"),
                int_parameter(0),
            ],
        )]);
        run_scripts(list, ctx, &disable).unwrap();
        assert_eq!(
            list.objects[first].script_status,
            OBJECT_STATUS_SCRIPT_UNSTEALTHED
        );
        assert_eq!(
            list.objects[second].script_status,
            OBJECT_STATUS_SCRIPT_UNSTEALTHED
        );

        let enable = script_list(vec![then(
            action::TEAM_SET_STEALTH_ENABLED,
            vec![
                name_parameter(parameter::TEAM, b"teamPlayer_1"),
                int_parameter(1),
            ],
        )]);
        run_scripts(list, ctx, &enable).unwrap();
        assert_eq!(list.objects[first].script_status, 0);
        assert_eq!(list.objects[second].script_status, 0);
    });
}

#[test]
fn team_priority_actions_change_the_prototype_for_success_and_failure() {
    with_game(|list, ctx| {
        let team = ctx.teams.find_team(b"PriorityTeam", ctx.name_keys).unwrap();
        spawn(list, ctx, b"AmericaTank", team, [10.0, 10.0, 0.0]);
        let prototype = ctx.teams.teams[team].prototype;
        assert_eq!(
            ctx.teams.prototypes[prototype].template.production_priority,
            10
        );

        let increase = script_list(vec![then(
            action::TEAM_INCREASE_PRIORITY,
            vec![name_parameter(parameter::TEAM, b"PriorityTeam")],
        )]);
        run_scripts(list, ctx, &increase).unwrap();
        assert_eq!(
            ctx.teams.prototypes[prototype].template.production_priority,
            15
        );

        let decrease = script_list(vec![then(
            action::TEAM_DECREASE_PRIORITY,
            vec![name_parameter(parameter::TEAM, b"PriorityTeam")],
        )]);
        run_scripts(list, ctx, &decrease).unwrap();
        assert_eq!(
            ctx.teams.prototypes[prototype].template.production_priority,
            12
        );
    });
}

#[test]
fn player_add_skillpoints_uses_the_modifier_and_rank_level_cap() {
    with_game(|list, ctx| {
        let player = ctx
            .players
            .find_player_with_name_key(ctx.name_keys.name_to_key(b"Player_1"));
        let player = player.expect("Player_1");
        assert_eq!(ctx.players.players[player].skill_points, 0);
        assert_eq!(ctx.players.players[player].skill_points_modifier, 1.0);
        assert_eq!(ctx.players.players[player].rank_level, 1);
        assert_eq!(ctx.players.players[player].level_up, 200);

        let add = script_list(vec![then(
            action::PLAYER_ADD_SKILLPOINTS,
            vec![
                name_parameter(parameter::SIDE, b"Player_1"),
                int_parameter(25),
            ],
        )]);
        run_scripts(list, ctx, &add).unwrap();
        // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1.
        assert_eq!(ctx.players.players[player].skill_points, 26);
        // 25 is below the next rank's 200 points, so no level is gained.
        assert_eq!(ctx.players.players[player].rank_level, 1);
        assert_eq!(ctx.players.players[player].level_up, 200);

        let subtract = script_list(vec![then(
            action::PLAYER_ADD_SKILLPOINTS,
            vec![
                name_parameter(parameter::SIDE, b"Player_1"),
                int_parameter(-5),
            ],
        )]);
        run_scripts(list, ctx, &subtract).unwrap();
        // A negative delta keeps its value: fast_float_ceil only offsets
        // non-negative values (ea-BaseType.h:222-228), so 26 - 5 = 21.
        assert_eq!(ctx.players.players[player].skill_points, 21);
        assert_eq!(ctx.players.players[player].rank_level, 1);
    });
}

#[test]
fn resume_supply_trucking_forces_only_idle_human_supply_trucks() {
    with_game(|list, ctx| {
        let human_team = ctx.players.players[1].default_team.unwrap();
        let computer_team = ctx.players.players[2].default_team.unwrap();
        let idle_human = spawn(
            list,
            ctx,
            b"AmericaSupplyTruck",
            human_team,
            [10.0, 10.0, 0.0],
        );
        let moving_human = spawn(
            list,
            ctx,
            b"AmericaSupplyTruck",
            human_team,
            [20.0, 10.0, 0.0],
        );
        let idle_computer = spawn(
            list,
            ctx,
            b"AmericaSupplyTruck",
            computer_team,
            [30.0, 10.0, 0.0],
        );
        let idle_tank = spawn(list, ctx, b"AmericaTank", human_team, [40.0, 10.0, 0.0]);
        assert!(ai_is_idle(list, idle_human));
        make_busy(list, moving_human);
        assert!(!ai_is_idle(list, moving_human));
        assert!(ai_is_idle(list, idle_computer));
        assert!(ai_is_idle(list, idle_tank));

        let scripts = script_list(vec![then(action::RESUME_SUPPLY_TRUCKING, Vec::new())]);
        run_scripts(list, ctx, &scripts).unwrap();

        assert!(force_wanting(list, idle_human));
        assert!(!force_wanting(list, moving_human));
        // The action passes an empty player name, so a computer player's
        // supply trucks are not visited.
        assert!(!force_wanting(list, idle_computer));
        // An idle non-supply unit has no SupplyTruckAIInterface.
        assert!(!force_wanting(list, idle_tank));
    });
}

fn force_wanting(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.force_wanting
}

#[test]
fn collect_nearby_and_create_team_from_captured_units_are_no_ops() {
    with_game(|list, ctx| {
        let team = ctx.teams.find_team(b"PriorityTeam", ctx.name_keys).unwrap();
        spawn(list, ctx, b"AmericaTank", team, [10.0, 10.0, 0.0]);
        let objects = list.objects.len();
        let members = ctx.teams.teams[team].members.clone();
        let actions = vec![
            then(
                action::TEAM_COLLECT_NEARBY_FOR_TEAM,
                vec![name_parameter(parameter::TEAM, b"PriorityTeam")],
            ),
            then(
                action::TEAM_COLLECT_NEARBY_FOR_TEAM,
                vec![name_parameter(parameter::TEAM, b"MissingTeam")],
            ),
            then(
                action::PLAYER_CREATE_TEAM_FROM_CAPTURED_UNITS,
                vec![
                    name_parameter(parameter::SIDE, b"Player_1"),
                    name_parameter(parameter::TEAM, b"PriorityTeam"),
                ],
            ),
            then(
                action::PLAYER_CREATE_TEAM_FROM_CAPTURED_UNITS,
                vec![
                    name_parameter(parameter::SIDE, b"MissingPlayer"),
                    name_parameter(parameter::TEAM, b"MissingTeam"),
                ],
            ),
        ];
        run_scripts(list, ctx, &script_list(actions)).unwrap();
        assert_eq!(list.objects.len(), objects);
        assert_eq!(ctx.teams.teams[team].members, members);
    });
}

#[test]
fn client_actions_are_kept_in_order_only_when_a_client_asks() {
    with_game(|list, ctx| {
        let actions = vec![
            then(
                action::DISPLAY_TEXT,
                vec![name_parameter(parameter::LOCALIZED_TEXT, b"MAP:Hello")],
            ),
            then(action::CAMERA_LETTERBOX_BEGIN, Vec::new()),
            then(action::RADAR_DISABLE, Vec::new()),
        ];
        let scripts = script_list(actions.clone());
        install_scripts(list, ctx, &scripts);
        list.scripts.as_mut().unwrap().client_actions = Some(Vec::new());
        script_engine::update(list, ctx).unwrap();
        assert_eq!(
            list.scripts.as_ref().unwrap().client_actions.as_deref(),
            Some(&actions[..])
        );
        // Without a client nothing is kept.
        run_scripts(list, ctx, &scripts).unwrap();
        assert_eq!(list.scripts.as_ref().unwrap().client_actions, None);
    });
}

#[test]
fn the_debug_victory_ends_the_game_as_a_victory_script_does() {
    with_game(|list, ctx| {
        let scripts = script_list(Vec::new());
        install_scripts(list, ctx, &scripts);
        script_engine::debug_victory(list, ctx).unwrap();
        let engine = list.scripts.as_ref().unwrap();
        assert_eq!(engine.victorious, Some(true));
        assert_eq!(engine.end_game_timer, 120);
    });
}
