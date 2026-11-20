// `DozerPrimaryStateMachine` repair: the idle dozer issues `aiRepair`
// through `privateRepair`, `newTask(DOZER_TASK_REPAIR)` places the dock
// points without a builder, the shared `DozerActionDoActionState` heals
// `maxHealth * rate / 30` through the target's sole healing benefactor for
// two frames, and a later build task preserves the pending repair. The
// source is reference/ea-DozerAIUpdate.cpp (idle `:1122-1141`, validation
// `:1599-1616`, `privateRepair` `:1750-1856`, `newTask` `:1993-2037`,
// repair `DoAction` `:669-746`, most-recent task `:2268-2294`) and
// reference/ea-WorkerAIUpdate.cpp (the same DoAction with the worker's own
// rate, `:171-174`, `:289-308`, preferred dock `:626`). The stale
// benefactor check is `Object::getSoleHealingBenefactor`
// (reference/ea-Object.cpp:1897-1903) and the dozer choice is
// `AIPlayer::findDozer` (reference/ea-AIPlayer.cpp:3215-3286).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, DozerAction, DozerIdle, DozerPrimary, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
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
Object Depot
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
Object Damaged
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  CommandSet = DozerSet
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
Object SlowDozer
  KindOf = DOZER
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 3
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
CommandButton Command_Depot
  Command = DOZER_CONSTRUCT
  Object = Depot
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandSet BarracksSet
  1 = Command_Dozer
End
CommandSet DozerSet
  1 = Command_Depot
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BarracksSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Worker
  KindOf = DOZER
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WorkerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 10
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
";

/// A three-player game whose computer player owns whatever the test
/// spawns, on level ground so the partition has cells to search.
fn with_game<F>(build_list: Vec<BuildListInfo>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    with_game_setup(build_list, false, f);
}

/// [`with_game`], with a finished barracks the player can queue dozers at.
fn with_game_and_factory<F>(build_list: Vec<BuildListInfo>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    with_game_setup(build_list, true, f);
}

fn with_game_setup<F>(build_list: Vec<BuildListInfo>, factory: bool, f: F)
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
    sides.sides[2].build_list = build_list;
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
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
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
    if factory {
        let template = ctx.things.find_index(b"Barracks").expect("a barracks");
        let made = new_object(&mut list, &mut ctx, template, Some(computer_team), 0).unwrap();
        set_position(&mut list, &ctx, made, [500.0, 500.0, 0.0]).unwrap();
    }
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, computer_team);
}

fn dozer_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn dozer_state(list: &ObjectList, object: usize) -> &DozerIdle {
    let module = dozer_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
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

/// A dozer that has noticed and taken the damaged structure, with its task
/// slot and target recorded.
fn repair_started(list: &ObjectList, dozer: usize, damaged: usize) -> bool {
    let d = dozer_state(list, dozer);
    d.repair_task
        .as_ref()
        .is_some_and(|task| task.target == list.objects[damaged].id)
}

/// The worker's remembered supply dock.
fn preferred_dock(list: &ObjectList, object: usize) -> ObjectId {
    let module = dozer_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.preferred_dock
}

fn set_preferred_dock(list: &mut ObjectList, object: usize, dock: ObjectId) {
    let module = dozer_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.preferred_dock = dock;
}

/// Make the computer's structure pass run on the next frame.
fn ready_ai_build(ctx: &mut NewObjectContext<'_>) {
    let computer = ctx
        .players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let ai = ctx.players.players[computer].ai.as_mut().unwrap();
    ai.ready_to_build_structure = true;
    ai.structure_timer = 0;
    ai.build_delay = 0;
}

/// Whether the computer queued a dozer to build.
fn queued_dozer(ctx: &NewObjectContext<'_>) -> bool {
    let computer = ctx
        .players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let dozer = ctx.things.find_index(b"Dozer").expect("a dozer");
    ctx.players.players[computer]
        .ai
        .as_ref()
        .unwrap()
        .team_build_queue
        .iter()
        .any(|team| team.work_orders.iter().any(|order| order.thing == dozer))
}

#[test]
fn an_idle_dozer_repairs_a_damaged_structure_by_its_rate_and_finishes() {
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let damaged_id = list.objects[damaged].id;
        let dozer_id = list.objects[dozer].id;

        for _ in 0..10 {
            step(list, ctx);
            if repair_started(list, dozer, damaged) {
                break;
            }
        }
        let task = dozer_state(list, dozer)
            .repair_task
            .clone()
            .expect("the idle dozer took the repair");
        assert_eq!(task.target, damaged_id);
        // A repair is not a build: no builder, and the dock points are the
        // same working position, with the dozer's end point five cells on.
        assert_eq!(list.objects[damaged].builder, INVALID_ID);
        assert_eq!(task.dock_start, task.dock_action);
        let dx = task.dock_end[0] - task.dock_action[0];
        let dy = task.dock_end[1] - task.dock_action[1];
        assert!(((dx * dx + dy * dy).sqrt() - 50.0).abs() < 0.001);
        assert_eq!(task.order_frame, ctx.frame - 1);

        // Reach the dock, then heal exactly maxHealth * 0.30 / 30 a frame.
        let mut healed_frames = 0;
        let mut before = health(&list.objects[damaged]);
        while health(&list.objects[damaged]) < 100.0 {
            step(list, ctx);
            let now = health(&list.objects[damaged]);
            if now != before {
                assert_eq!(
                    dozer_state(list, dozer).primary,
                    DozerPrimary::Repair(DozerAction::RepairAtDock)
                );
                assert_eq!(list.objects[damaged].sole_healing_benefactor, dozer_id);
                assert!((now - before - 1.0).abs() < 0.0001, "{now} - {before}");
                healed_frames += 1;
                assert!(healed_frames <= 60, "healed past the full health");
            }
            before = now;
        }
        assert_eq!(health(&list.objects[damaged]), 100.0);
        // The structure is not a build: its construction percent is untouched.
        assert_eq!(
            list.objects[damaged].construction_percent,
            oxide_hour_logic::object::CONSTRUCTION_COMPLETE
        );
        assert_eq!(list.objects[damaged].builder, INVALID_ID);

        // Completion drops the task and returns to idle with no error.
        for _ in 0..3 {
            step(list, ctx);
        }
        let d = dozer_state(list, dozer);
        assert_eq!(d.repair_task, None);
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_eq!(list.objects[damaged].sole_healing_benefactor, dozer_id);
    });
}

#[test]
fn an_expired_sole_healing_benefactor_does_not_block_another_repairer() {
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let first_id = list.objects[first].id;

        // The first dozer heals the structure to full; its ID and a
        // two-frame expiry stay behind after its task completes.
        let mut frames = 0;
        while health(&list.objects[damaged]) < 100.0 {
            step(list, ctx);
            frames += 1;
            assert!(frames < 400, "the first repair never finished");
        }
        assert_eq!(list.objects[damaged].sole_healing_benefactor, first_id);
        let expiration = list.objects[damaged].sole_healing_benefactor_expiration_frame;

        // It dies. The expired window is still on the structure, naming an
        // object that no longer exists.
        destroy_object(list, ctx, first).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(first_id).is_none());
        for _ in 0..3 {
            step(list, ctx);
        }
        assert!(ctx.frame > expiration);
        assert_eq!(
            list.objects[damaged].sole_healing_benefactor, first_id,
            "the raw field keeps the stale ID after expiry"
        );

        // Damage it again and give it a second, idle dozer. The stale
        // benefactor must not refuse the new one, by `privateRepair` or on
        // the way to the dock (`moveToActionPos`).
        let hit = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 30.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, damaged, &hit).unwrap();
        assert_eq!(health(&list.objects[damaged]), 70.0);
        let second = spawn(list, ctx, b"Dozer", team, [100.0, 85.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let second_id = list.objects[second].id;
        for _ in 0..200 {
            step(list, ctx);
            if health(&list.objects[damaged]) > 70.0 {
                break;
            }
        }
        assert!(
            health(&list.objects[damaged]) > 70.0,
            "the expired stale benefactor blocked the second dozer"
        );
        assert_eq!(list.objects[damaged].sole_healing_benefactor, second_id);
    });
}

#[test]
fn a_deleted_or_under_construction_repair_target_cancels_the_same_frame() {
    // A deleted target: validation finds no object and cancels.
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for _ in 0..20 {
            step(list, ctx);
            if repair_started(list, dozer, damaged) {
                break;
            }
        }
        assert!(repair_started(list, dozer, damaged));
        assert_eq!(
            dozer_state(list, dozer).primary,
            DozerPrimary::Repair(DozerAction::PickActionPos)
        );

        let damaged_id = list.objects[damaged].id;
        destroy_object(list, ctx, damaged).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(damaged_id).is_none());
        // The very next update validates the current repair first.
        step(list, ctx);
        let d = dozer_state(list, dozer);
        assert_eq!(
            d.repair_task, None,
            "the deleted target's task is cancelled"
        );
        assert_eq!(d.primary, DozerPrimary::Idle);
    });

    // An under-construction target: `canRepairObject` rejects it.
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for _ in 0..20 {
            step(list, ctx);
            if repair_started(list, dozer, damaged) {
                break;
            }
        }
        assert!(repair_started(list, dozer, damaged));
        list.objects[damaged].status |= OBJECT_STATUS_UNDER_CONSTRUCTION;
        step(list, ctx);
        let d = dozer_state(list, dozer);
        assert_eq!(
            d.repair_task, None,
            "the under-construction task is cancelled"
        );
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_ne!(
            list.objects[damaged].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0
        );
    });
}

#[test]
fn a_second_repairer_is_rejected_and_drops_its_task() {
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        let other = spawn(list, ctx, b"SlowDozer", team, [100.0, 85.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let ids = [list.objects[dozer].id, list.objects[other].id];

        // Let both idle dozers take the same target before anyone heals.
        for _ in 0..10 {
            step(list, ctx);
            if repair_started(list, dozer, damaged) && repair_started(list, other, damaged) {
                break;
            }
        }
        assert!(repair_started(list, dozer, damaged));
        assert!(repair_started(list, other, damaged));

        // Once one heals, the other's healing is refused, which completes
        // its task to failure and drops it.
        let mut winner = None;
        for _ in 0..80 {
            step(list, ctx);
            let benefactor = list.objects[damaged].sole_healing_benefactor;
            if ids.contains(&benefactor) {
                winner = Some(benefactor);
                break;
            }
        }
        let winner = winner.expect("one repairer heals");
        let loser_id = if winner == ids[0] { ids[1] } else { ids[0] };
        let loser = list.find(loser_id).expect("the rejected dozer");
        let keeper = if loser == dozer { other } else { dozer };
        for _ in 0..3 {
            step(list, ctx);
        }
        let d = dozer_state(list, loser);
        assert_eq!(d.repair_task, None, "the rejected repairer's task is gone");
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_eq!(list.objects[damaged].sole_healing_benefactor, winner);
        // The winner keeps its task until the structure is full.
        assert!(dozer_state(list, keeper).repair_task.is_some());
    });
}

#[test]
fn a_worker_and_a_dozer_repair_at_their_own_rates() {
    with_game(Vec::new(), |list, ctx, team| {
        let a = spawn(list, ctx, b"Damaged", team, [80.0, 80.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [80.0, 95.0, 0.0]);
        let b = spawn(list, ctx, b"Damaged", team, [220.0, 220.0, 0.0]);
        let worker = spawn(list, ctx, b"Worker", team, [220.0, 235.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let dozer_id = list.objects[dozer].id;
        let worker_id = list.objects[worker].id;

        let mut dozer_drop = None;
        let mut worker_drop = None;
        let mut last = [health(&list.objects[a]), health(&list.objects[b])];
        for _ in 0..80 {
            step(list, ctx);
            let now = [health(&list.objects[a]), health(&list.objects[b])];
            if dozer_drop.is_none() && now[0] != last[0] {
                dozer_drop = Some(now[0] - last[0]);
                assert_eq!(list.objects[a].sole_healing_benefactor, dozer_id);
            }
            if worker_drop.is_none() && now[1] != last[1] {
                worker_drop = Some(now[1] - last[1]);
                assert_eq!(list.objects[b].sole_healing_benefactor, worker_id);
            }
            last = now;
            if dozer_drop.is_some() && worker_drop.is_some() {
                break;
            }
        }
        // 100 * 0.30 / 30 and 100 * 0.10 / 30.
        assert!((dozer_drop.expect("the dozer heals") - 1.0).abs() < 0.0001);
        assert!((worker_drop.expect("the worker heals") - 1.0 / 3.0).abs() < 0.0001);
    });
}

#[test]
fn a_worker_forgets_its_preferred_dock_when_given_a_repair() {
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dock = spawn(list, ctx, b"Depot", team, [300.0, 300.0, 0.0]);
        let worker = spawn(list, ctx, b"Worker", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let dock_id = list.objects[dock].id;
        set_preferred_dock(list, worker, dock_id);
        assert_eq!(preferred_dock(list, worker), dock_id);

        for _ in 0..40 {
            step(list, ctx);
            if repair_started(list, worker, damaged) {
                break;
            }
        }
        assert!(
            repair_started(list, worker, damaged),
            "the worker took the repair"
        );
        // `WorkerAIUpdate::newTask` clears the dock before dozing.
        assert_eq!(preferred_dock(list, worker), INVALID_ID);
    });
}

#[test]
fn a_worker_forgets_its_preferred_dock_when_given_a_build() {
    with_game(
        vec![build_entry(b"Depot", [180.0, 180.0, 0.0])],
        |list, ctx, team| {
            ctx.players
                .players
                .iter_mut()
                .find(|p| p.ai.is_some())
                .unwrap()
                .money = 1_000;
            let dock = spawn(list, ctx, b"Depot", team, [300.0, 300.0, 0.0]);
            let worker = spawn(list, ctx, b"Worker", team, [180.0, 195.0, 0.0]);
            partition::update(list, ctx).unwrap();
            let dock_id = list.objects[dock].id;
            set_preferred_dock(list, worker, dock_id);
            ready_ai_build(ctx);

            let mut build_target = None;
            for _ in 0..300 {
                step(list, ctx);
                if let Some(task) = dozer_state(list, worker).build_task.clone() {
                    build_target = Some(task.target);
                    break;
                }
            }
            assert!(
                build_target.is_some(),
                "the AI gave the worker its build task"
            );
            assert_eq!(preferred_dock(list, worker), INVALID_ID);
        },
    );
}

fn build_entry(name: &[u8], location: [f32; 3]) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: false,
        num_rebuilds: 1,
        health: 50,
        ..BuildListInfo::default()
    }
}

#[test]
fn an_ai_build_preserves_the_pending_repair_and_resumes_it() {
    with_game(
        vec![build_entry(b"Depot", [180.0, 180.0, 0.0])],
        |list, ctx, team| {
            let computer = ctx
                .players
                .players
                .iter()
                .position(|p| p.ai.is_some())
                .unwrap();
            ctx.players.players[computer].money = 1_000;
            let ai = ctx.players.players[computer].ai.as_mut().unwrap();
            ai.structure_timer = 20;
            ai.ready_to_build_structure = false;

            let damaged = spawn(list, ctx, b"Damaged", team, [80.0, 80.0, 0.0]);
            let dozer = spawn(list, ctx, b"SlowDozer", team, [80.0, 95.0, 0.0]);
            partition::update(list, ctx).unwrap();
            let damaged_id = list.objects[damaged].id;
            let dozer_id = list.objects[dozer].id;

            // The idle repair task starts first.
            for _ in 0..10 {
                step(list, ctx);
                if repair_started(list, dozer, damaged) {
                    break;
                }
            }
            assert!(repair_started(list, dozer, damaged), "repair did not start");

            // Wait for the AI to start its own build with the same dozer.
            let mut build_target = None;
            for _ in 0..120 {
                step(list, ctx);
                if let Some(task) = dozer_state(list, dozer).build_task.clone() {
                    build_target = Some(task.target);
                    break;
                }
            }
            let depot_id = build_target.expect("the AI started its build");
            let d = dozer_state(list, dozer);
            assert_eq!(
                d.primary,
                DozerPrimary::Build(DozerAction::PickActionPos),
                "the newer build is the primary task"
            );
            assert_eq!(
                d.repair_task.as_ref().map(|t| t.target),
                Some(damaged_id),
                "the pending repair is preserved"
            );
            let before_build = health(&list.objects[damaged]);

            // The build holds the repair: health is unchanged while the
            // build task is pending, even though the structure is damaged.
            let mut saw_build = false;
            let mut frames = 0;
            while dozer_state(list, dozer).build_task.is_some() {
                step(list, ctx);
                saw_build = true;
                frames += 1;
                // The repair order's idle `onEnter` draws its sleep offset
                // before the random repair-position angle
                // (`reference/ea-AIStates.cpp:1328-1335`,
                // `reference/ea-DozerAIUpdate.cpp:1990-1999`), so the
                // synthetic dozer's dock can be a ring segment farther
                // around the target than the pre-fix RNG gave. This is a
                // liveness bound, not the build's expected duration.
                assert!(frames < 600, "the build never finished");
                assert_eq!(
                    health(&list.objects[damaged]),
                    before_build,
                    "repairing ran during the build"
                );
            }
            assert!(saw_build);
            // The finished structure is real. The build's task is gone,
            // and the older repair is still pending while the dozer moves
            // off to its end point; it resumes once the AI is idle again.
            let depot = list.find(depot_id).expect("the built depot");
            assert_eq!(
                list.objects[depot].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
                0
            );
            assert_eq!(
                dozer_state(list, dozer)
                    .repair_task
                    .as_ref()
                    .map(|t| t.target),
                Some(damaged_id)
            );
            for _ in 0..200 {
                step(list, ctx);
                if matches!(dozer_state(list, dozer).primary, DozerPrimary::Repair(_)) {
                    break;
                }
            }
            assert!(
                matches!(dozer_state(list, dozer).primary, DozerPrimary::Repair(_)),
                "the repair resumed"
            );

            // It goes on to heal to full and then idles.
            for _ in 0..1200 {
                step(list, ctx);
                if health(&list.objects[damaged]) >= 100.0
                    && dozer_state(list, dozer).repair_task.is_none()
                {
                    break;
                }
            }
            assert_eq!(health(&list.objects[damaged]), 100.0);
            assert_eq!(dozer_state(list, dozer).primary, DozerPrimary::Idle);
            assert_eq!(
                list.objects[damaged].sole_healing_benefactor, dozer_id,
                "the dozer was the repair's benefactor"
            );
        },
    );
}

#[test]
fn an_ai_build_prefers_an_idle_dozer_over_a_closer_repairing_one() {
    with_game(
        vec![build_entry(b"Depot", [180.0, 180.0, 0.0])],
        |list, ctx, team| {
            ctx.players
                .players
                .iter_mut()
                .find(|p| p.ai.is_some())
                .unwrap()
                .money = 1_000;
            let ai = ctx
                .players
                .players
                .iter_mut()
                .find(|p| p.ai.is_some())
                .unwrap()
                .ai
                .as_mut()
                .unwrap();
            ai.structure_timer = 1_000;
            ai.ready_to_build_structure = false;
            let damaged = spawn(list, ctx, b"Damaged", team, [80.0, 80.0, 0.0]);
            let repairer = spawn(list, ctx, b"SlowDozer", team, [80.0, 95.0, 0.0]);
            partition::update(list, ctx).unwrap();
            let repairer_id = list.objects[repairer].id;

            // The nearer dozer becomes the repairer before the idle one
            // exists, so the idle one cannot also take that repair.
            let mut frames = 0;
            while health(&list.objects[damaged]) <= 40.0 {
                step(list, ctx);
                frames += 1;
                assert!(frames < 300, "the nearer dozer never healed");
            }
            assert_eq!(list.objects[damaged].sole_healing_benefactor, repairer_id);
            let idle = spawn(list, ctx, b"Dozer", team, [400.0, 400.0, 0.0]);
            partition::update(list, ctx).unwrap();
            ready_ai_build(ctx);

            // `findDozer` tracks the closest idle dozer and keeps a busy
            // one only as a fallback, so the build goes to the farther
            // idle dozer, not the nearer repairing one.
            let mut build_target = None;
            for _ in 0..300 {
                step(list, ctx);
                if let Some(task) = dozer_state(list, idle).build_task.clone() {
                    build_target = Some(task.target);
                    break;
                }
            }
            let build_target = build_target.expect("the idle dozer built");
            assert_ne!(build_target, list.objects[damaged].id);
            assert!(
                repair_started(list, repairer, damaged),
                "the repairing dozer kept its repair"
            );
            assert!(
                matches!(dozer_state(list, repairer).primary, DozerPrimary::Repair(_)),
                "the repairing dozer was not stolen for the build"
            );
        },
    );
}

#[test]
fn a_busy_building_dozer_does_not_make_the_ai_queue_another() {
    with_game_and_factory(
        vec![
            build_entry(b"Depot", [180.0, 180.0, 0.0]),
            build_entry(b"Depot", [600.0, 600.0, 0.0]),
        ],
        |list, ctx, team| {
            ctx.players
                .players
                .iter_mut()
                .find(|p| p.ai.is_some())
                .unwrap()
                .money = 1_000;
            ctx.players
                .players
                .iter_mut()
                .find(|p| p.ai.is_some())
                .unwrap()
                .can_build_units = true;
            let dozer = spawn(list, ctx, b"Dozer", team, [180.0, 195.0, 0.0]);
            partition::update(list, ctx).unwrap();
            ready_ai_build(ctx);

            let mut frames = 0;
            while dozer_state(list, dozer).build_task.is_none() {
                step(list, ctx);
                frames += 1;
                assert!(frames < 300, "the AI never started its first build");
            }
            assert!(!queued_dozer(ctx), "no dozer is missing yet");

            // Ask for the second structure while the only dozer is still
            // building. `needDozer` is false before the build skip, so the
            // player does not queue another dozer.
            ready_ai_build(ctx);
            step(list, ctx);
            assert!(
                dozer_state(list, dozer).build_task.is_some(),
                "the only dozer is still building"
            );
            assert!(
                !queued_dozer(ctx),
                "a busy building dozer made the AI queue another"
            );

            // With the dozer gone the same pass must queue one, proving the
            // setup can reach `queueDozer`.
            destroy_object(list, ctx, dozer).unwrap();
            process_destroy_list(list, ctx).unwrap();
            ready_ai_build(ctx);
            let mut queued = false;
            for _ in 0..10 {
                step(list, ctx);
                if queued_dozer(ctx) {
                    queued = true;
                    break;
                }
            }
            assert!(queued, "a missing dozer was not queued");
        },
    );
}

#[test]
fn a_repairing_worker_becoming_disabled_cancels_its_task_and_goes_idle() {
    // `Object::onDisabledEdge` (reference/ea-Object.cpp:3820-3826): a dozer
    // or worker becoming disabled cancels its current task, and the reset
    // to the idle state sets `WEAPONSET_MINE_CLEARING_DETAIL`. A dying
    // worker that starts to sink under `DISABLED_HELD` does this too.
    const MINE_CLEARING_DETAIL: u32 = 1 << 8;
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let worker = spawn(list, ctx, b"Worker", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for _ in 0..40 {
            step(list, ctx);
            if repair_started(list, worker, damaged) {
                break;
            }
        }
        assert!(repair_started(list, worker, damaged), "the worker repairs");
        assert!(matches!(
            dozer_state(list, worker).primary,
            DozerPrimary::Repair(_)
        ));
        list.objects[worker].weapon_set_flags &= !MINE_CLEARING_DETAIL;

        oxide_hour_logic::properties::set_disabled(
            list,
            worker,
            oxide_hour_logic::properties::DISABLED_HELD,
            ctx,
        );
        let d = dozer_state(list, worker);
        assert!(d.repair_task.is_none(), "the repair is cancelled");
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_ne!(
            list.objects[worker].weapon_set_flags & MINE_CLEARING_DETAIL,
            0,
            "the idle state's entry sets the mine-clearing weapon set"
        );
    });
}

/// `DozerActionMoveToActionPosState::update` completes a repair whose target
/// another dozer now heals (`internalTaskComplete`) and goes back to picking.
/// `WorkerAIUpdate::update` then finds the current task's target gone, which
/// `canRepairObject` refuses, and calls `cancelTask`, which asks nothing of
/// the task: its `internalCancelTask` orders the worker to its own position
/// and the primary machine resets (`ea-WorkerAIUpdate.cpp:284-299, 697-706,
/// 774-801`, `ea-DozerAIUpdate.cpp:296-317`). In 18-13-02 at frame 13181
/// worker 426 requested that move-to-self path, which the port skipped,
/// leaving the worker picking a task it no longer had.
#[test]
fn a_worker_beaten_to_a_repair_cancels_its_finished_task() {
    with_game(Vec::new(), |list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        let worker = spawn(list, ctx, b"Worker", team, [100.0, 400.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let dozer_id = list.objects[dozer].id;

        // Both take the repair; the dozer, close by, heals first while the
        // worker is still on its way. (A task ordered on frame 0 is never
        // the most recent.)
        step(list, ctx);
        oxide_hour_logic::ai::dozer::private_repair(list, ctx, worker, damaged).unwrap();
        oxide_hour_logic::ai::dozer::private_repair(list, ctx, dozer, damaged).unwrap();
        assert!(repair_started(list, worker, damaged));
        let mut frames = 0;
        while list.objects[damaged].sole_healing_benefactor != dozer_id {
            step(list, ctx);
            frames += 1;
            assert!(frames < 200, "the dozer never healed");
        }

        // The worker's next update completes its task and returns it to
        // picking; the one after cancels it in full.
        let mut picked = false;
        for _ in 0..3 {
            let d = dozer_state(list, worker);
            if d.primary == DozerPrimary::Idle {
                break;
            }
            assert!(
                matches!(d.primary, DozerPrimary::Repair(_)),
                "the worker is on its repair"
            );
            picked |= d.primary == DozerPrimary::Repair(DozerAction::PickActionPos);
            if picked {
                assert_eq!(d.repair_task, None, "the task was completed");
            }
            step(list, ctx);
        }
        assert!(picked, "the worker went back to picking");
        let d = dozer_state(list, worker);
        assert_eq!(d.repair_task, None);
        assert_eq!(
            d.primary,
            DozerPrimary::Idle,
            "cancelTask resets the machine"
        );
        let module = dozer_module(list, worker);
        let ModuleState::Ai(state) = &list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        // The move to where it stands asked for a path there, its cell's
        // centre.
        let position = list.objects[worker].position;
        assert!(
            matches!(
                state.machine.as_ref().expect("a machine").state,
                AiStateId::MoveTo(_)
            ),
            "the worker moves to its own position"
        );
        let destination = state.requested_destination;
        assert!(
            (destination[0] - position[0]).abs() <= 10.0
                && (destination[1] - position[1]).abs() <= 10.0,
            "the path asked for is the worker's own cell: {destination:?} {position:?}"
        );
    });
}
