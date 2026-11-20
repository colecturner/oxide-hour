// The stock skirmish script actions dispatched through the real script
// engine: `ScriptActions::executeAction`'s `SKIRMISH_BUILD_*`,
// `AI_PLAYER_BUILD_SUPPLY_CENTER`, `AI_PLAYER_BUILD_TYPE_NEAREST_TEAM`,
// `SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST`, `PLAYER_SELL_EVERYTHING` and
// the sequential-only command-button waits. The implementations live in the
// skirmish AI modules; these tests prove the dispatch reaches them with the
// original parameters and order.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

/// `OBJECT_STATUS_SOLD` and `OBJECT_STATUS_UNSELECTABLE`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  SkirmishBaseDefenseExtraDistance = 40.0
  SideInfo America
    BaseDefenseStructure1 = AmericaPatriotBattery
  End
End
SpecialPower TestPower
  Enum = SPECIAL_PARTICLE_UPLINK_CANNON
  ReloadTime = 0
End
ObjectCreationList TestOcl
  CreateObject
    ObjectNames = TargetMarker
  End
End
Object TargetMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object TestLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = TestPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Barracks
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
Object AmericaPatriotBattery
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 5
  GeometryHeight = 20
  PlacementViewAngle = 30
End
Object Defense
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 1
  GeometryMinorRadius = 1
  GeometryHeight = 5
  PlacementViewAngle = 10
End
Object Factory
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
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
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object CashGenerator
  KindOf = STRUCTURE FS_POWER CASH_GENERATOR
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  PlacementViewAngle = 30
End
Object Blocker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 8
  GeometryHeight = 10
End
Object Scout
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

fn waypoint(name: &[u8], label: &[u8], x: f32, y: f32) -> Waypoint {
    let mut labels: [Vec<u8>; 3] = Default::default();
    labels[0] = label.to_vec();
    Waypoint {
        id: 0,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: labels,
        bi_directional: false,
        links: Vec::new(),
    }
}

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

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn action(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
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

fn entry(name: &[u8], location: [f32; 3]) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: false,
        num_rebuilds: 1,
        automatically_build: true,
        priority_build: false,
        health: 100,
        ..BuildListInfo::default()
    }
}

/// A three-player game (neutral, human, computer) on flat ground. The
/// computer is the only skirmish AI and owns the side scripts, so the
/// current-player `SKIRMISH_BUILD_*` actions resolve to it.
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
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let computer = players
        .find_player_with_name_key(keys.name_to_key(b"Computer"))
        .expect("the computer player");
    // `newGame` makes the second side human and later computers campaign;
    // this is the occupied skirmish slot.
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
    pathfind::new_map(&mut list, &ctx);
    setup(&mut list, &mut ctx, computer);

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
    run(&mut list, &mut ctx, computer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    position: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(name)
        .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn set_ai_base(ctx: &mut NewObjectContext<'_>, player: usize, center: [f32; 2]) {
    let ai = ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a skirmish computer player");
    ai.base_center = center;
    ai.base_radius = 100.0;
    ai.base_center_set = true;
    // Keep `getAiEnemy` from re-acquiring over the fixture's enemy.
    ai.frame_to_check_enemy = u32::MAX;
}

fn team_instance(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].instances[0]
}

#[test]
fn build_building_marks_the_current_players_entry_and_clears_the_delay() {
    let scripts = vec![script(
        b"BuildBarracks",
        vec![action(
            action::SKIRMISH_BUILD_BUILDING,
            vec![name_parameter(b"Barracks")],
        )],
    )];
    with_game(
        Vec::new(),
        scripts,
        |_, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            ctx.players.players[computer].build_list =
                vec![entry(b"Barracks", [100.0, 100.0, 0.0])];
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .build_delay = 500;
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let info = &ctx.players.players[computer].build_list[0];
            assert!(info.priority_build);
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .build_delay,
                0
            );
        },
    );
}

#[test]
fn base_defense_front_adds_the_sides_head_priority_entry() {
    let waypoints = vec![waypoint(b"Center1", b"Center1", 150.0, 0.0)];
    let scripts = vec![script(
        b"BuildDefense",
        vec![action(
            action::SKIRMISH_BUILD_BASE_DEFENSE_FRONT,
            Vec::new(),
        )],
    )];
    with_game(
        waypoints,
        scripts,
        |_, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            set_ai_base(ctx, computer, [0.0, 0.0]);
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            assert_eq!(build_list[0].template_name, b"AmericaPatriotBattery");
            assert!(build_list[0].priority_build);
            assert_eq!(build_list[0].num_rebuilds, 1);
        },
    );
}

#[test]
fn base_defense_flank_adds_the_sides_head_priority_entry() {
    // The first flank call must take Backdoor; a Flank waypoint is present
    // too so the test tells which path the placement used.
    let waypoints = vec![
        waypoint(b"Backdoor1", b"Backdoor1", 0.0, 150.0),
        waypoint(b"Flank1", b"Flank1", 150.0, 0.0),
    ];
    let scripts = vec![script(
        b"BuildFlankDefense",
        vec![action(
            action::SKIRMISH_BUILD_BASE_DEFENSE_FLANK,
            Vec::new(),
        )],
    )];
    with_game(
        waypoints,
        scripts,
        |_, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            set_ai_base(ctx, computer, [0.0, 0.0]);
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            assert_eq!(build_list[0].template_name, b"AmericaPatriotBattery");
            assert!(build_list[0].priority_build);
            // The first flank call takes the Backdoor path; its 18.3-degree
            // structure-radius rotation is still mostly on the y axis.
            assert!(
                build_list[0].location[1] > 100.0 && build_list[0].location[0].abs() < 60.0,
                "the flank defense used Backdoor: {:?}",
                build_list[0].location
            );
        },
    );
}

#[test]
fn structure_front_adds_the_head_priority_entry() {
    let waypoints = vec![waypoint(b"Center1", b"Center1", 150.0, 0.0)];
    let scripts = vec![script(
        b"BuildStructure",
        vec![action(
            action::SKIRMISH_BUILD_STRUCTURE_FRONT,
            vec![name_parameter(b"Defense")],
        )],
    )];
    with_game(
        waypoints,
        scripts,
        |_, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            set_ai_base(ctx, computer, [0.0, 0.0]);
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            assert_eq!(build_list[0].template_name, b"Defense");
            assert!(build_list[0].priority_build);
        },
    );
}

#[test]
fn structure_flank_alternates_flank_then_backdoor() {
    let waypoints = vec![
        waypoint(b"Flank1", b"Flank1", 200.0, 0.0),
        waypoint(b"Backdoor1", b"Backdoor1", 0.0, 200.0),
    ];
    let scripts = vec![script(
        b"BuildFlanks",
        vec![
            action(
                action::SKIRMISH_BUILD_STRUCTURE_FLANK,
                vec![name_parameter(b"Defense")],
            ),
            action(
                action::SKIRMISH_BUILD_STRUCTURE_FLANK,
                vec![name_parameter(b"Defense")],
            ),
        ],
    )];
    with_game(
        waypoints,
        scripts,
        |_, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            set_ai_base(ctx, computer, [0.0, 0.0]);
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 2);
            // The second action's entry is at the head. The counter starts
            // at zero, so the first call takes Backdoor and the second
            // takes Flank (`reference/ea-AISkirmishPlayer.cpp:604-711`).
            let flank = build_list[0].location;
            let backdoor = build_list[1].location;
            assert!(
                flank[0] > 100.0 && flank[1].abs() < 10.0,
                "the second flank used Flank: {flank:?}"
            );
            assert!(
                backdoor[1] > 100.0 && backdoor[0].abs() < 10.0,
                "the first flank used Backdoor: {backdoor:?}"
            );
            let ai = ctx.players.players[computer].ai.as_ref().unwrap();
            // Both calls advanced the flank counter (a blocked site still
            // advances it) and neither touched the front counter.
            assert!(ai.cur_flank_base_defense > 0);
            assert_eq!(ai.cur_front_base_defense, 0);
        },
    );
}

#[test]
fn supply_center_adds_a_priority_entry_by_the_warehouse() {
    let scripts = vec![script(
        b"BuildSupply",
        vec![action(
            action::AI_PLAYER_BUILD_SUPPLY_CENTER,
            vec![
                name_parameter(b"Computer"),
                name_parameter(b"CashGenerator"),
                int_parameter(300),
            ],
        )],
    )];
    with_game(
        Vec::new(),
        scripts,
        |list, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            set_ai_base(ctx, computer, [100.0, 100.0]);
            let team = ctx.players.players[computer].default_team;
            let warehouse = spawn(list, ctx, b"Warehouse", team, [200.0, 100.0, 0.0]);
            partition::update(list, ctx).unwrap();
            assert!(list.find(list.objects[warehouse].id).is_some());
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            assert_eq!(build_list[0].template_name, b"CashGenerator");
            assert!(build_list[0].priority_build);
            assert_eq!(build_list[0].num_rebuilds, 1);
        },
    );
}

#[test]
fn nearest_team_reaches_the_wiggle_for_an_illegal_team_position() {
    let scripts = vec![script(
        b"BuildNearestTeam",
        vec![action(
            action::AI_PLAYER_BUILD_TYPE_NEAREST_TEAM,
            vec![
                name_parameter(b"Computer"),
                name_parameter(b"Defense"),
                name_parameter(b"BuildTeam"),
            ],
        )],
    )];
    with_game(
        Vec::new(),
        scripts,
        |list, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            set_ai_base(ctx, computer, [0.0, 0.0]);
            let human = ctx
                .players
                .players
                .iter()
                .position(|p| p.player_type == PlayerType::Human)
                .unwrap();
            let human_team = ctx.players.players[human].default_team;
            spawn(list, ctx, b"Blocker", human_team, [100.0, 100.0, 0.0]);
            let team = team_instance(ctx, b"BuildTeam");
            // The newest member is the team's estimated position and is
            // initially illegal, so only the wiggle search can add a site.
            spawn(list, ctx, b"Scout", Some(team), [100.0, 100.0, 0.0]);
            partition::update(list, ctx).unwrap();
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            assert_eq!(build_list[0].template_name, b"Defense");
            assert!(build_list[0].priority_build);
            assert_ne!(build_list[0].location, [100.0, 100.0, 0.0]);
        },
    );
}

#[test]
fn sell_everything_marks_the_named_players_faction_structures() {
    let scripts = vec![script(
        b"SellAll",
        vec![action(
            action::PLAYER_SELL_EVERYTHING,
            vec![name_parameter(b"Computer")],
        )],
    )];
    with_game(
        Vec::new(),
        scripts,
        |list, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            let team = ctx.players.players[computer].default_team;
            spawn(list, ctx, b"Factory", team, [100.0, 100.0, 0.0]);
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            let team = ctx.players.players[computer].default_team.unwrap();
            let factory = ctx.teams.teams[team]
                .members
                .iter()
                .copied()
                .find(|&object| {
                    list.objects[object].template == ctx.things.find_index(b"Factory").unwrap()
                })
                .expect("the spawned factory");
            assert_eq!(list.objects[factory].construction_percent, 99.9);
            assert!(
                list.objects[factory].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE)
                    == OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE
            );
            assert_eq!(list.sell_list.len(), 1);
        },
    );
}

#[test]
fn fire_special_power_fires_a_ready_module_at_the_enemy() {
    let scripts = vec![script(
        b"FirePower",
        vec![action(
            action::SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST,
            vec![name_parameter(b"Computer"), name_parameter(b"TestPower")],
        )],
    )];
    with_game(
        Vec::new(),
        scripts,
        |list, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            let human = ctx
                .players
                .players
                .iter()
                .position(|p| p.player_type == PlayerType::Human)
                .unwrap();
            ctx.players.players[computer].current_enemy = Some(human);
            let team = ctx.players.players[computer].default_team;
            spawn(list, ctx, b"TestLauncher", team, [20.0, 20.0, 0.0]);
            let enemy_team = ctx.players.players[human].default_team;
            spawn(list, ctx, b"EnemyStructure", enemy_team, [100.0, 0.0, 0.0]);
        },
        |list, ctx, _| {
            update_objects(list, ctx).unwrap();
            let marker = ctx.things.find_index(b"TargetMarker").unwrap();
            assert!(
                (0..list.objects.len()).any(|object| {
                    list.is_live(object) && list.objects[object].template == marker
                }),
                "the ready special power did not create its OCL object"
            );
        },
    );
}

#[test]
fn missing_named_players_teams_and_powers_are_no_ops() {
    let scripts = vec![script(
        b"MissingNames",
        vec![
            action(
                action::AI_PLAYER_BUILD_SUPPLY_CENTER,
                vec![
                    name_parameter(b"Nobody"),
                    name_parameter(b"CashGenerator"),
                    int_parameter(300),
                ],
            ),
            action(
                action::AI_PLAYER_BUILD_TYPE_NEAREST_TEAM,
                vec![
                    name_parameter(b"Computer"),
                    name_parameter(b"Defense"),
                    name_parameter(b"NoSuchTeam"),
                ],
            ),
            action(
                action::PLAYER_SELL_EVERYTHING,
                vec![name_parameter(b"Nobody")],
            ),
            action(
                action::SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST,
                vec![name_parameter(b"Computer"), name_parameter(b"NoPower")],
            ),
            action(
                action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL,
                vec![
                    name_parameter(b"Computer"),
                    name_parameter(b"BuildTeam"),
                    name_parameter(b"NoButton"),
                ],
            ),
            action(
                action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_PARTIAL,
                vec![
                    name_parameter(b"Computer"),
                    name_parameter(b"BuildTeam"),
                    name_parameter(b"NoButton"),
                ],
            ),
        ],
    )];
    with_game(
        Vec::new(),
        scripts,
        |_, ctx, computer| {
            ctx.players.players[computer].can_build_base = false;
            ctx.players.players[computer].build_list.clear();
        },
        |list, ctx, computer| {
            update_objects(list, ctx).unwrap();
            assert!(ctx.players.players[computer].build_list.is_empty());
            assert!(list.sell_list.is_empty());
            assert!(
                (0..list.objects.len()).all(|object| !list.is_live(object)),
                "no action may allocate an object for a missing name"
            );
        },
    );
}
