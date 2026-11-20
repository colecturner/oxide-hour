// `AIPlayer::queueSupplyTruck`'s recount of a full supply center's gatherers.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersEasy = 1
    ResourceGatherersNormal = 3
    ResourceGatherersHard = 5
  End
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
End
Object Center
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 4
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object HoleCenter
  KindOf = STRUCTURE IMMOBILE REBUILD_HOLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 4
  End
  Geometry = BOX
  GeometryMajorRadius = 20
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
Object EmptyWarehouse
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 0
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyWarehouse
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
Object Truck
  KindOf = HARVESTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 1
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Factory
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
CommandButton Command_Truck
  Command = UNIT_BUILD
  Object = Truck
End
CommandSet TruckSet
  1 = Command_Truck
End
";

fn build_entry(name: &[u8], location: [f32; 3]) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: true,
        num_rebuilds: 1,
        health: 50,
        ..BuildListInfo::default()
    }
}

/// A three-player game with one initially built supply center on the
/// computer's list and a factory to make trucks with.
fn with_game<F>(center: &[u8], extra: &[(&[u8], [f32; 3])], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    sides.sides[2].build_list = vec![build_entry(center, [100.0, 100.0, 0.0])];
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
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let team = players.players[computer]
        .default_team
        .expect("a computer team");
    let enemy_team = players.players[human].default_team.expect("a human team");

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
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
    let factory = data.things.find_index(b"Factory").unwrap();
    let factory = new_object(&mut list, &mut ctx, factory, Some(team), 0).unwrap();
    set_position(&mut list, &ctx, factory, [100.0, 300.0, 0.0]).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    list.objects[factory].command_set_override = b"TruckSet".to_vec();
    for &(name, position) in extra {
        let template = data.things.find_index(name).unwrap();
        let object = new_object(&mut list, &mut ctx, template, Some(enemy_team), 0).unwrap();
        set_position(&mut list, &ctx, object, position).unwrap();
    }
    f(&mut list, &mut ctx, computer);
}

fn entry_id(ctx: &NewObjectContext<'_>, player: usize, name: &[u8]) -> ObjectId {
    ctx.players.players[player]
        .build_list
        .iter()
        .find(|info| info.template_name == name)
        .expect("a build list entry")
        .object_id
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn preferred_dock(list: &ObjectList, object: usize) -> ObjectId {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    state.preferred_dock
}

fn set_preferred_dock(list: &mut ObjectList, object: usize, dock: ObjectId) {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    state.preferred_dock = dock;
}

fn is_docking(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    matches!(
        state.machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Dock(_))
    )
}

/// Make `count` harvesters of the computer, positioned apart, whose
/// preferred dock is `center`.
fn make_trucks(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    count: usize,
    center: ObjectId,
) -> Vec<usize> {
    let team = ctx.players.players[player]
        .default_team
        .expect("a computer team");
    let template = ctx.things.find_index(b"Truck").unwrap();
    let trucks: Vec<usize> = (0..count)
        .map(|i| {
            let truck = new_object(list, ctx, template, Some(team), 0).unwrap();
            set_position(list, ctx, truck, [60.0 + i as f32 * 15.0, 200.0, 0.0]).unwrap();
            truck
        })
        .collect();
    for &truck in &trucks {
        set_preferred_dock(list, truck, center);
    }
    trucks
}

/// A warehouse of `template`'s boxes: the positive source stores five,
/// worth `5 * 100` with this game's base value.
fn warehouse_cash(list: &ObjectList, ctx: &NewObjectContext<'_>, template: &[u8]) -> i32 {
    let plan = ctx.things.find_index(template).unwrap();
    let object = list
        .objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == plan)
        .expect("a warehouse");
    let boxes = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Dock(dock) if dock.is_warehouse => Some(dock.boxes_stored),
            _ => None,
        })
        .expect("a warehouse dock");
    boxes * ctx.base_value_per_supply_box
}

fn full_center(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize, name: &[u8]) -> usize {
    let id = entry_id(ctx, player, name);
    list.find(id).expect("the supply center")
}

fn set_entry_current(ctx: &mut NewObjectContext<'_>, player: usize, name: &[u8], current: i32) {
    let index = ctx.players.players[player]
        .build_list
        .iter()
        .position(|info| info.template_name == name)
        .expect("a build list entry");
    ctx.players.players[player].build_list[index].current_gatherers = current;
}

fn entry_desired(ctx: &NewObjectContext<'_>, player: usize, name: &[u8]) -> i32 {
    ctx.players.players[player]
        .build_list
        .iter()
        .find(|info| info.template_name == name)
        .expect("a build list entry")
        .desired_gatherers
}

fn entry_current(ctx: &NewObjectContext<'_>, player: usize, name: &[u8]) -> i32 {
    ctx.players.players[player]
        .build_list
        .iter()
        .find(|info| info.template_name == name)
        .expect("a build list entry")
        .current_gatherers
}

/// The AI's team timer would wait five seconds between counts; the test
/// asks for one count a frame.
fn count_next_frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, player: usize) {
    ctx.players.players[player].can_build_units = true;
    ctx.players.players[player].ai.as_mut().unwrap().team_delay = 0;
    update_objects(list, ctx).unwrap();
}

#[test]
fn recount_keeps_a_full_center_at_its_desired_count() {
    with_game(
        b"Center",
        &[(b"Warehouse", [100.0, 130.0, 0.0])],
        |list, ctx, computer| {
            let center = full_center(list, ctx, computer, b"Center");
            let center_id = list.objects[center].id;
            // The side wants three gatherers plus the free one, and the
            // positive source's five boxes are worth more than nothing.
            assert_eq!(entry_desired(ctx, computer, b"Center"), 4);
            assert_eq!(warehouse_cash(list, ctx, b"Warehouse"), 500);
            set_entry_current(ctx, computer, b"Center", 4);
            let trucks = make_trucks(list, ctx, computer, 4, center_id);
            partition::update(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);

            assert_eq!(entry_current(ctx, computer, b"Center"), 4);
            for &truck in &trucks {
                assert!(is_docking(list, truck), "a truck is sent to the center");
                assert_eq!(preferred_dock(list, truck), center_id);
                let module = ai_module(list, truck);
                let ModuleState::Ai(state) = &list.objects[truck].modules[module].state else {
                    unreachable!("an AI module");
                };
                assert_eq!(state.last_command_source, CommandSource::Player);
            }
        },
    );
}

/// The recount's `checkForSupplyCenter` reads the AI's own difficulty, as
/// the build-time one does: an easy AI wants its side's easy count (MD_CHI02
/// at easy queued a GLA worker at 2690 for the normal count and diverged at
/// 2871).
#[test]
fn recount_wants_the_easy_count_of_an_easy_ai() {
    with_game(
        b"Center",
        &[(b"Warehouse", [100.0, 130.0, 0.0])],
        |list, ctx, computer| {
            let center = full_center(list, ctx, computer, b"Center");
            let center_id = list.objects[center].id;
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .difficulty = oxide_hour_logic::player::DIFFICULTY_EASY;
            set_entry_current(ctx, computer, b"Center", 4);
            make_trucks(list, ctx, computer, 4, center_id);
            partition::update(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_desired(ctx, computer, b"Center"), 2);
            assert_eq!(entry_current(ctx, computer, b"Center"), 4);
        },
    );
}

#[test]
fn recount_redocks_idle_harvester_and_queues_after_a_loss() {
    with_game(
        b"Center",
        &[(b"Warehouse", [100.0, 130.0, 0.0])],
        |list, ctx, computer| {
            let center = full_center(list, ctx, computer, b"Center");
            let center_id = list.objects[center].id;
            set_entry_current(ctx, computer, b"Center", 4);
            let trucks = make_trucks(list, ctx, computer, 4, center_id);
            ctx.players.players[computer].money = 1_000;
            partition::update(list, ctx).unwrap();

            // The full center's recount sends an idle truck to its dock.
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_current(ctx, computer, b"Center"), 4);
            assert!(is_docking(list, trucks[0]));
            assert_eq!(preferred_dock(list, trucks[0]), center_id);
            let module = ai_module(list, trucks[0]);
            let ModuleState::Ai(state) = &list.objects[trucks[0]].modules[module].state else {
                unreachable!("an AI module");
            };
            assert_eq!(state.last_command_source, CommandSource::Player);

            // A lost truck leaves the count one short on the next recount.
            destroy_object(list, ctx, trucks[0]).unwrap();
            process_destroy_list(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_current(ctx, computer, b"Center"), 3);

            // One short, the next update queues a replacement for a factory.
            count_next_frame(list, ctx, computer);
            let queue = &ctx.players.players[computer]
                .ai
                .as_ref()
                .unwrap()
                .team_build_queue;
            assert_eq!(queue.len(), 1);
            let order = &queue[0].work_orders[0];
            assert!(order.is_resource_gatherer);
            assert_ne!(order.factory, INVALID_ID);
            let factory = list.find(order.factory).expect("a bound factory");
            assert_eq!(
                list.objects[factory].template,
                ctx.things.find_index(b"Factory").unwrap()
            );
        },
    );
}

#[test]
fn no_source_zero_boxes_enemy_source_or_rebuild_hole_does_not_error() {
    // A source beyond the close distance (20 pathfind cells of 10 units,
    // plus the center's bounding radius).
    with_game(
        b"Center",
        &[(b"Warehouse", [100.0, 400.0, 0.0])],
        |list, ctx, computer| {
            let center = full_center(list, ctx, computer, b"Center");
            let center_id = list.objects[center].id;
            set_entry_current(ctx, computer, b"Center", 4);
            make_trucks(list, ctx, computer, 4, center_id);
            partition::update(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_current(ctx, computer, b"Center"), 4);
        },
    );

    // A nearby source with no boxes: 0 * 100 is not more than 0.
    with_game(
        b"Center",
        &[(b"EmptyWarehouse", [100.0, 130.0, 0.0])],
        |list, ctx, computer| {
            let center = full_center(list, ctx, computer, b"Center");
            let center_id = list.objects[center].id;
            set_entry_current(ctx, computer, b"Center", 4);
            make_trucks(list, ctx, computer, 4, center_id);
            partition::update(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_current(ctx, computer, b"Center"), 4);
        },
    );

    // A nearby source with 5 * 100 cash that belongs to an enemy.
    with_game(
        b"Center",
        &[(b"EnemyWarehouse", [100.0, 130.0, 0.0])],
        |list, ctx, computer| {
            let human = ctx
                .players
                .players
                .iter()
                .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
                .unwrap();
            ctx.players.players[computer]
                .relations
                .insert(human, Relationship::Enemies);
            let center = full_center(list, ctx, computer, b"Center");
            let center_id = list.objects[center].id;
            set_entry_current(ctx, computer, b"Center", 4);
            make_trucks(list, ctx, computer, 4, center_id);
            partition::update(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_current(ctx, computer, b"Center"), 4);
        },
    );

    // The center is a rebuild hole, skipped before any source is looked for.
    with_game(
        b"HoleCenter",
        &[(b"Warehouse", [100.0, 130.0, 0.0])],
        |list, ctx, computer| {
            let center = full_center(list, ctx, computer, b"HoleCenter");
            let center_id = list.objects[center].id;
            set_entry_current(ctx, computer, b"HoleCenter", 4);
            make_trucks(list, ctx, computer, 4, center_id);
            partition::update(list, ctx).unwrap();
            count_next_frame(list, ctx, computer);
            assert_eq!(entry_current(ctx, computer, b"HoleCenter"), 4);
        },
    );
}
