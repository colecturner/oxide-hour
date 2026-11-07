//! The skirmish approach action's bridge check and the stock-map script
//! actions that used the final unported arm: `SKIRMISH_FOLLOW_APPROACH_PATH`
//! wiring `AISkirmishPlayer::checkBridges`, `NAMED_FIRE_SPECIAL_POWER_AT_NAMED`,
//! `NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH` and
//! `TEAM_GUARD_SUPPLY_CENTER`. These run through the real INI, script engine,
//! object factory, terrain bridges and command buttons.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, DozerIdle, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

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
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
SpecialPower TestPower
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 90
End
ObjectCreationList TestOcl
  CreateObject
    ObjectNames = Marker
  End
End
Object Marker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object Scout
  KindOf = INFANTRY
  CommandSet = WaypointSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = TestPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 0
    BoredRange = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object BridgePost
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 50.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object Warehouse
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 5
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
CommandButton Command_WaypointPower
  Command = SPECIAL_POWER
  SpecialPower = TestPower
  Options = CAN_USE_WAYPOINTS
End
CommandButton Command_NoWaypoints
  Command = SPECIAL_POWER
  SpecialPower = TestPower
  Options = OK_FOR_MULTI_SELECT
End
CommandSet WaypointSet
  1 = Command_WaypointPower
  2 = Command_NoWaypoints
End
Bridge BridgeDeck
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

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        parameter_type,
        string: name.to_vec(),
        ..parameter()
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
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

/// `CREATE_NAMED_ON_TEAM_AT_WAYPOINT`, which registers the object under the
/// script name the later actions resolve.
fn create_named(name: &[u8], thing: &[u8], team: &[u8], waypoint: &[u8]) -> ScriptAction {
    then(
        action::CREATE_NAMED_ON_TEAM_AT_WAYPOINT,
        vec![
            name_parameter(parameter::UNIT, name),
            name_parameter(parameter::OBJECT_TYPE, thing),
            name_parameter(parameter::TEAM, team),
            name_parameter(parameter::WAYPOINT, waypoint),
        ],
    )
}

/// Both approach waypoints carry the label the enemy's start index 1
/// selects; the first is on the unit's side of the water, the second is
/// beyond the destroyed bridge.
fn approach_waypoints() -> Vec<Waypoint> {
    [[150.0, 205.0, 0.0], [550.0, 205.0, 0.0]]
        .into_iter()
        .enumerate()
        .map(|(id, location)| Waypoint {
            id: id as u32,
            name: format!("Waypoint{id}").into_bytes(),
            location,
            path_labels: [b"Approach2".to_vec(), Vec::new(), Vec::new()],
            bi_directional: false,
            links: Vec::new(),
        })
        .collect()
}

fn special_power_waypoints() -> Vec<Waypoint> {
    vec![Waypoint {
        id: 0,
        name: b"PowerSpot".to_vec(),
        location: [200.0, 200.0, 0.0],
        path_labels: [b"PowerPath".to_vec(), Vec::new(), Vec::new()],
        bi_directional: false,
        links: Vec::new(),
    }]
}

fn guard_waypoints() -> Vec<Waypoint> {
    Vec::new()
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

/// A two-player game whose `Computer` side runs the scripts, with the
/// `BuildTeam` team owned by it. The terrain has a water strip and a
/// destroyed bridge between the approach waypoints; the bridge's damage
/// object is a damaged `BridgePost` on the computer's default team.
fn with_game<S, R>(waypoints: Vec<Waypoint>, scripts: Vec<Script>, setup: S, run: R)
where
    S: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
    R: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        sides.sides.push(side(&mut keys, name, human));
    }
    let mut team_dict = Dict::default();
    team_dict.set(
        keys.name_to_key(b"teamName"),
        DictValue::AsciiString(b"BuildTeam".to_vec()),
    );
    team_dict.set(
        keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString(b"Computer".to_vec()),
    );
    sides.teams.push(team_dict);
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
        waypoints: &waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let computer = players
        .find_player_with_name_key(keys.name_to_key(b"Computer"))
        .expect("the computer player");
    players.players[computer].set_player_type(PlayerType::Computer, true, false);
    assert_eq!(
        players.players[computer]
            .ai
            .as_ref()
            .expect("the computer's AI")
            .kind,
        iron_dunes_logic::player::AiKind::Skirmish
    );
    teams.create_team(b"BuildTeam", &mut keys).unwrap();

    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let triggers = vec![PolygonTrigger {
        is_water_area: true,
        points: vec![
            [250, -10, 50],
            [350, -10, 50],
            [350, 410, 50],
            [250, 410, 50],
        ],
        ..PolygonTrigger::default()
    }];
    let mut terrain = Terrain::new(&height_map, &triggers, false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.bridges.push(Bridge::new(
        b"BridgeDeck".to_vec(),
        BridgeInfo {
            from: [200.0, 205.0, 1.0],
            to: [400.0, 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [200.0, 225.0, 1.0],
            from_right: [200.0, 185.0, 1.0],
            to_left: [400.0, 225.0, 1.0],
            to_right: [400.0, 185.0, 1.0],
        },
    ));
    let deck = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = deck;
    assert_ne!(deck, LAYER_GROUND);
    list.pathfinder.layers[usize::from(deck)].destroyed = true;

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
        force_idle_frames: 0,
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

    // The bridge's damage-system object is a damaged stand-in rather than a
    // KINDOF_BRIDGE object, which `canRepairObject` still refuses.
    let default_team = ctx.players.players[computer]
        .default_team
        .expect("the computer's default team");
    let template = ctx.things.find_index(b"BridgePost").expect("a bridge post");
    let bridge = new_object(&mut list, &mut ctx, template, Some(default_team), 0).unwrap();
    set_position(&mut list, &ctx, bridge, [180.0, 205.0, 0.0]).unwrap();
    list.bridges[0].object = Some(list.objects[bridge].id);

    setup(&mut list, &mut ctx, computer);
    partition::update(&mut list, &mut ctx).unwrap();

    let side_scripts = [None, None, Some(&scripts)];
    list.scripts = Some(script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &side_scripts,
    ));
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
        force_idle_frames: 0,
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
    run(&mut list, &mut ctx, computer);
}

fn member_named(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize, name: &[u8]) -> usize {
    ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .find(|&member| ctx.things.templates[list.objects[member].template].name == name)
        .unwrap_or_else(|| panic!("no {} on the team", String::from_utf8_lossy(name)))
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(name)
        .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn team(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.teams
        .find_team(name, ctx.name_keys)
        .expect("the fixture's team")
}

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    &ai.machine.as_ref().expect("a state machine").state
}

fn repair_target(list: &ObjectList, dozer: usize) -> Option<ObjectId> {
    let module = list.objects[dozer]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[dozer].modules[module].state else {
        unreachable!("an AI module")
    };
    let DozerIdle {
        repair_task: task, ..
    } = ai.dozer.as_ref().expect("a dozer's primary machine");
    task.as_ref().map(|task| task.target)
}

fn guard_position(list: &ObjectList, object: usize) -> [f32; 3] {
    match state(list, object) {
        AiStateId::Guard(guard) => guard.position,
        other => panic!("the unit is not guarding: {other:?}"),
    }
}

fn approach_action(as_team: i32) -> ScriptAction {
    then(
        action::SKIRMISH_FOLLOW_APPROACH_PATH,
        vec![
            name_parameter(parameter::TEAM, b"BuildTeam"),
            name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Approach"),
            int_parameter(as_team),
        ],
    )
}

#[test]
fn follow_approach_path_checks_the_bridge_from_the_chosen_waypoint() {
    let scripts = vec![script(b"FollowApproach", vec![approach_action(0)])];
    with_game(
        approach_waypoints(),
        scripts,
        |list, ctx, _| {
            let build = team(ctx, b"BuildTeam");
            ctx.players.players[1].mp_start_index = 1;
            spawn(list, ctx, b"Scout", build, [50.0, 205.0, 0.0]);
            spawn(list, ctx, b"Dozer", build, [50.0, 215.0, 0.0]);
        },
        |list, ctx, _| {
            update_objects(list, ctx).expect("the approach path is dispatched");
            let build = ctx
                .teams
                .find_team(b"BuildTeam", ctx.name_keys)
                .expect("the build team");
            let scout = member_named(list, ctx, build, b"Scout");
            let dozer = member_named(list, ctx, build, b"Dozer");
            let bridge = list.bridges[0].object.expect("the bridge's object");
            assert_eq!(repair_target(list, dozer), Some(bridge));
            let AiStateId::FollowWaypointPath(follow) = state(list, scout) else {
                panic!("the scout is not following: {:?}", state(list, scout));
            };
            assert_eq!(follow.current_waypoint, Some(0));
        },
    );
}

#[test]
fn the_first_team_member_is_the_one_whose_bridge_check_runs() {
    // `doTeamFollowSkirmishApproachPath` takes the first member of the
    // team's list, whether or not it has an AI. A marker first leaves the
    // later scout's AI out of the check, as retail does.
    let scripts = vec![script(b"FollowApproach", vec![approach_action(0)])];
    with_game(
        approach_waypoints(),
        scripts,
        |list, ctx, _| {
            let build = team(ctx, b"BuildTeam");
            ctx.players.players[1].mp_start_index = 1;
            spawn(list, ctx, b"Scout", build, [55.0, 205.0, 0.0]);
            spawn(list, ctx, b"Dozer", build, [50.0, 215.0, 0.0]);
            // Team members are inserted at the front: the marker spawned
            // last is the first unit the approach action checks.
            spawn(list, ctx, b"Marker", build, [50.0, 205.0, 0.0]);
        },
        |list, ctx, _| {
            update_objects(list, ctx).expect("the approach path is dispatched");
            let build = ctx
                .teams
                .find_team(b"BuildTeam", ctx.name_keys)
                .expect("the build team");
            let dozer = member_named(list, ctx, build, b"Dozer");
            assert_eq!(repair_target(list, dozer), None);
        },
    );
}

#[test]
fn move_to_approach_path_does_not_check_bridges() {
    let scripts = vec![script(
        b"MoveApproach",
        vec![then(
            action::SKIRMISH_MOVE_TO_APPROACH_PATH,
            vec![
                name_parameter(parameter::TEAM, b"BuildTeam"),
                name_parameter(parameter::SKIRMISH_WAYPOINT_PATH, b"Approach"),
            ],
        )],
    )];
    with_game(
        approach_waypoints(),
        scripts,
        |list, ctx, _| {
            let build = team(ctx, b"BuildTeam");
            ctx.players.players[1].mp_start_index = 1;
            spawn(list, ctx, b"Scout", build, [50.0, 205.0, 0.0]);
            spawn(list, ctx, b"Dozer", build, [50.0, 215.0, 0.0]);
        },
        |list, ctx, _| {
            update_objects(list, ctx).expect("the move is dispatched");
            let build = ctx
                .teams
                .find_team(b"BuildTeam", ctx.name_keys)
                .expect("the build team");
            let dozer = member_named(list, ctx, build, b"Dozer");
            assert_eq!(repair_target(list, dozer), None);
        },
    );
}

#[test]
fn named_fire_special_power_at_named_uses_its_named_target() {
    let scripts = vec![script(
        b"FireAtNamed",
        vec![
            create_named(b"Caster", b"Scout", b"BuildTeam", b"PowerSpot"),
            create_named(b"Target", b"Marker", b"BuildTeam", b"PowerSpot"),
            then(
                action::NAMED_FIRE_SPECIAL_POWER_AT_NAMED,
                vec![
                    name_parameter(parameter::UNIT, b"Caster"),
                    name_parameter(parameter::SPECIAL_POWER, b"TestPower"),
                    name_parameter(parameter::UNIT, b"Target"),
                ],
            ),
        ],
    )];
    with_game(
        special_power_waypoints(),
        scripts,
        |_, _, _| {},
        |list, ctx, _| {
            update_objects(list, ctx).expect("the named power is dispatched");
            assert_eq!(
                list.scripts
                    .as_ref()
                    .unwrap()
                    .triggered_special_powers
                    .len(),
                1
            );
            assert_eq!(
                list.scripts.as_ref().unwrap().triggered_special_powers[0].1,
                b"TestPower"
            );
        },
    );
}

#[test]
fn named_fire_special_power_at_named_needs_the_target() {
    let scripts = vec![script(
        b"FireAtNamed",
        vec![
            create_named(b"Caster", b"Scout", b"BuildTeam", b"PowerSpot"),
            then(
                action::NAMED_FIRE_SPECIAL_POWER_AT_NAMED,
                vec![
                    name_parameter(parameter::UNIT, b"Caster"),
                    name_parameter(parameter::SPECIAL_POWER, b"TestPower"),
                    name_parameter(parameter::UNIT, b"MissingTarget"),
                ],
            ),
        ],
    )];
    with_game(
        special_power_waypoints(),
        scripts,
        |_, _, _| {},
        |list, ctx, _| {
            update_objects(list, ctx).expect("a missing target is a no-op");
            assert!(list
                .scripts
                .as_ref()
                .unwrap()
                .triggered_special_powers
                .is_empty());
        },
    );
}

#[test]
fn named_use_command_button_using_waypoint_path_triggers_the_power() {
    let scripts = vec![script(
        b"UseWaypointPower",
        vec![
            create_named(b"Caster", b"Scout", b"BuildTeam", b"PowerSpot"),
            then(
                action::NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH,
                vec![
                    name_parameter(parameter::UNIT, b"Caster"),
                    name_parameter(parameter::COMMANDBUTTON_ABILITY, b"Command_WaypointPower"),
                    name_parameter(parameter::WAYPOINT_PATH, b"PowerPath"),
                ],
            ),
        ],
    )];
    with_game(
        special_power_waypoints(),
        scripts,
        |_, _, _| {},
        |list, ctx, _| {
            let build = ctx
                .teams
                .find_team(b"BuildTeam", ctx.name_keys)
                .expect("the build team");
            ctx.frame = 100;
            update_objects(list, ctx).expect("the waypoint power is dispatched");
            let caster = ctx.teams.teams[build]
                .members
                .iter()
                .copied()
                .find(|&member| list.objects[member].name == b"Caster")
                .expect("the named caster");
            assert_eq!(
                list.scripts.as_ref().unwrap().triggered_special_powers,
                vec![(
                    ctx.teams.prototypes[ctx.teams.teams[build].prototype].owner,
                    b"TestPower".to_vec(),
                    list.objects[caster].id,
                )]
            );
        },
    );
}

#[test]
fn a_command_button_without_can_use_waypoints_does_nothing() {
    let scripts = vec![script(
        b"UseWaypointPower",
        vec![
            create_named(b"Caster", b"Scout", b"BuildTeam", b"PowerSpot"),
            then(
                action::NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH,
                vec![
                    name_parameter(parameter::UNIT, b"Caster"),
                    name_parameter(parameter::COMMANDBUTTON_ABILITY, b"Command_NoWaypoints"),
                    name_parameter(parameter::WAYPOINT_PATH, b"PowerPath"),
                ],
            ),
        ],
    )];
    with_game(
        special_power_waypoints(),
        scripts,
        |_, _, _| {},
        |list, ctx, _| {
            ctx.frame = 100;
            update_objects(list, ctx).expect("the button is ignored");
            assert!(list
                .scripts
                .as_ref()
                .unwrap()
                .triggered_special_powers
                .is_empty());
        },
    );
}

#[test]
fn a_waypoint_path_that_does_not_exist_does_nothing() {
    let scripts = vec![script(
        b"UseWaypointPower",
        vec![
            create_named(b"Caster", b"Scout", b"BuildTeam", b"PowerSpot"),
            then(
                action::NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH,
                vec![
                    name_parameter(parameter::UNIT, b"Caster"),
                    name_parameter(parameter::COMMANDBUTTON_ABILITY, b"Command_WaypointPower"),
                    name_parameter(parameter::WAYPOINT_PATH, b"MissingPath"),
                ],
            ),
        ],
    )];
    with_game(
        special_power_waypoints(),
        scripts,
        |_, _, _| {},
        |list, ctx, _| {
            ctx.frame = 100;
            update_objects(list, ctx).expect("a missing path is a no-op");
            assert!(list
                .scripts
                .as_ref()
                .unwrap()
                .triggered_special_powers
                .is_empty());
        },
    );
}

#[test]
fn team_guard_supply_center_guards_the_source_toward_the_enemy() {
    let scripts = vec![script(
        b"GuardSupply",
        vec![then(
            action::TEAM_GUARD_SUPPLY_CENTER,
            vec![
                name_parameter(parameter::TEAM, b"BuildTeam"),
                int_parameter(1),
            ],
        )],
    )];
    with_game(
        guard_waypoints(),
        scripts,
        |list, ctx, computer| {
            let build = team(ctx, b"BuildTeam");
            let human = ctx
                .players
                .players
                .iter()
                .position(|p| p.player_type == PlayerType::Human)
                .expect("the human player");
            let human_team = ctx.players.players[human]
                .default_team
                .expect("the human's default team");
            ctx.players.players[computer].current_enemy = Some(human);
            if let Some(ai) = ctx.players.players[computer].ai.as_mut() {
                ai.frame_to_check_enemy = u32::MAX;
            }
            spawn(list, ctx, b"Warehouse", build, [300.0, 200.0, 0.0]);
            spawn(
                list,
                ctx,
                b"EnemyStructure",
                human_team,
                [600.0, 200.0, 0.0],
            );
            spawn(list, ctx, b"Scout", build, [50.0, 50.0, 0.0]);
        },
        |list, ctx, _| {
            update_objects(list, ctx).expect("the guard order is dispatched");
            let build = ctx
                .teams
                .find_team(b"BuildTeam", ctx.name_keys)
                .expect("the build team");
            let scouts: Vec<_> = ctx.teams.teams[build]
                .members
                .iter()
                .copied()
                .filter(|&member| {
                    list.objects[member]
                        .modules
                        .iter()
                        .any(|m| matches!(m.state, ModuleState::Ai(_)))
                })
                .collect();
            let guard = guard_position(list, scouts[0]);
            let expected_x = 300.0 + 20.0_f32.hypot(10.0) * 0.8;
            assert!((guard[0] - expected_x).abs() < 0.001, "{guard:?}");
            assert!((guard[1] - 200.0).abs() < 0.001, "{guard:?}");
            assert_eq!(
                ctx.teams.teams[build].members.len(),
                2,
                "only the warehouse and scout are on the team"
            );
        },
    );
}
