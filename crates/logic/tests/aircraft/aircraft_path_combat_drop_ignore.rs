// A Chinook's `getBuildingToNotPathAround` keeps its combat-drop target out
// of the aircraft path: the drop flies straight over the building it is
// dropping onto, rather than jogging around it. Every other AI, including
// an ordinary `AIUpdateInterface` aircraft, still jogs around structures
// marked `AIRCRAFT_PATH_AROUND`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button_at_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiMachine, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind::path::Path;
use oxide_hour_logic::pathfind::search::aircraft_path;
use oxide_hour_logic::pathfind::{add_object_to_pathfind_map, CellType, PATHFIND_CELL_SIZE_F};
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 90
  Acceleration = 300
  Braking = 300
  Lift = 1800
  SpeedLimitZ = 60
End
Object DropLifter
  KindOf = VEHICLE AIRCRAFT
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object WingedDropLifter
  KindOf = VEHICLE AIRCRAFT
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Locomotor = SET_NORMAL PlaneWings
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object OrdinaryAircraft
  KindOf = AIRCRAFT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object TallBuilding
  KindOf = STRUCTURE IMMOBILE AIRCRAFT_PATH_AROUND
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 20.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 40.0
End
CommandButton Command_CombatDrop
  Command = COMBATDROP
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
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
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    oxide_hour_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn machine(list: &mut ObjectList, object: usize) -> &mut AiMachine {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_mut().expect("a state machine")
}

fn order_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: usize,
) {
    let button = ctx
        .commands
        .find_button(b"Command_CombatDrop")
        .expect("a combat drop button");
    do_command_button_at_object(list, ctx, object, button, target, CommandSource::Ai).unwrap();
}

/// The pathfinder cell holding the middle of a point.
fn cell_at(pos: [f32; 3]) -> [i32; 2] {
    [
        (pos[0] / PATHFIND_CELL_SIZE_F) as i32,
        (pos[1] / PATHFIND_CELL_SIZE_F) as i32,
    ]
}

fn assert_runs_through_building(list: &ObjectList, path: &Path, building: usize) {
    let at = list.objects[building].position;
    let [x, y] = cell_at(at);
    let cell = list.pathfinder.cell(x, y).expect("the building's cell");
    assert_eq!(cell.kind, CellType::Obstacle);
    assert_eq!(
        cell.info.expect("an obstacle info").obstacle,
        list.objects[building].id
    );
    let first = path.first().expect("a first node");
    let next = path.nodes[first].next.expect("a next node");
    let to = path.nodes[next].position;
    // The straight segment from the aircraft ends at the target, inside the
    // footprint cell its obstacle id marks: the target was not moved off it
    // and no jog was added around it.
    assert_eq!(to, at, "the drop path ends at the target");
    assert_eq!(cell_at(to), [x, y]);
}

#[test]
fn a_chinook_moving_to_a_combat_drop_paths_straight_over_the_target() {
    with_game(|list, ctx| {
        let chinook = spawn(list, ctx, b"DropLifter", [100.0, 200.0, 0.0]);
        let building = spawn(list, ctx, b"TallBuilding", [300.0, 200.0, 0.0]);
        add_object_to_pathfind_map(list, ctx, building);
        update_objects(list, ctx).unwrap();
        order_combat_drop(list, ctx, chinook, building);

        assert!(matches!(
            machine(list, chinook).state,
            AiStateId::ChinookMoveToBuilding(_)
        ));
        let building_id = list.objects[building].id;
        assert_eq!(machine(list, chinook).goal_object, building_id);

        let path =
            aircraft_path(list, ctx, chinook, false, list.objects[building].position).unwrap();
        assert_eq!(
            path.nodes.len(),
            2,
            "the ignored target adds no jog: {:?}",
            path.nodes
        );
        assert_runs_through_building(list, &path, building);
    });
}

#[test]
fn a_chinook_combat_drop_paths_straight_over_the_target() {
    with_game(|list, ctx| {
        let chinook = spawn(list, ctx, b"DropLifter", [100.0, 200.0, 0.0]);
        let building = spawn(list, ctx, b"TallBuilding", [300.0, 200.0, 0.0]);
        add_object_to_pathfind_map(list, ctx, building);
        update_objects(list, ctx).unwrap();
        order_combat_drop(list, ctx, chinook, building);

        // `ChinookCombatDropState::onEnter` is not what selects the ignored
        // building; the state machine's state and goal object are.
        machine(list, chinook).state = AiStateId::ChinookCombatDrop(Vec::new());
        let building_id = list.objects[building].id;
        assert_eq!(machine(list, chinook).goal_object, building_id);

        let path =
            aircraft_path(list, ctx, chinook, false, list.objects[building].position).unwrap();
        assert_eq!(path.nodes.len(), 2);
        assert_runs_through_building(list, &path, building);
    });
}

#[test]
fn an_ordinary_aircraft_still_jogs_around_the_building() {
    with_game(|list, ctx| {
        let aircraft = spawn(list, ctx, b"OrdinaryAircraft", [100.0, 200.0, 0.0]);
        let building = spawn(list, ctx, b"TallBuilding", [300.0, 200.0, 0.0]);
        add_object_to_pathfind_map(list, ctx, building);
        update_objects(list, ctx).unwrap();

        // The base `AIUpdateInterface::getBuildingToNotPathAround` ignores
        // no building, even with a goal object set.
        machine(list, aircraft).goal_object = list.objects[building].id;

        let path =
            aircraft_path(list, ctx, aircraft, false, list.objects[building].position).unwrap();
        assert!(
            path.nodes.len() > 2,
            "an ordinary aircraft jogs around the target: {:?}",
            path.nodes
        );
        assert!(
            path.nodes
                .iter()
                .any(|node| (node.position[1] - 200.0).abs() > 1.0),
            "the jog leaves the straight line: {:?}",
            path.nodes
        );
    });
}

#[test]
fn a_chinook_that_is_not_dropping_still_jogs_around_the_building() {
    with_game(|list, ctx| {
        let chinook = spawn(list, ctx, b"DropLifter", [100.0, 200.0, 0.0]);
        let building = spawn(list, ctx, b"TallBuilding", [300.0, 200.0, 0.0]);
        add_object_to_pathfind_map(list, ctx, building);
        update_objects(list, ctx).unwrap();

        // A Chinook's override ignores a building only in its two combat
        // drop states, not merely because the machine's goal is set.
        machine(list, chinook).goal_object = list.objects[building].id;

        let path =
            aircraft_path(list, ctx, chinook, false, list.objects[building].position).unwrap();
        assert!(path.nodes.len() > 2, "{:?}", path.nodes);
    });
}

#[test]
fn a_winged_aircrafts_destination_still_moves_off_the_building_it_ignores() {
    with_game(|list, ctx| {
        let chinook = spawn(list, ctx, b"WingedDropLifter", [100.0, 200.0, 0.0]);
        let building = spawn(list, ctx, b"TallBuilding", [300.0, 200.0, 0.0]);
        add_object_to_pathfind_map(list, ctx, building);
        update_objects(list, ctx).unwrap();
        order_combat_drop(list, ctx, chinook, building);

        // `circleClipsTallBuilding` takes `ignoreBuilding` but never reads
        // it in the original (`reference/ea-AIPathfind.cpp:9546-9563`), so
        // its destination still moves off the drop target.
        let target = list.objects[building].position;
        let path = aircraft_path(list, ctx, chinook, true, target).unwrap();
        assert_ne!(
            path.nodes[path.last().expect("a last node")].position,
            target,
            "the original's circle clip does not honor the ignored building"
        );
    });
}
