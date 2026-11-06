// The script actions that order AI-driven exits: `NAMED_EXIT_ALL`,
// `TEAM_EXIT_ALL`, `TEAM_EXIT_ALL_BUILDINGS`, `NAMED_EXIT_BUILDING` and
// `PLAYER_EXIT_ALL_BUILDINGS`. They run through the script engine on
// containers created by real INI templates, order each rider out through
// its AI exit state with `CMD_FROM_SCRIPT`, and the player action visits
// only `KINDOF_STRUCTURE` members as `Player::ungarrisonAllUnits` does.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::update::{Phase, UpdateRef};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Transport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    InitialPayload = Rifleman 2
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object StructureTransport
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    InitialPayload = Rifleman 2
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
";

/// The team instances the tests name in their scripts, and the local player.
struct TeamIds {
    a: usize,
    b: usize,
    human: usize,
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, &TeamIds),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys: NameKeyGenerator = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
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
    for team_name in ["TeamA", "TeamB", "EmptyTeam"] {
        let mut team_dict = Dict::default();
        team_dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(team_name.as_bytes().to_vec()),
        );
        team_dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(b"Player_1".to_vec()),
        );
        sides.teams.push(team_dict);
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
        waypoints: &[],
        ranks: &data.ranks,
        network: false,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let human = players.local;
    let a = teams.create_team(b"TeamA", &mut keys).expect("TeamA");
    let b = teams.create_team(b"TeamB", &mut keys).expect("TeamB");
    teams
        .create_team(b"EmptyTeam", &mut keys)
        .expect("EmptyTeam");

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);

    let mut random = Random::new(1);
    let mut list = ObjectList::default();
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
    list.partition.init(&data.global_data, Some(&terrain));
    pathfind::new_map(&mut list, &ctx);
    let ids = TeamIds { a, b, human };
    f(&mut list, &mut ctx, &ids);
}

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

fn unit_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter::UNIT)
    }
}

fn team_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter::TEAM)
    }
}

fn side_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter::SIDE)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

/// Runs `actions` as a one-shot unconditional script of the local player.
fn install_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    actions: Vec<ScriptAction>,
) {
    let scripts = ScriptList {
        scripts: vec![Script {
            name: b"ExitActions".to_vec(),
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
        }],
        groups: Vec::new(),
    };
    let side = ctx.players.local;
    let mut sides: Vec<Option<&ScriptList>> = vec![None; side + 1];
    sides[side] = Some(&scripts);
    list.scripts = Some(script_engine::new_map(
        &*ctx.teams,
        &mut *ctx.name_keys,
        &mut *ctx.random,
        &sides,
    ));
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

/// Three frames with no script, so an `InitialPayload` transport has made
/// and updated its riders before the script orders them out.
fn load(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    for _ in 0..3 {
        update_objects(list, ctx).unwrap();
    }
}

fn transport_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport module")
}

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    match &list.objects[object].modules[transport_module(list, object)].state {
        ModuleState::Transport(contain) => contain.contained.clone(),
        _ => unreachable!("a transport module"),
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn exit_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    match ai_state(list, object).machine.as_ref()?.state {
        AiStateId::Exit { goal } => Some(goal),
        _ => None,
    }
}

fn assert_exit_with_script_source(list: &ObjectList, rider: usize, container: usize) {
    assert_eq!(
        exit_goal(list, rider),
        Some(list.objects[container].id),
        "the rider is exiting its container"
    );
    assert_eq!(
        ai_state(list, rider).last_command_source,
        CommandSource::Script,
        "the exit keeps the script's command source"
    );
}

/// Puts a rider's AI update to sleep for `frames`, as an idle rider's state
/// machine does. `GameLogic` runs scripts before its sleepy modules, so a
/// rider that is not due keeps the `AIExit` order for the frame the script
/// runs; `wakeUpNow` then wakes it for the next frame, and `settle` follows
/// it out.
fn sleep_ai(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, frames: u32) {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let phase = match list.objects[object].modules[module]
        .update
        .as_ref()
        .expect("an AI update module")
        .phase()
    {
        0 => Phase::Initial,
        1 => Phase::Physics,
        2 => Phase::Normal,
        _ => Phase::Final,
    };
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        frames,
        phase,
    );
}

/// Enough frames for every rider of a transport to leave by its door.
fn settle(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, container: usize) {
    for _ in 0..30 {
        update_objects(list, ctx).unwrap();
        if contained(list, container).is_empty() {
            return;
        }
    }
    panic!("the riders left");
}

#[test]
fn named_exit_all_orders_each_rider_out_with_the_script_source() {
    with_game(|list, ctx, teams| {
        let transport = spawn(list, ctx, b"Transport", teams.a, [100.0, 100.0, 0.0]);
        list.objects[transport].name = b"TransportOne".to_vec();
        load(list, ctx);
        let riders = contained(list, transport);
        assert_eq!(riders.len(), 2);
        for &rider in &riders {
            sleep_ai(list, ctx, rider, 5);
        }

        install_script(
            list,
            ctx,
            vec![then(
                action::NAMED_EXIT_ALL,
                vec![unit_parameter(b"TransportOne")],
            )],
        );
        update_objects(list, ctx).expect("NAMED_EXIT_ALL is ported");

        for &rider in &riders {
            assert_exit_with_script_source(list, rider, transport);
        }
        settle(list, ctx, transport);
        for rider in riders {
            assert_eq!(list.objects[rider].contained_by, None);
        }
    });
}

#[test]
fn team_exit_all_empties_two_transports_and_marks_every_rider_script() {
    with_game(|list, ctx, teams| {
        let first = spawn(list, ctx, b"Transport", teams.a, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Transport", teams.a, [200.0, 100.0, 0.0]);
        load(list, ctx);
        let first_riders = contained(list, first);
        let second_riders = contained(list, second);
        assert_eq!(first_riders.len(), 2);
        assert_eq!(second_riders.len(), 2);
        for &rider in first_riders.iter().chain(&second_riders) {
            sleep_ai(list, ctx, rider, 5);
        }

        install_script(
            list,
            ctx,
            vec![then(action::TEAM_EXIT_ALL, vec![team_parameter(b"TeamA")])],
        );
        update_objects(list, ctx).expect("TEAM_EXIT_ALL is ported");

        for &rider in first_riders.iter().chain(&second_riders) {
            let container = if first_riders.contains(&rider) {
                first
            } else {
                second
            };
            assert_exit_with_script_source(list, rider, container);
        }
        settle(list, ctx, first);
        settle(list, ctx, second);
        for rider in first_riders.into_iter().chain(second_riders) {
            assert_eq!(list.objects[rider].contained_by, None);
        }
    });
}

#[test]
fn team_exit_all_buildings_orders_contained_team_members_out() {
    with_game(|list, ctx, teams| {
        let transport = spawn(list, ctx, b"Transport", teams.b, [100.0, 100.0, 0.0]);
        load(list, ctx);
        let riders = contained(list, transport);
        assert_eq!(riders.len(), 2);
        // `InitialPayload` riders arrive on their player's default team; put
        // them on the team the script names, as garrisoned infantry would be.
        for &rider in &riders {
            iron_dunes_logic::capture::set_team(list, ctx, rider, teams.b).unwrap();
        }
        assert_eq!(ctx.teams.teams[teams.b].members.len(), 3);
        for &rider in &riders {
            sleep_ai(list, ctx, rider, 5);
        }

        install_script(
            list,
            ctx,
            vec![then(
                action::TEAM_EXIT_ALL_BUILDINGS,
                vec![team_parameter(b"TeamB")],
            )],
        );
        update_objects(list, ctx).expect("TEAM_EXIT_ALL_BUILDINGS is ported");

        for &rider in &riders {
            assert_exit_with_script_source(list, rider, transport);
        }
    });
}

#[test]
fn named_exit_building_orders_one_contained_infantry_out() {
    with_game(|list, ctx, teams| {
        let transport = spawn(list, ctx, b"Transport", teams.b, [100.0, 100.0, 0.0]);
        load(list, ctx);
        let riders = contained(list, transport);
        assert_eq!(riders.len(), 2);
        let named = riders[0];
        let other = riders[1];
        list.objects[named].name = b"RiderOne".to_vec();
        sleep_ai(list, ctx, named, 5);

        install_script(
            list,
            ctx,
            vec![then(
                action::NAMED_EXIT_BUILDING,
                vec![unit_parameter(b"RiderOne")],
            )],
        );
        update_objects(list, ctx).expect("NAMED_EXIT_BUILDING is ported");

        assert_exit_with_script_source(list, named, transport);
        assert_eq!(exit_goal(list, other), None);
    });
}

#[test]
fn player_exit_all_buildings_empties_structures_but_not_transports() {
    with_game(|list, ctx, teams| {
        let human_team = ctx.players.players[teams.human]
            .default_team
            .expect("the human's default team");
        let building = spawn(
            list,
            ctx,
            b"StructureTransport",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let transport = spawn(list, ctx, b"Transport", human_team, [200.0, 100.0, 0.0]);
        load(list, ctx);
        let building_riders = contained(list, building);
        let transport_riders = contained(list, transport);
        assert_eq!(building_riders.len(), 2);
        assert_eq!(transport_riders.len(), 2);
        for &rider in &building_riders {
            sleep_ai(list, ctx, rider, 5);
        }

        install_script(
            list,
            ctx,
            vec![then(
                action::PLAYER_EXIT_ALL_BUILDINGS,
                vec![side_parameter(b"Player_1")],
            )],
        );
        update_objects(list, ctx).expect("PLAYER_EXIT_ALL_BUILDINGS is ported");

        for &rider in &building_riders {
            assert_exit_with_script_source(list, rider, building);
        }
        // The transport is not a structure, so `ungarrisonAllUnits` leaves
        // it loaded and its riders untouched.
        assert_eq!(contained(list, transport), transport_riders);
        for &rider in &transport_riders {
            assert_eq!(exit_goal(list, rider), None);
            assert_eq!(list.objects[rider].contained_by, Some(transport));
        }

        settle(list, ctx, building);
        assert_eq!(contained(list, transport), transport_riders);
    });
}

#[test]
fn missing_names_and_empty_teams_are_no_ops() {
    with_game(|list, ctx, teams| {
        let transport = spawn(list, ctx, b"Transport", teams.a, [100.0, 100.0, 0.0]);
        load(list, ctx);
        let riders = contained(list, transport);
        assert_eq!(riders.len(), 2);

        install_script(
            list,
            ctx,
            vec![
                then(
                    action::NAMED_EXIT_ALL,
                    vec![unit_parameter(b"NoSuchTransport")],
                ),
                then(action::TEAM_EXIT_ALL, vec![team_parameter(b"EmptyTeam")]),
                then(
                    action::TEAM_EXIT_ALL_BUILDINGS,
                    vec![team_parameter(b"EmptyTeam")],
                ),
                then(
                    action::TEAM_EXIT_ALL_BUILDINGS,
                    vec![team_parameter(b"NoSuchTeam")],
                ),
                then(
                    action::NAMED_EXIT_BUILDING,
                    vec![unit_parameter(b"NoSuchUnit")],
                ),
                then(
                    action::PLAYER_EXIT_ALL_BUILDINGS,
                    vec![side_parameter(b"NoSuchPlayer")],
                ),
            ],
        );
        update_objects(list, ctx).expect("no action is unported");
        for _ in 0..5 {
            update_objects(list, ctx).expect("no action is unported");
        }

        assert_eq!(contained(list, transport), riders);
        for rider in riders {
            assert_eq!(exit_goal(list, rider), None);
            assert_eq!(list.objects[rider].contained_by, Some(transport));
        }
    });
}
