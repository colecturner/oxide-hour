// A guard state whose exit conditions are already met does not enter its
// attack: `AIAttackState::onEnter` checks `m_attackParameters->shouldExit`
// before it builds the attack machine or asks for a path
// (`reference/ea-AIStates.cpp:5504-5507`). `AIGuardInnerState::onEnter`
// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGuard.cpp:410-421`)
// gives the attack the radius around the guarded position, which for an area
// guard is `(0,0,0)` while the target was found around the area's center; so
// the inner state goes straight on to the outer one. The outer attack then
// asks for its attack path once, and the old path and its `POSITION_ON_PATH`
// goal keep the unit moving while the search is queued
// (`reference/ea-AIUpdate.cpp:526-546`, `reference/ea-AIStates.cpp:1877`).
// A first attack that already passes the exit check would ask for that path
// itself and make the outer attack's request a "too soon" one, which clears
// the locomotor goal and waits two seconds.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::guard::ai_guard;
use iron_dunes_logic::ai::hunt::ai_hunt;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiStateId, CommandSource, GuardMode, GuardStage, GuardState, GuardTarget, LocomotorGoalType,
    ModuleState,
};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::pathfind::path::Path;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 300
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Victim
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    // The guard searches the area for a target, but the inner state's exit
    // radius is measured from the guarded position (the origin for an area
    // guard). Put the target between the inner and outer ranges.
    data.ai_data.guard_inner_modifier_ai = 0.5;
    data.ai_data.guard_inner_modifier_human = 0.5;
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.guard_outer_modifier_human = 2.0;
    data.ai_data.guard_enemy_scan_rate = 1;
    data.ai_data.guard_enemy_return_scan_rate = 0;
    data.ai_data.guard_chase_unit_frames = 1000;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    // A 200 by 200 guard area around (250, 100). `getRadius` is the game's
    // half-width/half-sum-of-y formula, about 141.
    let triggers = [PolygonTrigger {
        trigger_name: b"GuardArea".to_vec(),
        points: vec![[150, 0, 0], [350, 0, 0], [350, 200, 0], [150, 200, 0]],
        ..PolygonTrigger::default()
    }];
    let terrain = Terrain::new(&height_map, &triggers, false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let own = players.players[0].default_team.expect("a team");
    let theirs = players.players[1].default_team.expect("a team");
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 100,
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
    f(&mut list, &mut ctx, own, theirs);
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
    iron_dunes_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai(list: &ObjectList, object: usize, module: usize) -> &iron_dunes_logic::module::AiState {
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn guard_of(list: &ObjectList, object: usize, module: usize) -> Option<GuardState> {
    match &ai(list, object, module).machine.as_ref()?.state {
        AiStateId::Guard(guard) => Some((**guard).clone()),
        _ => None,
    }
}

#[test]
fn an_already_failed_inner_guard_does_not_request_a_second_attack_path() {
    with_game(|list, ctx, own, theirs| {
        ctx.players.players[0]
            .relations
            .insert(1, Relationship::Enemies);
        ctx.players.players[1]
            .relations
            .insert(0, Relationship::Enemies);
        // The victim is inside the guard area (90 from its center) but far
        // outside the inner guard range (150 around the guarded position,
        // the origin).
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [340.0, 100.0, 0.0]);
        let victim_id = list.objects[victim].id;
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, shooter).expect("an AI module");

        // The unit already moves along a path; its goal is that path, not a
        // freshly requested one. The path is old enough for a new request to
        // be queued rather than deferred.
        let mut path = Path::default();
        path.prepend_node([100.0, 100.0, 0.0], iron_dunes_logic::object::LAYER_GROUND);
        path.append_node(
            path.last().expect("a node"),
            [100.0, 300.0, 0.0],
            iron_dunes_logic::object::LAYER_GROUND,
        );
        {
            let ModuleState::Ai(state) = &mut list.objects[shooter].modules[module].state else {
                unreachable!("an AI module")
            };
            state.path = Some(path);
            state.path_timestamp = 50;
            state.is_attack_path = false;
            state.waiting_for_path = false;
            state.queue_for_path_frame = 0;
            state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        }

        ai_guard(
            list,
            ctx,
            shooter,
            module,
            GuardTarget::Area(0),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();

        // The first update lets the newly made modules wake; the return
        // stage's own move is not the subject here. Age the path again so
        // the outer attack's request is queued rather than deferred.
        update_objects(list, ctx).unwrap();
        let mut aged = Path::default();
        aged.prepend_node([100.0, 100.0, 0.0], iron_dunes_logic::object::LAYER_GROUND);
        aged.append_node(
            aged.last().expect("a node"),
            [100.0, 300.0, 0.0],
            iron_dunes_logic::object::LAYER_GROUND,
        );
        {
            let ModuleState::Ai(state) = &mut list.objects[shooter].modules[module].state else {
                unreachable!("an AI module")
            };
            state.path = Some(aged);
            state.path_timestamp = 50;
            state.is_attack_path = false;
            state.waiting_for_path = false;
            state.queue_for_path_frame = 0;
            state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        }

        // The return scan finds the victim. The inner state's attack fails
        // at once (its radius is around the origin), so the guard reaches the
        // outer state and only that attack asks for a path.
        update_objects(list, ctx).unwrap();
        let guard = guard_of(list, shooter, module).expect("a guard");
        assert_eq!(guard.stage, GuardStage::Outer);
        assert_eq!(guard.attack.as_ref().expect("an attack").goal, victim_id);
        let state = ai(list, shooter, module);
        assert!(state.is_attack_path);
        assert!(!state.waiting_for_path);
        assert_eq!(state.queue_for_path_frame, 0);
        assert!(state.path.is_some());

        // Let the queued attack path arrive. The next update must not ask
        // again: the response is still too young, and the old path keeps the
        // unit moving (the goal stays `POSITION_ON_PATH`, with no deferred
        // search waiting).
        pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
        update_objects(list, ctx).unwrap();
        let guard = guard_of(list, shooter, module).expect("a guard");
        assert_eq!(guard.stage, GuardStage::Outer);
        let state = ai(list, shooter, module);
        assert!(!state.waiting_for_path);
        assert_eq!(state.queue_for_path_frame, 0);
        assert_eq!(state.locomotor_goal, LocomotorGoalType::PositionOnPath);
    });
}

// `AIInternalMoveToState`'s constructor leaves `m_waitingForPath` unset
// (`reference/ea-AIStateMachine.h:250-258`); only the base `onEnter` copies
// the AI's waiting bit, after the attack state's own `computePath()` has run.
// A new attack must therefore ask for its own path even while the AI is
// still waiting for the previous move's deferred path: the guard transition
// at `reference/ea-AIStates.cpp:5494-5508` relies on the approach's first
// `computePath()` reaching `requestAttackPath` (`reference/ea-AIUpdate.cpp:526-546`).
#[test]
fn a_new_attack_asks_for_its_path_while_the_previous_move_waits() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, shooter).expect("an AI module");

        let mut old = Path::default();
        old.prepend_node([100.0, 100.0, 0.0], iron_dunes_logic::object::LAYER_GROUND);
        old.append_node(
            old.last().expect("a node"),
            [100.0, 300.0, 0.0],
            iron_dunes_logic::object::LAYER_GROUND,
        );
        {
            let ModuleState::Ai(state) = &mut list.objects[shooter].modules[module].state else {
                unreachable!("an AI module")
            };
            state.path = Some(old);
            state.path_timestamp = 50;
            state.is_attack_path = false;
            state.waiting_for_path = true;
            state.queue_for_path_frame = 130;
            state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        }

        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            module,
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let state = ai(list, shooter, module);
        assert!(state.is_attack_path);
        assert!(state.waiting_for_path);
        assert_eq!(state.queue_for_path_frame, 130);
        assert!(state.path.is_some());
        assert_eq!(state.locomotor_goal, LocomotorGoalType::PositionOnPath);
    });
}

// Every attack builds a new `AttackStateMachine` in `AIAttackState::onEnter`
// (`reference/ea-AIStates.cpp:5523`), and its pursue and approach states come
// from `newInstance`, which zeroes the pool block
// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Include/Common/GameMemory.h:619`,
// `reference/ea-GameMemory.cpp:1700-1704`). So an attack a hunt starts is not
// yet waiting for a path either: its approach's first `computePath()` asks
// for the attack path although the AI still waits for an earlier move's
// path. `15-07-24`'s hunting tunnel defender 317 does so at frame 8135.
#[test]
fn a_hunt_attack_asks_for_its_path_while_the_previous_move_waits() {
    with_game(|list, ctx, own, theirs| {
        ctx.players.players[0]
            .relations
            .insert(1, Relationship::Enemies);
        ctx.players.players[1]
            .relations
            .insert(0, Relationship::Enemies);
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [300.0, 300.0, 0.0]);
        let (shooter_id, victim_id) = (list.objects[shooter].id, list.objects[victim].id);
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, shooter).expect("an AI module");

        ai_hunt(list, ctx, shooter, module, CommandSource::Script).unwrap();

        // The unit still moves along an old path and waits for the queued
        // search of its previous move.
        let mut old = Path::default();
        old.prepend_node([100.0, 100.0, 0.0], iron_dunes_logic::object::LAYER_GROUND);
        old.append_node(
            old.last().expect("a node"),
            [100.0, 300.0, 0.0],
            iron_dunes_logic::object::LAYER_GROUND,
        );
        {
            let ModuleState::Ai(state) = &mut list.objects[shooter].modules[module].state else {
                unreachable!("an AI module")
            };
            state.path = Some(old);
            state.path_timestamp = 50;
            state.is_attack_path = false;
            state.waiting_for_path = true;
            state.queue_for_path_frame = 0;
            state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        }

        // The hunt's first scan comes within its scan rate and starts the
        // attack on the victim.
        let mut attacking = false;
        for _ in 0..100 {
            update_objects(list, ctx).unwrap();
            let machine = ai(list, shooter, module)
                .machine
                .as_ref()
                .expect("a machine");
            if let AiStateId::Hunt(hunt) = &machine.state {
                if hunt.attack.as_ref().is_some_and(|a| a.goal == victim_id) {
                    attacking = true;
                    break;
                }
            }
            ctx.frame += 1;
        }
        assert!(attacking, "the hunt attacks the victim");
        let state = ai(list, shooter, module);
        assert!(state.is_attack_path);
        assert_eq!(state.requested_victim, victim_id);
        assert_eq!(state.queue_for_path_frame, 0);
        // Queued, or already searched by a frame's pathfinder pass.
        assert!(list.pathfinder.queue.contains(&shooter_id) || state.path_timestamp > 50);
    });
}
