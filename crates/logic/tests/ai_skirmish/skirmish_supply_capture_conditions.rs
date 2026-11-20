// `SKIRMISH_SUPPLIES_VALUE_WITHIN_DISTANCE` and
// `SKIRMISH_PLAYER_HAS_COMPARISON_CAPTURED_UNITS`: EA
// `evaluateSkirmishSuppliesWithinDistancePerimeter` and
// `evaluateSkirmishPlayerHasComparisonCapturedUnits`. These tests use real
// INI, the script engine, polygon triggers and the object lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `Parameter::ComparisonType`, as the script's integer parameter stores it.
const LESS_THAN: i32 = 0;
const EQUAL: i32 = 2;
const GREATER: i32 = 4;
const NOT_EQUAL: i32 = 5;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object WarehouseThree
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 3
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object WarehouseTwo
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 2
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PlainStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SupplyCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object CapturedUnit
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A game with a neutral player, `Player_1` and `Enemy_1`, the named teams
/// created before `setup`. The scripts run through the real per-frame engine
/// once `run` is entered.
fn with_game<S, R>(
    scripts: Vec<Script>,
    triggers: &[PolygonTrigger],
    team_names: &[(&str, &str)],
    setup: S,
    run: R,
) where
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
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human, enemies) in [
        ("Player_1", true, "Enemy_1"),
        ("Enemy_1", false, "Player_1"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(b"playerEnemies", DictValue::AsciiString(enemies.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    for &(name, owner) in team_names {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(owner.as_bytes().to_vec()),
        );
        sides.teams.push(dict);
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
    for &(name, _) in team_names {
        teams.create_team(name.as_bytes(), &mut keys).unwrap();
    }

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, triggers, false);
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    {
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
        setup(&mut list, &mut ctx, 1);
    }

    list.scripts = Some(oxide_hour_logic::script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts), None],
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
    run(&mut list, &mut ctx, 1);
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

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn real_parameter(real: f32) -> Parameter {
    Parameter {
        real,
        ..parameter()
    }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
    }
}

fn script(name: &[u8], condition_type: i32, parameters: Vec<Parameter>) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type,
            parameters,
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(name), int_parameter(1)],
        }],
        false_actions: Vec::new(),
    }
}

fn supplies_script(
    name: &[u8],
    player: &[u8],
    distance: f32,
    trigger: &[u8],
    value: f32,
) -> Script {
    script(
        name,
        condition::SKIRMISH_SUPPLIES_VALUE_WITHIN_DISTANCE,
        vec![
            name_parameter(player),
            real_parameter(distance),
            name_parameter(trigger),
            real_parameter(value),
        ],
    )
}

fn captured_script(name: &[u8], player: &[u8], comparison: i32, count: i32) -> Script {
    script(
        name,
        condition::SKIRMISH_PLAYER_HAS_COMPARISON_CAPTURED_UNITS,
        vec![
            name_parameter(player),
            int_parameter(comparison),
            int_parameter(count),
        ],
    )
}

fn flag(list: &ObjectList, name: &[u8]) -> Option<bool> {
    list.scripts.as_ref().expect("the script engine").flag(name)
}

fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
    assert_eq!(ctx.frame, frame);
}

fn team_instance(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].instances[0]
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).expect("an object");
    set_position(list, ctx, object, pos).expect("a position");
    object
}

/// `SupplyWarehouseDockUpdate::getBoxesStored`.
fn boxes_stored(list: &ObjectList, object: usize) -> Option<i32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Dock(dock) if dock.is_warehouse => Some(dock.boxes_stored),
            _ => None,
        })
}

/// The area every supplies test scans: the 40 by 40 square at the origin,
/// centered at (20, 20) with radius sqrt(20^2 + 20^2).
fn supply_area() -> PolygonTrigger {
    PolygonTrigger {
        trigger_name: b"SupplyArea".to_vec(),
        points: vec![[0, 0, 0], [40, 0, 0], [40, 40, 0], [0, 40, 0]],
        ..PolygonTrigger::default()
    }
}

#[test]
fn supplies_value_counts_three_boxes_strictly_above_the_value() {
    with_game(
        vec![
            supplies_script(b"Above250", b"Player_1", 0.0, b"SupplyArea", 250.0),
            supplies_script(b"Above300", b"Player_1", 0.0, b"SupplyArea", 300.0),
        ],
        &[supply_area()],
        &[("PlayerTeam", "Player_1")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlayerTeam");
            let warehouse = spawn(list, ctx, team, b"WarehouseThree", [20.0, 20.0, 0.0]);
            assert_eq!(boxes_stored(list, warehouse), Some(3));
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            // 3 boxes at 100 each is 300: above 250, not above 300.
            assert_eq!(flag(list, b"Above250"), Some(true));
            assert_eq!(flag(list, b"Above300"), None);
        },
    );
}

#[test]
fn supplies_value_counts_two_boxes() {
    with_game(
        vec![
            supplies_script(b"Above150", b"Player_1", 0.0, b"SupplyArea", 150.0),
            supplies_script(b"Above250", b"Player_1", 0.0, b"SupplyArea", 250.0),
        ],
        &[supply_area()],
        &[("PlayerTeam", "Player_1")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlayerTeam");
            let warehouse = spawn(list, ctx, team, b"WarehouseTwo", [20.0, 20.0, 0.0]);
            assert_eq!(boxes_stored(list, warehouse), Some(2));
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            // 2 boxes at 100 each is 200: above 150, not above 250.
            assert_eq!(flag(list, b"Above150"), Some(true));
            assert_eq!(flag(list, b"Above250"), None);
        },
    );
}

#[test]
fn supplies_value_counts_neutral_warehouses() {
    with_game(
        vec![
            supplies_script(b"Above250", b"Player_1", 0.0, b"SupplyArea", 250.0),
            supplies_script(b"Above300", b"Player_1", 0.0, b"SupplyArea", 300.0),
        ],
        &[supply_area()],
        &[("PlayerTeam", "Player_1"), ("NeutralTeam", "")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"NeutralTeam");
            spawn(list, ctx, team, b"WarehouseThree", [20.0, 20.0, 0.0]);
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            // `ALLOW_NEUTRAL` passes the neutral side's three boxes.
            assert_eq!(flag(list, b"Above250"), Some(true));
            assert_eq!(flag(list, b"Above300"), None);
        },
    );
}

#[test]
fn supplies_value_adds_the_distance_to_the_trigger_radius() {
    with_game(
        vec![
            supplies_script(b"RadiusOnly", b"Player_1", 0.0, b"SupplyArea", 0.0),
            supplies_script(b"WithDistance", b"Player_1", 10.0, b"SupplyArea", 0.0),
        ],
        &[supply_area()],
        &[("PlayerTeam", "Player_1")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlayerTeam");
            // 35 from the center, beyond the radius alone and within it
            // plus ten.
            spawn(list, ctx, team, b"WarehouseThree", [55.0, 20.0, 0.0]);
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"RadiusOnly"), None);
            assert_eq!(flag(list, b"WithDistance"), Some(true));
        },
    );
}

#[test]
fn supplies_value_ignores_outside_enemy_and_non_warehouse_structures() {
    with_game(
        vec![supplies_script(
            b"AnyValue",
            b"Player_1",
            0.0,
            b"SupplyArea",
            0.0,
        )],
        &[supply_area()],
        &[("PlayerTeam", "Player_1"), ("EnemyTeam", "Enemy_1")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlayerTeam");
            let enemy = team_instance(ctx, b"EnemyTeam");
            // Inside the map but outside the trigger's radius.
            spawn(list, ctx, team, b"WarehouseThree", [60.0, 60.0, 0.0]);
            // Inside the radius and on the map, but on the enemy side.
            spawn(list, ctx, enemy, b"WarehouseThree", [20.0, 20.0, 0.0]);
            // A structure with no warehouse module at all.
            spawn(list, ctx, team, b"PlainStructure", [20.0, 20.0, 0.0]);
            // A supply center's dock is not a `SupplyWarehouseDockUpdate`;
            // its `Dock` state has no boxes, but give it three anyway so
            // a scan of every `Dock` would wrongly find 300.
            let center = spawn(list, ctx, team, b"SupplyCenter", [20.0, 20.0, 0.0]);
            let dock = list.objects[center]
                .modules
                .iter_mut()
                .find_map(|module| match &mut module.state {
                    ModuleState::Dock(dock) if !dock.is_warehouse => Some(dock),
                    _ => None,
                })
                .expect("the supply center's dock");
            dock.boxes_stored = 3;
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"AnyValue"), None);
        },
    );
}

#[test]
fn supplies_value_is_false_without_the_player_or_trigger() {
    with_game(
        vec![
            supplies_script(b"MissingPlayer", b"NoSuchPlayer", 0.0, b"SupplyArea", 0.0),
            supplies_script(b"MissingTrigger", b"Player_1", 0.0, b"NoSuchArea", 0.0),
            supplies_script(b"Present", b"Player_1", 0.0, b"SupplyArea", 250.0),
        ],
        &[supply_area()],
        &[("PlayerTeam", "Player_1")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlayerTeam");
            spawn(list, ctx, team, b"WarehouseThree", [20.0, 20.0, 0.0]);
        },
        |list, ctx, _| {
            // The early returns are false, not `Unsupported` errors.
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"MissingPlayer"), None);
            assert_eq!(flag(list, b"MissingTrigger"), None);
            assert_eq!(flag(list, b"Present"), Some(true));
        },
    );
}

#[test]
fn captured_units_compare_against_the_comparison() {
    with_game(
        vec![
            captured_script(b"GreaterThanOne", b"Player_1", GREATER, 1),
            captured_script(b"EqualTwo", b"Player_1", EQUAL, 2),
            captured_script(b"LessThanTwo", b"Player_1", LESS_THAN, 2),
            captured_script(b"NotEqualTwo", b"Player_1", NOT_EQUAL, 2),
            captured_script(b"MissingPlayer", b"NoSuchPlayer", GREATER, 0),
        ],
        &[],
        &[("PlayerTeam", "Player_1")],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlayerTeam");
            let first = spawn(list, ctx, team, b"CapturedUnit", [10.0, 10.0, 0.0]);
            let second = spawn(list, ctx, team, b"CapturedUnit", [20.0, 20.0, 0.0]);
            spawn(list, ctx, team, b"CapturedUnit", [30.0, 30.0, 0.0]);
            list.objects[first].captured = true;
            list.objects[second].captured = true;
        },
        |list, ctx, _| {
            // A missing player is false, not an `Unsupported` error.
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"GreaterThanOne"), Some(true));
            assert_eq!(flag(list, b"EqualTwo"), Some(true));
            assert_eq!(flag(list, b"LessThanTwo"), None);
            assert_eq!(flag(list, b"NotEqualTwo"), None);
            assert_eq!(flag(list, b"MissingPlayer"), None);
        },
    );
}
