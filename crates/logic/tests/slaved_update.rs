// `SlavedUpdate`: the live-master path of a drone or stinger soldier.
// The values below come from the planner's original-derived drone data and
// the stock empty stinger block; the objects go through the real INI and
// object lifecycle.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind::{self, ai_module};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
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
Object AmericaVehicleBattleDrone
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
    GuardMaxRange = 35
    GuardWanderRange = 35
    AttackRange = 75
    AttackWanderRange = 10
    ScoutRange = 75
    ScoutWanderRange = 10
    RepairRange = 8
    RepairMinAltitude = 18.0
    RepairMaxAltitude = 24.0
    RepairRatePerSecond = 10.0
    RepairWhenBelowHealth% = 60
    RepairMinReadyTime = 0
    RepairMaxReadyTime = 0
    RepairMinWeldTime = 1000
    RepairMaxWeldTime = 1000
    StayOnSameLayerAsMaster = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object AmericaVehicleScoutDrone
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
    GuardMaxRange = 35
    GuardWanderRange = 35
    AttackRange = 75
    AttackWanderRange = 0
    ScoutRange = 75
    ScoutWanderRange = 0
    DistToTargetToGrantRangeBonus = 20
    StayOnSameLayerAsMaster = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object GLAInfantryStingerSoldier
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object StingerSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = GLAInfantryStingerSoldier
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 10
End
Object Master
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object Victim
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    // Past the idle state's frame-0/1 cell-centre placement, so the
    // objects keep the positions the tests put them at.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn slaved_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Slaved { .. }))
        .expect("a SlavedUpdate")
}

fn enslave(list: &mut ObjectList, slave: usize, master: usize) {
    let module = slaved_module(list, slave);
    let master_id = list.objects[master].id;
    let ModuleState::Slaved { slaver, .. } = &mut list.objects[slave].modules[module].state else {
        unreachable!("a SlavedUpdate module");
    };
    *slaver = master_id;
    list.objects[slave].status |= 1 << 4;
}

fn set_health(list: &mut ObjectList, object: usize, health: f32) {
    let module = list.objects[object].body.expect("a body");
    let ModuleState::ActiveBody(body) = &mut list.objects[object].modules[module].state else {
        unreachable!("an active body");
    };
    body.current_health = health;
}

fn set_repair(
    list: &mut ObjectList,
    object: usize,
    repair_state: i32,
    repairing: bool,
    frames_to_wait: i32,
) {
    let module = slaved_module(list, object);
    let ModuleState::Slaved {
        repair_state: state,
        repairing: is_repairing,
        frames_to_wait: frames,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a SlavedUpdate module");
    };
    *state = repair_state;
    *is_repairing = repairing;
    *frames = frames_to_wait;
}

fn set_current_victim(list: &mut ObjectList, object: usize, victim: ObjectId) {
    let module = ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.current_victim = victim;
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    let module = ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_ref().expect("a machine")
}

fn current_victim(list: &ObjectList, object: usize) -> ObjectId {
    let module = ai_module(list, object).expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.current_victim,
        _ => unreachable!("an AI module"),
    }
}

fn slaved_guard_offset(list: &ObjectList, object: usize) -> [f32; 3] {
    let module = slaved_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Slaved {
            guard_point_offset, ..
        } => *guard_point_offset,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn repair_state(list: &ObjectList, object: usize) -> (i32, bool) {
    let module = slaved_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Slaved {
            repair_state,
            repairing,
            ..
        } => (*repair_state, *repairing),
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn ai_path_last(list: &ObjectList, object: usize) -> Option<[f32; 3]> {
    let module = ai_module(list, object).expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai
            .path
            .as_ref()
            .and_then(|path| path.last().map(|last| path.nodes[last].position)),
        _ => unreachable!("an AI module"),
    }
}

/// Seed the master's pathfinder path (`m_path`), which the empty test map
/// cannot produce: it has no terrain boundary to path within. What the
/// scout branch consumes is exactly this state.
fn set_ai_path(list: &mut ObjectList, object: usize, destination: [f32; 3]) {
    let module = ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let mut path = iron_dunes_logic::pathfind::path::Path::default();
    path.prepend_node(destination, 0);
    ai.path = Some(path);
}

#[test]
fn a_battle_drone_flies_to_a_wounded_master_at_a_repair_altitude() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [120.0, 100.0, 7.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            team,
            [100.0, 100.0, 0.0],
        );
        enslave(list, drone, master);
        set_health(list, master, 50.0);

        update_objects(list, ctx).unwrap();

        let machine = machine(list, drone);
        assert!(
            matches!(machine.state, AiStateId::MoveTo(_)),
            "the drone is moving: {:?}",
            machine.state
        );
        assert_eq!(machine.goal_position[0], 120.0);
        assert_eq!(machine.goal_position[1], 100.0);
        assert!(
            (25.0..=31.0).contains(&machine.goal_position[2]),
            "master z 7 plus 18..24, got {}",
            machine.goal_position[2]
        );
    });
}

#[test]
fn a_battle_drone_welds_its_master_ten_health_per_second() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            team,
            [110.0, 100.0, 0.0],
        );
        enslave(list, drone, master);
        set_health(list, master, 50.0);
        set_repair(list, drone, 6, true, 10);
        assert_eq!(repair_state(list, drone), (6, true));

        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(repair_state(list, drone), (6, true));
        let healed = body::health(&list.objects[master]);
        assert!(
            (healed - 51.0).abs() < 1e-4,
            "three welds of 10/30, got {healed}"
        );

        // A master just below full health still reaches the repair path,
        // and three more welds leave it clamped at its maximum.
        set_health(list, master, 99.9);
        set_repair(list, drone, 6, true, 10);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let full = body::health(&list.objects[master]);
        assert!(
            (full - 100.0).abs() < 1e-4,
            "clamped at the maximum: {full}"
        );
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let still_full = body::health(&list.objects[master]);
        assert!(
            (still_full - 100.0).abs() < 1e-4,
            "health above its maximum: {still_full}"
        );
    });
}

#[test]
fn a_battle_drone_unpacks_and_welds_through_the_arm_states() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [105.0, 105.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            team,
            [112.0, 105.0, 0.0],
        );
        enslave(list, drone, master);
        set_health(list, master, 50.0);

        // Unpack, ready, extend, then weld: the arm's own states, not a
        // state forced by the test.
        let mut welded = false;
        for _ in 0..40 {
            update_objects(list, ctx).unwrap();
            if repair_state(list, drone) == (6, true) {
                welded = true;
                break;
            }
        }
        assert!(welded, "the arm reached WELDING");

        let before = body::health(&list.objects[master]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let after = body::health(&list.objects[master]);
        assert!(
            (after - (before + 1.0)).abs() < 1e-4,
            "three more welds, {before} -> {after}"
        );
        assert_eq!(repair_state(list, drone), (6, true));
    });
}

#[test]
fn a_scout_drone_flies_to_the_closest_attack_position() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", team, [200.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleScoutDrone",
            team,
            [100.0, 100.0, 0.0],
        );
        enslave(list, drone, master);
        set_current_victim(list, master, list.objects[victim].id);

        update_objects(list, ctx).unwrap();

        let machine = machine(list, drone);
        assert!(
            matches!(machine.state, AiStateId::MoveTo(_)),
            "the drone is moving: {:?}",
            machine.state
        );
        // Master plus the unit vector to the victim times AttackRange 75.
        assert!((machine.goal_position[0] - 175.0).abs() < 1e-4);
        assert!((machine.goal_position[1] - 100.0).abs() < 1e-4);
        assert!((machine.goal_position[2] - 0.0).abs() < 1e-4);
    });
}

#[test]
fn a_slave_scouts_its_masters_far_path_destination() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleScoutDrone",
            team,
            [100.0, 100.0, 0.0],
        );
        enslave(list, drone, master);

        // The master's path destination is farther than GuardMaxRange / 2
        // (17.5) from it.
        set_ai_path(list, master, [400.0, 100.0, 0.0]);
        // The slave first acts on its seventh frame.
        for _ in 0..8 {
            update_objects(list, ctx).unwrap();
        }

        let destination = ai_path_last(list, master).expect("the master's path");
        assert!(
            destination[0] > 300.0,
            "the master's path goes far: {destination:?}"
        );
        let master_position = list.objects[master].position;
        let vector = [
            destination[0] - master_position[0],
            destination[1] - master_position[1],
            destination[2] - master_position[2],
        ];
        let length = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
        let expected = [
            master_position[0] + vector[0] / length * 75.0,
            master_position[1] + vector[1] / length * 75.0,
            master_position[2] + vector[2] / length * 75.0,
        ];
        let machine = machine(list, drone);
        assert!(
            matches!(machine.state, AiStateId::MoveTo(_)),
            "the drone is moving: {:?}",
            machine.state
        );
        // The scout position is ScoutRange 75 from the master, toward its
        // destination.
        for axis in 0..3 {
            assert!(
                (machine.goal_position[axis] - expected[axis]).abs() < 0.01,
                "axis {axis}: goal {:?}, expected {expected:?}",
                machine.goal_position
            );
        }
    });
}

#[test]
fn a_scout_drone_grants_and_then_loses_drone_spotting() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", team, [200.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleScoutDrone",
            team,
            [185.0, 100.0, 0.0],
        );
        enslave(list, drone, master);
        set_current_victim(list, master, list.objects[victim].id);

        update_objects(list, ctx).unwrap();
        assert_ne!(
            list.objects[master].weapon_bonus_condition & (1 << 6),
            0,
            "the master has the spotting bonus within 20 of the victim"
        );

        // The bonus is cleared at the start of the next update, before the
        // victim is looked at again; with no victim it is not granted back.
        set_current_victim(list, master, iron_dunes_logic::object::INVALID_ID);
        // The spotting clear is before the master check, after the
        // seventh-frame gate.
        for _ in 0..8 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(
            list.objects[master].weapon_bonus_condition & (1 << 6),
            0,
            "the spotting bonus was cleared"
        );
        assert_eq!(
            current_victim(list, master),
            iron_dunes_logic::object::INVALID_ID
        );
    });
}

#[test]
fn a_slave_out_of_guard_range_moves_to_its_pinned_point_at_the_masters_height() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        // A nonzero master z: the pinned point keeps it, only the guard
        // point offset's z is the ground height (EA SlavedUpdate.cpp:263-266).
        let master = spawn(list, ctx, b"Master", team, [105.0, 105.0, 7.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            team,
            [200.0, 105.0, 3.0],
        );
        enslave(list, drone, master);

        update_objects(list, ctx).unwrap();

        let master_position = list.objects[master].position;
        let offset = slaved_guard_offset(list, drone);
        assert!(
            (offset[0].hypot(offset[1]) - 35.0).abs() < 1e-3,
            "the guard wander is GuardMaxRange: {offset:?}"
        );
        let machine = machine(list, drone);
        assert!(matches!(machine.state, AiStateId::MoveTo(_)));
        assert!((machine.goal_position[0] - (master_position[0] + offset[0])).abs() < 1e-3);
        assert!((machine.goal_position[1] - (master_position[1] + offset[1])).abs() < 1e-3);
        assert!(
            (machine.goal_position[2] - 7.0).abs() < 1e-3,
            "the pinned point keeps the master's z, got {}",
            machine.goal_position[2]
        );
        assert!(
            (offset[2] - 0.0).abs() < 1e-3,
            "the guard point offset's z is the ground height: {offset:?}"
        );
    });
}

#[test]
fn a_slave_whose_destroyed_master_is_gone_is_disabled_and_idled() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            team,
            [120.0, 100.0, 0.0],
        );
        enslave(list, drone, master);
        let ai = ai_module(list, drone).unwrap();
        iron_dunes_logic::ai::moving::ai_move_to_position(
            list,
            ctx,
            drone,
            ai,
            [200.0, 200.0, 0.0],
            iron_dunes_logic::module::CommandSource::Ai,
        )
        .unwrap();
        assert!(!machine(list, drone).state.eq(&AiStateId::Idle));

        destroy_object(list, ctx, master).unwrap();
        // The destroy list clears the master at the end of this frame; the
        // slave next looks at it on its seventh frame.
        for _ in 0..8 {
            update_objects(list, ctx).unwrap();
        }

        assert_ne!(list.objects[drone].disabled_mask & (1 << 5), 0);
        assert_eq!(list.objects[drone].status & (1 << 4), 0);
        let ai = ai_module(list, drone).unwrap();
        let ModuleState::Ai(state) = &list.objects[drone].modules[ai].state else {
            unreachable!("an AI module");
        };
        assert!(state.is_idle());
    });
}

#[test]
fn a_slave_of_an_unmanned_master_stops_its_effects() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            team,
            [120.0, 100.0, 0.0],
        );
        enslave(list, drone, master);
        list.objects[master].disabled_mask |= 1 << 5;
        list.objects[master].disabled_till_frame[5] = 0x3fff_ffff;

        update_objects(list, ctx).unwrap();

        assert_ne!(list.objects[drone].disabled_mask & (1 << 5), 0);
        assert_eq!(list.objects[drone].status & (1 << 4), 0);
        let ai = ai_module(list, drone).unwrap();
        let ModuleState::Ai(state) = &list.objects[drone].modules[ai].state else {
            unreachable!("an AI module");
        };
        assert!(state.is_idle());
    });
}

#[test]
fn a_slave_of_an_enemy_master_defects_to_its_team() {
    with_game(|list, ctx, human, computer| {
        let master_team = ctx.players.players[human].default_team.unwrap();
        let slave_team = ctx.players.players[computer].default_team.unwrap();
        assert_ne!(master_team, slave_team);
        let master = spawn(list, ctx, b"Master", master_team, [100.0, 100.0, 0.0]);
        let drone = spawn(
            list,
            ctx,
            b"AmericaVehicleBattleDrone",
            slave_team,
            [120.0, 100.0, 0.0],
        );
        enslave(list, drone, master);

        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[drone].team, master_team);
    });
}

#[test]
fn an_all_zero_stinger_soldier_still_pins_its_guard_point() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let _site = spawn(list, ctx, b"StingerSite", team, [100.0, 100.0, 0.0]);

        let mut stinger = None;
        for _ in 0..40 {
            update_objects(list, ctx).unwrap();
            if let Some(found) = (0..list.objects.len()).find(|&o| {
                list.is_live(o)
                    && ctx.things.templates[list.objects[o].template]
                        .name
                        .as_slice()
                        == b"GLAInfantryStingerSoldier"
            }) {
                stinger = Some(found);
                break;
            }
        }
        let stinger = stinger.expect("the site spawned its soldier");
        let module = slaved_module(list, stinger);
        let ModuleState::Slaved {
            guard_point_offset, ..
        } = &mut list.objects[stinger].modules[module].state
        else {
            unreachable!("a SlavedUpdate module");
        };
        guard_point_offset[0] = 3.0;
        guard_point_offset[1] = 4.0;
        guard_point_offset[2] = 99.0;

        // The all-zero block has no guard range: it only refreshes the
        // pinned point's height, every seventh frame, and returns Ok.
        for _ in 0..8 {
            update_objects(list, ctx).unwrap();
        }
        let offset = slaved_guard_offset(list, stinger);
        assert_eq!(&offset[..2], &[3.0, 4.0]);
        assert_eq!(offset[2], 0.0);
        assert!(list.objects[stinger]
            .modules
            .iter()
            .any(|m| matches!(m.state, ModuleState::Slaved { .. })));
    });
}
