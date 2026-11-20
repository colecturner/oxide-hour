// `WorkerAIUpdate::aiDoCommand`'s (and the identical `DozerAIUpdate`'s)
// default branch for a player's path command: clear
// `ACTIVELY_CONSTRUCTING`, cancel the current dozer task, issue the base
// command and reset the dozer machine. The source is
// reference/ea-WorkerAIUpdate.cpp:963-1044 (`aiDoCommand`), :699-739
// (`cancelTask` -> `internalCancelTask`, which clears the task, stops the
// AI -- a worker moves to where it stands, a dozer idles -- and resets the
// machine), :464-478 (`exitingSupplyTruckState`) and :1160-1300
// (`WorkerStateMachine`'s AS_DOZER/AS_SUPPLY_TRUCK transition), plus
// reference/ea-DozerAIUpdate.cpp:2343-2424, whose default arm is the same
// while its distinct `AICMD_MOVE_AWAY_FROM_UNIT` arm is deliberately not
// copied. The Rust stop being replaced is the `Unsupported` for a player's
// command to a worker in `crates/logic/src/ai/moving.rs`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::MODEL_CONDITION_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_follow_path;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::dispatch::economy::{handle, MSG_DOZER_CONSTRUCT};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiState, AiStateId, CommandSource, DozerAction, DozerBuildTask, DozerIdle, DozerPrimary,
    ModuleState, SupplyTruckState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
Weapon WorkerMineDisarming
  AttackRange = 5.0
  PrimaryDamage = 1.0
  DamageType = DISARM
  DeathType = NORMAL
  AntiMine = Yes
  AntiGround = No
End
Object AmericaPowerPlant
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 10
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object AmericaVehicleDozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
    BoredRange = 0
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
Object GLAWorker
  KindOf = DOZER
  CommandSet = WorkerSet
  WeaponSet
    Conditions = None
    Weapon = PRIMARY WorkerMineDisarming
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WorkerAIUpdate ModuleTag_AI
    MaxBoxes = 1
    RepairHealthPercentPerSecond = 10
    BoredTime = 100000
    BoredRange = 0
    SupplyCenterActionDelay = 1
    SupplyWarehouseActionDelay = 1
    SupplyWarehouseScanDistance = 300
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
Object AmericaTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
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
CommandButton Command_ConstructPowerPlant
  Command = DOZER_CONSTRUCT
  Object = AmericaPowerPlant
End
CommandSet WorkerSet
  1 = Command_ConstructPowerPlant
End
";

/// A three-player game; the closure is handed player 1's (human) team on
/// level ground so the partition has cells to search.
fn with_game<F>(f: F)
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

fn dozer_state(list: &ObjectList, object: usize) -> &DozerIdle {
    ai_state(list, object)
        .dozer
        .as_ref()
        .expect("a dozer's primary machine")
}

/// `OBJECT_STATUS_IS_ATTACKING`.
const OBJECT_STATUS_IS_ATTACKING: u128 = 1 << 23;

fn set_number_boxes(list: &mut ObjectList, object: usize, boxes: i32) {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.number_boxes = boxes;
}

fn actively_constructing() -> u128 {
    let index = MODEL_CONDITION_NAMES
        .iter()
        .position(|&name| name == "ACTIVELY_CONSTRUCTING")
        .expect("a model condition");
    1 << index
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

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).expect("a frame");
}

/// `WorkerAIUpdate::newTask(DOZER_TASK_BUILD)`'s task record on a worker
/// with its primary machine running it, as `privateRepair`/`construct`
/// leave it once the idle state's transition has chosen it.
fn set_active_build_task(list: &mut ObjectList, worker: usize, target: usize, frame: u32) {
    let module = ai_module(list, worker);
    let target_id = list.objects[target].id;
    let worker_id = list.objects[worker].id;
    let at = list.objects[target].position;
    list.objects[target].builder = worker_id;
    let ModuleState::Ai(state) = &mut list.objects[worker].modules[module].state else {
        unreachable!("an AI module")
    };
    let dozer = state.dozer.as_mut().expect("a dozer's primary machine");
    dozer.build_task = Some(DozerBuildTask {
        target: target_id,
        order_frame: frame,
        dock_start: at,
        dock_action: at,
        dock_end: at,
    });
    dozer.primary = DozerPrimary::Build(DozerAction::PickActionPos);
}

fn set_pending_repair_task(list: &mut ObjectList, worker: usize, target: usize, frame: u32) {
    let module = ai_module(list, worker);
    let target_id = list.objects[target].id;
    let at = list.objects[target].position;
    let ModuleState::Ai(state) = &mut list.objects[worker].modules[module].state else {
        unreachable!("an AI module")
    };
    state
        .dozer
        .as_mut()
        .expect("a dozer's primary machine")
        .repair_task = Some(DozerBuildTask {
        target: target_id,
        order_frame: frame,
        dock_start: at,
        dock_action: at,
        dock_end: at,
    });
}

fn set_current_repair_task(list: &mut ObjectList, worker: usize, target: usize, frame: u32) {
    set_pending_repair_task(list, worker, target, frame);
    let module = ai_module(list, worker);
    let ModuleState::Ai(state) = &mut list.objects[worker].modules[module].state else {
        unreachable!("an AI module")
    };
    state
        .dozer
        .as_mut()
        .expect("a dozer's primary machine")
        .primary = DozerPrimary::Repair(DozerAction::PickActionPos);
}

fn assert_follow_path(list: &ObjectList, object: usize, source: CommandSource) {
    assert_eq!(ai_state(list, object).last_command_source, source);
    assert!(
        matches!(
            ai_state(list, object)
                .machine
                .as_ref()
                .expect("a machine")
                .state,
            AiStateId::FollowPath(_)
        ),
        "{:?}",
        ai_state(list, object)
            .machine
            .as_ref()
            .expect("a machine")
            .state
    );
}

/// A player's path command to a worker or dozer with an active build task:
/// the task is cancelled, `ACTIVELY_CONSTRUCTING` cleared, the primary
/// machine reset, and the base follow-path state entered.
fn player_cancels_active_build(template: &[u8]) {
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, template, team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let target = [200.0, 200.0, 0.0];
        set_active_build_task(list, worker, plant, ctx.frame);
        let bit = actively_constructing();
        list.objects[worker].module_conditions |= bit;
        let worker_id = list.objects[worker].id;
        assert!(dozer_state(list, worker).build_task.is_some());

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![target],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a worker or dozer");

        let d = dozer_state(list, worker);
        assert_eq!(d.build_task, None, "the current build task is cancelled");
        assert_eq!(d.primary, DozerPrimary::Idle, "the machine reset to idle");
        assert_eq!(
            list.objects[worker].module_conditions & bit,
            0,
            "ACTIVELY_CONSTRUCTING is cleared"
        );
        assert_follow_path(list, worker, CommandSource::Player);
        assert_eq!(list.objects[plant].builder, worker_id);
    });
}

#[test]
fn a_players_path_command_cancels_a_dozers_active_build() {
    player_cancels_active_build(b"AmericaVehicleDozer");
}

#[test]
fn a_players_path_command_cancels_a_gla_workers_active_build() {
    player_cancels_active_build(b"GLAWorker");
}

#[test]
fn a_players_path_command_cancels_a_workers_current_repair() {
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, b"GLAWorker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_current_repair_task(list, worker, plant, ctx.frame);

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command with a current repair");

        assert_eq!(
            dozer_state(list, worker).repair_task,
            None,
            "the current repair task is cancelled"
        );
        assert_eq!(dozer_state(list, worker).primary, DozerPrimary::Idle);
        assert_follow_path(list, worker, CommandSource::Player);
    });
}

#[test]
fn an_ai_path_command_leaves_a_workers_active_build_pending() {
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, b"GLAWorker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let target = [200.0, 200.0, 0.0];
        set_active_build_task(list, worker, plant, ctx.frame);
        let plant_id = list.objects[plant].id;

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![target],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("the AI's path command to a worker");

        let d = dozer_state(list, worker);
        assert_eq!(
            d.build_task.as_ref().map(|task| task.target),
            Some(plant_id),
            "EA only cancels a player's command"
        );
        assert_eq!(d.primary, DozerPrimary::Build(DozerAction::PickActionPos));
        assert_follow_path(list, worker, CommandSource::Ai);
    });
}

#[test]
fn a_worker_in_supply_truck_mode_returns_to_dozing_for_a_players_order() {
    with_game(|list, ctx, team| {
        let worker = spawn(list, ctx, b"GLAWorker", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, worker);
        let ModuleState::Ai(state) = &mut list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        state.worker_as_supply_truck = true;
        assert_eq!(state.supply_truck, Some(SupplyTruckState::Busy));

        ai_follow_path(
            list,
            ctx,
            worker,
            module,
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's dozer order to a supply-truck worker");
        assert_follow_path(list, worker, CommandSource::Player);
        // The worker machine leaves AS_SUPPLY_TRUCK once the master command
        // is no longer a dock, exactly as `supplyTruckSubMachineReadyToLeave`
        // does while its supply truck brain is busy. The AI module may not
        // be woken on the first frame.
        for _ in 0..10 {
            if !ai_state(list, worker).worker_as_supply_truck {
                break;
            }
            step(list, ctx);
        }
        assert!(!ai_state(list, worker).worker_as_supply_truck);
        assert_follow_path(list, worker, CommandSource::Player);
        assert_eq!(dozer_state(list, worker).primary, DozerPrimary::Idle);
    });
}

// `WorkerAIUpdate::construct` calls `exitingSupplyTruckState` (`aiIdle`,
// `setState(AS_DOZER)`), and `newTask` ends with the same if the worker
// machine is still `AS_SUPPLY_TRUCK` (`WorkerAIUpdate.cpp:405-407,
// 464-480,675-688`). `setState(AS_DOZER)` checks `ActAsDozerState`'s
// transitions at once, so a worker still forced into wanting supplies (a
// new one leaving its factory) is a supply truck again, and is idled a
// second time by `newTask`. Neither state's `onExit()` is the base's
// `onExit(StateExitType)`, so the truck machine keeps its state. A
// crafted replay's GLA worker built at once after leaving its command
// center: retail drew one idle sleep offset more than the port.
#[test]
fn a_forced_worker_told_to_construct_stays_a_supply_truck_and_idles_twice() {
    with_game(|list, ctx, _| {
        const COMPUTER: usize = 2;
        let p = &mut ctx.players.players[COMPUTER];
        p.money = 1000;
        p.can_build_base = true;
        p.can_build_units = true;
        let team = p.default_team.expect("the computer's team");
        let worker = spawn(list, ctx, b"GLAWorker", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, worker);
        let ModuleState::Ai(state) = &mut list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        state.worker_as_supply_truck = true;
        state.force_wanting = true;
        state.supply_truck = Some(SupplyTruckState::Idle);

        let plant = ctx.things.find_index(b"AmericaPowerPlant").unwrap();
        let group = list.ai_groups.create_group();
        let id = list.objects[worker].id;
        list.ai_groups.add_member(group, id);
        let mut msg = GameMessage::new(MSG_DOZER_CONSTRUCT, COMPUTER as i32);
        msg.append_integer_argument(i32::from(ctx.things.templates[plant].template_id))
            .append_location_argument([200.0, 200.0, 0.0])
            .append_real_argument(0.0);
        let before = ctx.random.clone();
        assert!(handle(list, ctx, &msg, &mut Some(group)).unwrap());
        assert!(
            (0..list.objects.len()).any(|o| list.objects[o].template == plant),
            "the worker constructs"
        );

        let state = ai_state(list, worker);
        assert!(state.worker_as_supply_truck, "still forced into wanting");
        assert_eq!(state.supply_truck, Some(SupplyTruckState::Idle));
        // `buildObjectNow`'s `aiIdle`, `exitingSupplyTruckState`'s, the
        // build position's start angle and `newTask`'s end `aiIdle`.
        let mut expected = before;
        expected.inclusive_i32(0, 60);
        expected.inclusive_i32(0, 60);
        expected.real_f32(0.0, std::f32::consts::TAU);
        expected.inclusive_i32(0, 60);
        assert_eq!(*ctx.random, expected);
    });
}

#[test]
fn a_non_workers_player_path_command_is_unchanged() {
    with_game(|list, ctx, team| {
        let tank = spawn(list, ctx, b"AmericaTank", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let state = ai_state(list, tank);
        assert!(state.dozer.is_none());
        assert!(state.supply_truck.is_none());

        ai_follow_path(
            list,
            ctx,
            tank,
            ai_module(list, tank),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a non-worker");
        assert_follow_path(list, tank, CommandSource::Player);
    });
}

#[test]
fn a_workers_pending_repair_and_non_player_paths_do_not_take_the_cancel() {
    // A repair task that is not the current one is not `getCurrentTask`, so
    // the player's default command does not cancel it.
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, b"GLAWorker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_pending_repair_task(list, worker, plant, ctx.frame);
        let plant_id = list.objects[plant].id;

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command with a pending repair");
        assert_eq!(
            dozer_state(list, worker)
                .repair_task
                .as_ref()
                .map(|task| task.target),
            Some(plant_id),
            "only the current task is cancelled"
        );
        assert_eq!(dozer_state(list, worker).primary, DozerPrimary::Idle);
        assert_follow_path(list, worker, CommandSource::Player);
    });

    // The same repair as the current task survives an AI command: the
    // default arm's cancellation is the player's alone.
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, b"GLAWorker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_current_repair_task(list, worker, plant, ctx.frame);
        let plant_id = list.objects[plant].id;

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("the AI's path command with a current repair");
        assert_eq!(
            dozer_state(list, worker)
                .repair_task
                .as_ref()
                .map(|task| task.target),
            Some(plant_id)
        );
        assert_eq!(
            dozer_state(list, worker).primary,
            DozerPrimary::Repair(DozerAction::PickActionPos)
        );
        assert_follow_path(list, worker, CommandSource::Ai);
    });
}

/// `WorkerAIUpdate::internalCancelTask` stops with `aiMoveToPosition` at
/// the worker's own position, not with the dozer's `aiIdle`: the idle
/// state's mood-check reset and `GameLogicRandomValue` draw must not run.
#[test]
fn a_players_cancel_stops_a_worker_without_idling_it() {
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, b"GLAWorker", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_active_build_task(list, worker, plant, ctx.frame);
        let (mood, offset, random) = {
            let state = ai_state(list, worker);
            (
                state.next_mood_check_time,
                state
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .idle_initial_sleep_offset,
                ctx.random.state(),
            )
        };

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a worker");

        let state = ai_state(list, worker);
        assert_eq!(
            state.next_mood_check_time, mood,
            "the worker's cancel does not reset its next mood check"
        );
        assert_eq!(
            state
                .machine
                .as_ref()
                .expect("a machine")
                .idle_initial_sleep_offset,
            offset,
            "the worker's cancel does not draw the idle countdown"
        );
        assert_eq!(
            ctx.random.state(),
            random,
            "the worker's cancel draws no logic random value"
        );
        assert_follow_path(list, worker, CommandSource::Player);
    });
}

/// `WorkerAIUpdate::aiDoCommand` after its command switch: a worker
/// clearing mines drops every supply box, for any command source; one not
/// clearing mines keeps them.
#[test]
fn a_clearing_worker_drops_its_boxes_on_a_command() {
    with_game(|list, ctx, team| {
        let worker = spawn(list, ctx, b"GLAWorker", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_number_boxes(list, worker, 1);

        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a worker");
        assert_eq!(
            ai_state(list, worker).number_boxes,
            1,
            "a worker not clearing mines keeps its boxes"
        );

        set_number_boxes(list, worker, 1);
        list.objects[worker].status |= OBJECT_STATUS_IS_ATTACKING;
        ai_follow_path(
            list,
            ctx,
            worker,
            ai_module(list, worker),
            vec![[210.0, 210.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .expect("the AI's path command to a clearing worker");
        assert_eq!(
            ai_state(list, worker).number_boxes,
            0,
            "a mine-clearing worker drops its boxes after the command switch"
        );
    });
}

/// `DozerAIUpdate::internalCancelTask` is the worker's opposite: it stops
/// with `aiIdle(CMD_FROM_AI)`, whose idle entry resets the mood check and
/// draws the idle countdown.
#[test]
fn a_dozers_cancel_still_idles_it() {
    with_game(|list, ctx, team| {
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"AmericaVehicleDozer", team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_active_build_task(list, dozer, plant, ctx.frame);
        let random = ctx.random.state();

        ai_follow_path(
            list,
            ctx,
            dozer,
            ai_module(list, dozer),
            vec![[200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a dozer");

        assert_eq!(
            ai_state(list, dozer).next_mood_check_time,
            ctx.frame + ctx.force_idle_frames,
            "the dozer's cancel enters the idle state"
        );
        assert_ne!(
            ctx.random.state(),
            random,
            "the dozer's cancel draws the idle countdown"
        );
        assert_follow_path(list, dozer, CommandSource::Player);
    });
}
