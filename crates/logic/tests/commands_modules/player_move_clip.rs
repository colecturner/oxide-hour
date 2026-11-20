// `AIUpdateInterface::setGoalPositionClipped` on a player's move command:
// a position from the player is kept half a partition cell inside the
// map's extent (`m_partitionCellSize * 0.5`), and an aircraft
// significantly above the terrain keeps at least its current locomotor's
// preferred height from the edge instead. Other sources keep the position
// as it is. The map is 41 by 41 samples, whose first boundary is 400 by
// 400 world units.
use iron_dunes_core::random::Random;
use iron_dunes_data::module::MODEL_CONDITION_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::{ai_attack_move_to_position, ai_move_to_position};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiState, AiStateId, CommandSource, DozerAction, DozerBuildTask, DozerPrimary, ModuleState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 20
  Acceleration = 100
  Braking = 100
  TurnRate = 180
  CloseEnoughDist = 5
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  PreferredHeight = 100
  Speed = 100
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Object Walker
  KindOf = VEHICLE
  VisionRange = 0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Plane
  KindOf = AIRCRAFT
  VisionRange = 0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ForbiddenWalker
  KindOf = VEHICLE
  VisionRange = 0
  Behavior = AIUpdateInterface ModuleTag_AI
    ForbidPlayerCommands = Yes
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Dozer
  KindOf = VEHICLE
  VisionRange = 0
  Behavior = DozerAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Worker
  KindOf = VEHICLE
  VisionRange = 0
  Behavior = WorkerAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

/// A flat 41x41 map whose active extent is 400x400, with a partition
/// cell of `partition_cell_size` world units.
fn with_map<F>(partition_cell_size: f32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    data.global_data.partition_cell_size = partition_cell_size;

    let flip_state_width = (41 + 7) / 8;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        flip_state_width,
        cell_cliff_state: vec![0u8; (41 * flip_state_width) as usize],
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
    f(&mut list, &mut ctx);
}

fn ai_state(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = pathfind::ai_module(list, object).expect("an AI update module");
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI update module"),
    }
}

/// The machine's goal after the order.
fn goal_position(list: &mut ObjectList, object: usize) -> [f32; 3] {
    ai_state(list, object)
        .machine
        .as_ref()
        .expect("a machine")
        .goal_position
}

fn is_move_to(list: &mut ObjectList, object: usize) -> bool {
    matches!(
        ai_state(list, object)
            .machine
            .as_ref()
            .expect("a machine")
            .state,
        AiStateId::MoveTo(_)
    )
}

/// The order is clipped to half a partition cell (5 world units with the
/// pathfinder's cell size) inside the extent, while a position inside it
/// is kept.
#[test]
fn a_player_move_is_clipped_inside_the_map() {
    with_map(10.0, |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI update module");

        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [-10.0, -20.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(is_move_to(list, unit), "the order did not enter AI_MOVE_TO");
        assert_eq!(goal_position(list, unit), [5.0, 5.0, 0.0]);

        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [120.0, 130.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(goal_position(list, unit), [120.0, 130.0, 0.0]);
    });
}

/// An aircraft above the terrain keeps its locomotor's preferred height
/// (100) from the edge; a unit on the ground keeps half the partition
/// cell (5).
#[test]
fn an_aircraft_keeps_its_preferred_height_from_the_edge() {
    with_map(10.0, |list, ctx| {
        let plane = ctx.things.find_index(b"Plane").expect("Plane");
        let aircraft = new_object(list, ctx, plane, None, 0).unwrap();
        set_position(list, ctx, aircraft, [200.0, 200.0, 50.0]).unwrap();
        let module = pathfind::ai_module(list, aircraft).expect("an AI update module");
        ai_move_to_position(
            list,
            ctx,
            aircraft,
            module,
            [500.0, 500.0, 50.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(goal_position(list, aircraft), [300.0, 300.0, 50.0]);

        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI update module");
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [500.0, 500.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(goal_position(list, unit), [395.0, 395.0, 0.0]);
    });
}

/// `isAllowedToRespondToAiCommands` refuses a player's command when the
/// module sets `ForbidPlayerCommands` (the Spectre gunship's AI), before
/// any dispatch; an AI command is still taken.
#[test]
fn a_forbidden_player_move_is_ignored_but_an_ai_move_is_not() {
    with_map(10.0, |list, ctx| {
        let forbidden = ctx
            .things
            .find_index(b"ForbiddenWalker")
            .expect("ForbiddenWalker");
        let unit = new_object(list, ctx, forbidden, None, 0).unwrap();
        set_position(list, ctx, unit, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI update module");
        let before = goal_position(list, unit);

        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [120.0, 130.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(
            !is_move_to(list, unit),
            "a forbidden player command entered AI_MOVE_TO"
        );
        assert_eq!(goal_position(list, unit), before);

        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [120.0, 130.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert!(
            is_move_to(list, unit),
            "an AI command was refused by the player's gate"
        );
        assert_eq!(goal_position(list, unit), [120.0, 130.0, 0.0]);
    });
}

/// `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand`: a
/// command from the player cancels the task the dozer machine is running
/// and clears `ACTIVELY_CONSTRUCTING`; a command from the AI leaves the
/// task for the dozer to resume.
#[test]
fn a_player_move_cancels_a_dozers_task() {
    with_map(10.0, |list, ctx| {
        let building = 1u128
            << MODEL_CONDITION_NAMES
                .iter()
                .position(|&name| name == "ACTIVELY_CONSTRUCTING")
                .expect("ACTIVELY_CONSTRUCTING");
        let task = |order_frame| DozerBuildTask {
            target: INVALID_ID,
            order_frame,
            dock_start: [200.0, 200.0, 0.0],
            dock_action: [210.0, 200.0, 0.0],
            dock_end: [220.0, 200.0, 0.0],
        };

        let dozer_thing = ctx.things.find_index(b"Dozer").expect("Dozer");
        let dozer = new_object(list, ctx, dozer_thing, None, 0).unwrap();
        set_position(list, ctx, dozer, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, dozer).expect("an AI update module");
        {
            let d = ai_state(list, dozer).dozer.as_mut().unwrap();
            d.build_task = Some(task(1));
            d.repair_task = Some(task(2));
            d.primary = DozerPrimary::Build(DozerAction::BuildAtDock);
        }
        list.objects[dozer].module_conditions |= building;
        ai_move_to_position(
            list,
            ctx,
            dozer,
            module,
            [120.0, 130.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(is_move_to(list, dozer), "the dozer did not move");
        assert_eq!(
            ai_state(list, dozer).dozer.as_ref().unwrap().primary,
            DozerPrimary::Idle
        );
        assert!(ai_state(list, dozer)
            .dozer
            .as_ref()
            .unwrap()
            .build_task
            .is_none());
        assert!(
            ai_state(list, dozer)
                .dozer
                .as_ref()
                .unwrap()
                .repair_task
                .is_some(),
            "the pending repair task was cancelled with the build"
        );
        assert_eq!(list.objects[dozer].module_conditions & building, 0);

        let worker_thing = ctx.things.find_index(b"Worker").expect("Worker");
        let worker = new_object(list, ctx, worker_thing, None, 0).unwrap();
        set_position(list, ctx, worker, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, worker).expect("an AI update module");
        {
            let d = ai_state(list, worker).dozer.as_mut().unwrap();
            d.repair_task = Some(task(1));
            d.primary = DozerPrimary::Repair(DozerAction::RepairAtDock);
        }
        list.objects[worker].module_conditions |= building;
        ai_move_to_position(
            list,
            ctx,
            worker,
            module,
            [120.0, 130.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(is_move_to(list, worker), "the worker did not move");
        assert_eq!(
            ai_state(list, worker).dozer.as_ref().unwrap().primary,
            DozerPrimary::Idle
        );
        assert!(ai_state(list, worker)
            .dozer
            .as_ref()
            .unwrap()
            .repair_task
            .is_none());
        assert_eq!(list.objects[worker].module_conditions & building, 0);

        let ai_dozer_thing = ctx.things.find_index(b"Dozer").expect("Dozer");
        let ai_dozer = new_object(list, ctx, ai_dozer_thing, None, 0).unwrap();
        set_position(list, ctx, ai_dozer, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, ai_dozer).expect("an AI update module");
        {
            let d = ai_state(list, ai_dozer).dozer.as_mut().unwrap();
            d.build_task = Some(task(1));
            d.primary = DozerPrimary::Build(DozerAction::BuildAtDock);
        }
        ai_move_to_position(
            list,
            ctx,
            ai_dozer,
            module,
            [120.0, 130.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert!(is_move_to(list, ai_dozer), "the dozer did not move");
        assert!(ai_state(list, ai_dozer)
            .dozer
            .as_ref()
            .unwrap()
            .build_task
            .is_some());
        assert_eq!(
            ai_state(list, ai_dozer).dozer.as_ref().unwrap().primary,
            DozerPrimary::Build(DozerAction::BuildAtDock)
        );
    });
}
/// partition cell of 40 world units gives 20), not a fixed cell size.
#[test]
fn the_fudge_is_half_the_partition_cell() {
    with_map(40.0, |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI update module");
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [500.0, 500.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(goal_position(list, unit), [380.0, 380.0, 0.0]);
    });
}

/// `privateAttackMoveToPosition` sets its goal through
/// `setGoalPositionClipped` too, so a player's attack move off the map
/// starts from inside it, as a move does; an AI attack move is not clipped.
/// Crafted r4-bitterwinter-long-1v1: an attack move to y = -31.9 adjusted its
/// units' goals from the map's first pathfind row in the port and from the
/// clipped point in retail (15151).
#[test]
fn a_player_attack_move_is_clipped_inside_the_map() {
    with_map(10.0, |list, ctx| {
        let walker = ctx.things.find_index(b"Walker").expect("Walker");
        let unit = new_object(list, ctx, walker, None, 0).unwrap();
        set_position(list, ctx, unit, [200.0, 200.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, unit).expect("an AI update module");

        ai_attack_move_to_position(
            list,
            ctx,
            unit,
            module,
            [-10.0, -20.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(goal_position(list, unit), [5.0, 5.0, 0.0]);

        ai_attack_move_to_position(
            list,
            ctx,
            unit,
            module,
            [-10.0, -20.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert_eq!(goal_position(list, unit), [-10.0, -20.0, 0.0]);
    });
}
