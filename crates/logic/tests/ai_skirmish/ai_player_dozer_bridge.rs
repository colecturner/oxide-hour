//! A computer player's dozer building or repairing a bridge:
//! `DozerAIUpdate::findGoodBuildOrRepairPositionAndTarget` sends a bridge
//! with a `BridgeBehavior` to its nearest reachable tower, a bridge without
//! one keeps the ordinary build task, and a bridge with no reachable tower
//! starts no task at all (`reference/ea-DozerAIUpdate.cpp:1924-1967`,
//! `1972-2033`). `AIPlayer::repairStructure` queues damaged structures and
//! `updateBridgeRepair` retries the queue once a second
//! (`reference/ea-AIPlayer.cpp:2278-2408`). Retail's `canRepairObject`
//! still refuses `KINDOF_BRIDGE`/`KINDOF_BRIDGE_TOWER`, so the queued bridge
//! is retried without a repair task, exactly as the queue behaves in 1.04.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::{
    new_map, repair_structure, TeamInQueue, WorkOrder, MAX_STRUCTURES_TO_REPAIR,
};
use oxide_hour_logic::ai_team::on_unit_produced;
use oxide_hour_logic::body::{health, BodyGlobals};
use oxide_hour_logic::command_button::do_command_button_at_position;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, DozerIdle, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind::{self, PATHFIND_CELL_SIZE_F};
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
Object TestBridge
  KindOf = STRUCTURE IMMOBILE BRIDGE
  BuildCost = 10
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestBridgeWithBehavior
  KindOf = STRUCTURE IMMOBILE BRIDGE
  BuildCost = 10
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BridgeBehavior ModuleTag_Bridge
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestBridgeTower
  KindOf = UNATTACKABLE STRUCTURE IMMOBILE BRIDGE_TOWER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BridgeTowerBehavior ModuleTag_Tower
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 30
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
Object Outpost
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 10
  BuildTime = 10
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER VEHICLE
  BuildCost = 300
  BuildTime = 1.0
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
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
Object Worker
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WorkerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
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
CommandButton Command_ConstructBridge
  Command = DOZER_CONSTRUCT
  Object = TestBridge
End
CommandButton Command_ConstructBridgeWithBehavior
  Command = DOZER_CONSTRUCT
  Object = TestBridgeWithBehavior
End
CommandButton Command_ConstructOutpost
  Command = DOZER_CONSTRUCT
  Object = Outpost
End
CommandSet DozerSet
  1 = Command_ConstructBridge
  2 = Command_ConstructBridgeWithBehavior
  3 = Command_ConstructOutpost
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandSet BarracksSet
  1 = Command_Dozer
End
";

/// A three-player game whose computer player owns whatever the test
/// spawns, on level ground so the partition has cells to search.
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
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
    new_map(&mut list, &mut ctx).unwrap();
    // The AI's stored order frames ignore frame 0, as does the dozer's
    // most-recent-command choice.
    ctx.frame = 2;
    f(&mut list, &mut ctx, computer_team);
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

fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).expect("a frame");
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

/// `BridgeBehavior`'s tower links, as terrain bridge loading sets them.
fn link_towers(list: &mut ObjectList, bridge: usize, towers: &[usize]) {
    let ids: Vec<_> = towers.iter().map(|&tower| list.objects[tower].id).collect();
    for module in &mut list.objects[bridge].modules {
        if let ModuleState::Bridge { towers: linked, .. } = &mut module.state {
            for (slot, &id) in linked.iter_mut().zip(&ids) {
                *slot = id;
            }
            return;
        }
    }
    panic!("the bridge's BridgeBehavior");
}

fn queue_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
) {
    let object_id = list.objects[object].id;
    repair_structure(list, ctx, player, object_id);
}

fn controlling_player(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn object_of_template(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let template = ctx.things.find_index(name)?;
    (0..list.objects.len()).find(|&object| list.objects[object].template == template)
}

fn build_entry(name: &[u8], location: [f32; 3]) -> BuildListInfo {
    BuildListInfo {
        building_name: name.to_vec(),
        template_name: name.to_vec(),
        location,
        num_rebuilds: 1,
        health: 100,
        ..BuildListInfo::default()
    }
}

#[test]
fn building_a_bridge_without_a_bridge_behavior_keeps_the_build_task() {
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;

        // `BuildAssistant::buildObjectNow` reaches `construct`, whose
        // `newTask(DOZER_TASK_BUILD, bridge)` no longer stops: a BRIDGE
        // without a BridgeBehavior is its own target.
        do_command_button_at_position(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructBridge"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .expect("a bridge without BridgeBehavior builds");
        let bridge = (0..list.objects.len())
            .find(|&o| {
                o != dozer
                    && ctx.things.templates[list.objects[o].template]
                        .name
                        .eq_ignore_ascii_case(b"TestBridge")
            })
            .expect("the constructed bridge");
        let bridge_id = list.objects[bridge].id;
        let task = dozer_state(list, dozer)
            .build_task
            .as_ref()
            .expect("the dozer keeps the ordinary build task");
        assert_eq!(task.target, bridge_id);
        assert_ne!(
            list.objects[bridge].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0
        );

        for _ in 0..2000 {
            update(list, ctx);
            if list.objects[bridge].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                break;
            }
        }
        assert_eq!(
            list.objects[bridge].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0,
            "the dozer finishes the bridge like any structure"
        );
        assert_eq!(
            list.objects[bridge].construction_percent,
            CONSTRUCTION_COMPLETE
        );
    });
}

#[test]
fn building_a_bridge_goes_to_its_nearest_tower() {
    with_game(|list, ctx, team| {
        let bridge = spawn(
            list,
            ctx,
            b"TestBridgeWithBehavior",
            team,
            [100.0, 100.0, 0.0],
        );
        let near = spawn(list, ctx, b"TestBridgeTower", team, [60.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"TestBridgeTower", team, [200.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [30.0, 100.0, 0.0]);
        link_towers(list, bridge, &[near, far]);
        list.objects[bridge].status |= OBJECT_STATUS_UNDER_CONSTRUCTION;
        list.objects[bridge].builder = list.objects[dozer].id;
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].build_list.push(BuildListInfo {
            building_name: b"Bridge".to_vec(),
            template_name: b"TestBridgeWithBehavior".to_vec(),
            location: [100.0, 100.0, 0.0],
            num_rebuilds: 1,
            health: 100,
            ..BuildListInfo::default()
        });
        ctx.players.players[owner]
            .build_list
            .last_mut()
            .unwrap()
            .object_id = list.objects[bridge].id;
        let ai = ctx.players.players[owner].ai.as_mut().unwrap();
        ai.ready_to_build_structure = true;
        ai.build_delay = 0;

        // `processBaseBuilding` resumes the under-construction bridge;
        // `newTask(DOZER_TASK_BUILD, bridge)` redirects to the nearest
        // tower and makes it the builder.
        update(list, ctx);

        let task = dozer_state(list, dozer)
            .build_task
            .clone()
            .expect("the bridge's tower gets the build task");
        assert_eq!(task.target, list.objects[near].id);
        assert_ne!(task.target, list.objects[far].id);
        assert_eq!(list.objects[near].builder, list.objects[dozer].id);
        assert_eq!(list.objects[far].builder, INVALID_ID);
        assert_eq!(
            task.dock_start, task.dock_action,
            "the action dock is the found spot"
        );
        let end_distance = ((task.dock_end[0] - task.dock_start[0]).powi(2)
            + (task.dock_end[1] - task.dock_start[1]).powi(2))
        .sqrt();
        assert!(
            (end_distance - 5.0 * PATHFIND_CELL_SIZE_F).abs() < 0.01,
            "the end dock is five cells away, {end_distance}"
        );
    });
}

#[test]
fn a_bridge_without_a_reachable_tower_starts_no_build_task() {
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;

        // A BridgeBehavior bridge made by `construct` has no tower links
        // yet; `findGoodBuildOrRepairPositionAndTarget` finds none and
        // `newTask` starts nothing, without the old Unsupported error.
        do_command_button_at_position(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructBridgeWithBehavior"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .expect("a towerless bridge is not an Unsupported stop");
        let bridge = (0..list.objects.len())
            .find(|&o| {
                o != dozer
                    && ctx.things.templates[list.objects[o].template]
                        .name
                        .eq_ignore_ascii_case(b"TestBridgeWithBehavior")
            })
            .expect("the constructed bridge");
        assert_eq!(dozer_state(list, dozer).build_task, None);
        assert_ne!(
            list.objects[bridge].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0,
            "no task means nothing is built"
        );
        update(list, ctx);
    });
}

#[test]
fn repair_structure_queues_a_damaged_structure_once_within_capacity() {
    with_game(|list, ctx, team| {
        let first = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Damaged", team, [200.0, 100.0, 0.0]);
        let third = spawn(list, ctx, b"Damaged", team, [300.0, 100.0, 0.0]);
        let pristine = spawn(list, ctx, b"TestBridge", team, [400.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, first);

        repair_structure(list, ctx, owner, INVALID_ID);
        repair_structure(list, ctx, owner, list.objects[pristine].id);
        assert!(
            ctx.players.players[owner]
                .ai
                .as_ref()
                .unwrap()
                .structures_to_repair
                .is_empty(),
            "a missing id and a pristine body are ignored"
        );

        queue_repair(list, ctx, owner, first);
        queue_repair(list, ctx, owner, first);
        queue_repair(list, ctx, owner, second);
        let queued = &ctx.players.players[owner]
            .ai
            .as_ref()
            .unwrap()
            .structures_to_repair;
        assert_eq!(
            queued,
            &[list.objects[first].id, list.objects[second].id],
            "a duplicate is ignored and the second entry joins once"
        );

        queue_repair(list, ctx, owner, third);
        assert_eq!(
            ctx.players.players[owner]
                .ai
                .as_ref()
                .unwrap()
                .structures_to_repair
                .len(),
            MAX_STRUCTURES_TO_REPAIR,
            "the third request is ignored while the queue is full"
        );
    });
}

#[test]
fn a_queued_bridge_is_retried_but_retail_still_refuses_its_repair() {
    with_game(|list, ctx, team| {
        let bridge = spawn(list, ctx, b"TestBridge", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, bridge);
        // `TestBridge` starts at full health; damage it so `repairStructure`
        // queues it. `attempt_damage` is the body's ordinary path.
        oxide_hour_logic::body::attempt_damage(
            list,
            ctx,
            bridge,
            &oxide_hour_logic::body::DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: Some(dozer),
                amount: 60.0,
                kill: false,
                status_type: 0,
            },
        )
        .unwrap();
        assert_eq!(health(&list.objects[bridge]), 40.0);
        queue_repair(list, ctx, owner, bridge);

        // The first pass takes the dozer and issues `aiRepair`; retail's
        // `canRepairObject` rejects the bridge, but the queue records the
        // dozer and its attempt.
        update(list, ctx);
        let d = dozer_state(list, dozer);
        assert_eq!(d.repair_task, None, "retail rejects BRIDGE targets");
        assert_eq!(health(&list.objects[bridge]), 40.0);
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert_eq!(ai.repair_dozer, list.objects[dozer].id);
        assert!(ai.dozer_is_repairing);
        assert_eq!(ai.structures_to_repair, vec![list.objects[bridge].id]);

        // The second check comes a second later and retries; nothing panics
        // and the bridge stays refused.
        for _ in 0..31 {
            update(list, ctx);
        }
        assert_eq!(dozer_state(list, dozer).repair_task, None);
        assert_eq!(health(&list.objects[bridge]), 40.0);
        assert_eq!(
            ctx.players.players[owner]
                .ai
                .as_ref()
                .unwrap()
                .structures_to_repair,
            vec![list.objects[bridge].id]
        );
    });
}

#[test]
fn a_queued_damaged_structure_is_repaired_then_the_dozer_goes_home() {
    with_game(|list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, damaged);
        let origin = list.objects[dozer].position;
        queue_repair(list, ctx, owner, damaged);

        for _ in 0..600 {
            update(list, ctx);
            if ctx.players.players[owner]
                .ai
                .as_ref()
                .unwrap()
                .structures_to_repair
                .is_empty()
            {
                break;
            }
        }
        assert_eq!(health(&list.objects[damaged]), 100.0);
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert!(ai.structures_to_repair.is_empty());
        assert!(!ai.dozer_is_repairing);
        assert_eq!(dozer_state(list, dozer).repair_task, None);
        // No base center was set, so the dozer's home is where it stood
        // when the queue took it, and the completion pass orders a move
        // there (`reference/ea-AIPlayer.cpp:2388-2400`).
        assert_eq!(ai.repair_dozer_origin, origin);
        let module = dozer_module(list, dozer);
        let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = state.machine.as_ref().expect("the dozer's machine");
        assert!(
            (machine.goal_position[0] - origin[0]).abs() < 0.001
                && (machine.goal_position[1] - origin[1]).abs() < 0.001,
            "the dozer goes home to {:?}, goal {:?}",
            origin,
            machine.goal_position
        );
    });
}

#[test]
fn a_queued_repair_queues_a_dozer_when_the_only_one_is_building() {
    with_game(|list, ctx, team| {
        let factory = spawn(list, ctx, b"Barracks", team, [500.0, 300.0, 0.0]);
        list.objects[factory].command_set_override = b"BarracksSet".to_vec();
        let dozer = spawn(list, ctx, b"Dozer", team, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.players.players[owner]
            .build_list
            .push(build_entry(b"Barracks", [500.0, 300.0, 0.0]));
        ctx.players.players[owner]
            .build_list
            .last_mut()
            .unwrap()
            .object_id = list.objects[factory].id;

        // The dozer is already building a bridge, so `find_dozer` skips it
        // and returns none without queueing; `updateBridgeRepair` queues a
        // dozer itself (`reference/ea-AIPlayer.cpp:2350-2360`).
        do_command_button_at_position(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructBridge"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .expect("a bridge without BridgeBehavior builds");
        assert!(dozer_state(list, dozer).build_task.is_some());
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        queue_repair(list, ctx, owner, damaged);

        update(list, ctx);

        let dozer_template = ctx.things.find_index(b"Dozer").expect("the dozer template");
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert!(ai.dozer_queued_for_repair);
        assert_eq!(ai.repair_dozer, INVALID_ID);
        assert!(
            ai.team_build_queue
                .iter()
                .flat_map(|team| &team.work_orders)
                .any(|order| order.thing == dozer_template),
            "a replacement dozer is queued even though one is building"
        );
        assert_eq!(dozer_state(list, dozer).repair_task, None);
    });
}

#[test]
fn find_dozer_leaves_the_reserved_repair_dozer_for_the_bridge_queue() {
    with_game(|list, ctx, team| {
        let factory = spawn(list, ctx, b"Barracks", team, [500.0, 300.0, 0.0]);
        list.objects[factory].command_set_override = b"BarracksSet".to_vec();
        let reserved = spawn(list, ctx, b"Dozer", team, [40.0, 100.0, 0.0]);
        let other = spawn(list, ctx, b"Dozer", team, [500.0, 100.0, 0.0]);
        let bridge = spawn(list, ctx, b"TestBridge", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, reserved);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.players.players[owner]
            .build_list
            .push(build_entry(b"Barracks", [500.0, 300.0, 0.0]));
        ctx.players.players[owner]
            .build_list
            .last_mut()
            .unwrap()
            .object_id = list.objects[factory].id;
        oxide_hour_logic::body::attempt_damage(
            list,
            ctx,
            bridge,
            &oxide_hour_logic::body::DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: Some(other),
                amount: 60.0,
                kill: false,
                status_type: 0,
            },
        )
        .unwrap();
        queue_repair(list, ctx, owner, bridge);

        // The first pass reserves the closest idle dozer; the bridge-kind
        // target is refused, so it stays idle and reserved.
        update(list, ctx);
        let reserved_id = list.objects[reserved].id;
        assert_eq!(
            ctx.players.players[owner].ai.as_ref().unwrap().repair_dozer,
            reserved_id
        );
        assert_eq!(dozer_state(list, reserved).repair_task, None);

        // A new build entry now asks for a dozer. `findDozer` must skip the
        // reserved one before it counts as available
        // (`reference/ea-AIPlayer.cpp:3245-3260`), so the far dozer goes.
        ctx.players.players[owner]
            .build_list
            .push(build_entry(b"Outpost", [150.0, 100.0, 0.0]));
        let ai = ctx.players.players[owner].ai.as_mut().unwrap();
        ai.ready_to_build_structure = true;
        ai.build_delay = 0;
        update(list, ctx);

        let outpost = object_of_template(list, ctx, b"Outpost").expect("the outpost");
        assert_eq!(list.objects[outpost].builder, list.objects[other].id);
        assert_eq!(list.objects[outpost].producer, list.objects[other].id);
        assert_eq!(
            dozer_state(list, reserved).build_task,
            None,
            "the reserved repair dozer is not stolen"
        );
        assert_eq!(
            ctx.players.players[owner].ai.as_ref().unwrap().repair_dozer,
            reserved_id
        );
    });
}

#[test]
fn a_queued_repair_waits_and_a_plain_produced_dozer_does_not_reserve_it() {
    with_game(|list, ctx, team| {
        let factory = spawn(list, ctx, b"Barracks", team, [500.0, 300.0, 0.0]);
        list.objects[factory].command_set_override = b"BarracksSet".to_vec();
        let builder = spawn(list, ctx, b"Dozer", team, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, builder);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.players.players[owner]
            .build_list
            .push(build_entry(b"Barracks", [500.0, 300.0, 0.0]));
        ctx.players.players[owner]
            .build_list
            .last_mut()
            .unwrap()
            .object_id = list.objects[factory].id;
        do_command_button_at_position(
            list,
            ctx,
            builder,
            button(ctx, b"Command_ConstructBridge"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .expect("a bridge without BridgeBehavior builds");
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        queue_repair(list, ctx, owner, damaged);

        // The only dozer is building, so the queue trains a replacement.
        update(list, ctx);
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert!(ai.dozer_queued_for_repair);
        assert_eq!(ai.repair_dozer, INVALID_ID);

        // While waiting, the timer may run again, but it must not take the
        // now-idle builder (`reference/ea-AIPlayer.cpp:2344-2349`).
        ctx.players.players[owner].ai.as_mut().unwrap().bridge_timer = 0;
        update(list, ctx);
        assert_eq!(
            ctx.players.players[owner].ai.as_ref().unwrap().repair_dozer,
            INVALID_ID,
            "we're waiting for the queued dozer"
        );
        assert_eq!(dozer_state(list, builder).repair_task, None);

        // A plain Dozer has no `SupplyTruckAIUpdate`, so retail's
        // uninitialized `supplyTruck` keeps the port's TRUE value: it takes
        // NEITHER the repair handoff NOR the build-delay reset
        // (`reference/ea-AIPlayer.cpp:1051`, `1123-1131`).
        let dozer_template = ctx.things.find_index(b"Dozer").expect("the dozer template");
        let dozer_count = |list: &ObjectList| {
            (0..list.objects.len())
                .filter(|&o| {
                    list.objects[o].template == dozer_template && list.objects[o].id != INVALID_ID
                })
                .count()
        };
        let before = dozer_count(list);
        let mut produced = None;
        for _ in 0..600 {
            update(list, ctx);
            if dozer_count(list) > before {
                produced = (0..list.objects.len()).find(|&o| {
                    list.objects[o].template == dozer_template && o != builder && list.is_live(o)
                });
                break;
            }
        }
        let produced = produced.expect("the trained dozer");
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert_eq!(ai.repair_dozer, INVALID_ID);
        assert!(ai.dozer_queued_for_repair);
        assert_eq!(dozer_state(list, produced).repair_task, None);
        assert_eq!(dozer_state(list, builder).repair_task, None);
        assert_eq!(health(&list.objects[damaged]), 40.0);
        assert_eq!(
            ai.structures_to_repair,
            vec![list.objects[damaged].id],
            "the queued structure still waits"
        );

        // The wait still guards the next bridge check: neither idle dozer is
        // grabbed while `dozer_queued_for_repair` is set.
        ctx.players.players[owner].ai.as_mut().unwrap().bridge_timer = 0;
        update(list, ctx);
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert!(ai.dozer_queued_for_repair);
        assert_eq!(ai.repair_dozer, INVALID_ID);
        assert_eq!(dozer_state(list, builder).repair_task, None);
        assert_eq!(dozer_state(list, produced).repair_task, None);
        assert_eq!(health(&list.objects[damaged]), 40.0);
    });
}

#[test]
fn producing_a_worker_reserves_it_or_restarts_base_building() {
    with_game(|list, ctx, team| {
        let factory = spawn(list, ctx, b"Barracks", team, [500.0, 300.0, 0.0]);
        list.objects[factory].command_set_override = b"BarracksSet".to_vec();
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 300.0, 0.0]);
        let worker = spawn(list, ctx, b"Worker", team, [200.0, 300.0, 0.0]);
        let other_worker = spawn(list, ctx, b"Worker", team, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        let factory_id = list.objects[factory].id;
        let dozer_template = ctx.things.find_index(b"Dozer").expect("the dozer template");
        let worker_template = ctx
            .things
            .find_index(b"Worker")
            .expect("the worker template");
        let default_team = ctx.players.players[owner]
            .default_team
            .expect("the computer's team");
        let order = |factory: u32, thing: usize| WorkOrder {
            thing,
            factory,
            num_required: 1,
            required: true,
            ..WorkOrder::default()
        };
        {
            let ai = ctx.players.players[owner].ai.as_mut().unwrap();
            ai.team_build_queue.push(TeamInQueue {
                work_orders: vec![
                    order(factory_id, dozer_template),
                    order(factory_id, worker_template),
                    order(factory_id, worker_template),
                ],
                priority_build: true,
                frame_started: ctx.frame,
                team: default_team,
                ..TeamInQueue::default()
            });
        }

        // A dozer without a supply-truck interface is not a supply truck:
        // retail leaves `supplyTruck` uninitialized, which the port models
        // as TRUE, so it neither reserves nor resets anything.
        {
            let ai = ctx.players.players[owner].ai.as_mut().unwrap();
            ai.dozer_queued_for_repair = true;
            ai.repair_dozer = INVALID_ID;
            ai.build_delay = 77;
            ai.structure_timer = 88;
        }
        on_unit_produced(list, ctx, owner, factory, dozer).unwrap();
        {
            let ai = ctx.players.players[owner].ai.as_ref().unwrap();
            assert_eq!(ai.repair_dozer, INVALID_ID);
            assert!(ai.dozer_queued_for_repair);
            assert_eq!((ai.build_delay, ai.structure_timer), (77, 88));
        }

        // A worker has a supply-truck AI and this order is not a resource
        // gatherer, so `!supplyTruck` takes the repair handoff and leaves
        // the build timers alone.
        {
            let ai = ctx.players.players[owner].ai.as_mut().unwrap();
            ai.dozer_queued_for_repair = true;
            ai.repair_dozer = INVALID_ID;
            ai.build_delay = 55;
            ai.structure_timer = 66;
        }
        on_unit_produced(list, ctx, owner, factory, worker).unwrap();
        {
            let ai = ctx.players.players[owner].ai.as_ref().unwrap();
            assert_eq!(ai.repair_dozer, list.objects[worker].id);
            assert!(!ai.dozer_queued_for_repair);
            assert_eq!((ai.build_delay, ai.structure_timer), (55, 66));
        }

        // A worker with no repair waiting restarts base building instead.
        {
            let ai = ctx.players.players[owner].ai.as_mut().unwrap();
            ai.dozer_queued_for_repair = false;
            ai.repair_dozer = INVALID_ID;
            ai.build_delay = 123;
            ai.structure_timer = 456;
        }
        on_unit_produced(list, ctx, owner, factory, other_worker).unwrap();
        let ai = ctx.players.players[owner].ai.as_ref().unwrap();
        assert_eq!(ai.repair_dozer, INVALID_ID);
        assert!(!ai.dozer_queued_for_repair);
        assert_eq!((ai.build_delay, ai.structure_timer), (0, 1));
    });
}
