//! The idle states of the attack-move sub-machines.
//!
//! `AIAttackMoveToState::onEnter` and `onExit` clear their
//! `AIAttackMoveStateMachine` and set it to `AI_IDLE`, and an attack that
//! ends transitions its own machine back to `AI_IDLE`.
//! `AIIdleState::onEnter` resets the object's mood check and draws its
//! sleep offset each time (`reference/ea-AIStates.cpp:1314-1336`,
//! `:3575-3594`, `:4421-4432`, `:4499-4503`). A mood that turns a move or
//! a waypoint path into an attack state therefore draws that offset once;
//! an attack state ending draws its sub-machine's offset before the main
//! idle state's.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::{ai_follow_waypoint_path, ai_move_to_position};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiState, AiStateId, AttackStage, AttackState, CommandSource, ModuleState, MoveToState,
    IDLE_COUNTDOWN_DELAY,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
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
Object Copter
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Trooper
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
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
    Game {
        data,
        players,
        teams,
    }
}

/// A flat map with one waypoint; the closure gets the computer's player.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let computer = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Computer)
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let waypoints = [Waypoint {
        id: 0,
        name: b"Goal".to_vec(),
        location: [300.0, 100.0, 0.0],
        path_labels: [Vec::new(), Vec::new(), Vec::new()],
        bi_directional: false,
        links: Vec::new(),
    }];
    let terrain = Terrain::new(&height_map, &[], false);
    // A terrain with a waypoint list; its other state is the flat map's.
    let mut terrain = terrain;
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
        // Far enough out that a mood check does not draw during the test.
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
    f(&mut list, &mut ctx, computer);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn set_aggressive(list: &mut ObjectList, object: usize) {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.attitude = 2; // AI_AGGRESSIVE
}

fn expected_mood_reset(ctx: &NewObjectContext<'_>, frame: u32) -> u32 {
    frame.wrapping_add(ctx.force_idle_frames)
}

#[test]
fn a_move_becoming_an_attack_move_enters_the_sub_machine_idle() {
    with_game(|list, ctx, computer| {
        let team = ctx.players.players[computer]
            .default_team
            .expect("a default team");
        let unit = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        // The object's first idle update.
        update_objects(list, ctx).unwrap();
        set_aggressive(list, unit);
        let module = ai_module(list, unit);
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [120.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        // `AIMoveToState::update` turns the aggressive unit's move into an
        // attack move; `AIAttackMoveToState::onEnter` puts its sub-machine
        // in idle, which resets the mood check and draws.
        let mut expected = Random::from_state(ctx.random.state());
        let sub_offset = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        let frame = ctx.frame;
        update_objects(list, ctx).unwrap();

        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        assert!(
            matches!(machine.state, AiStateId::AttackMoveTo(_)),
            "{:?}",
            machine.state
        );
        assert_eq!(machine.attack_move_idle_sleep_offset, sub_offset);
        assert_eq!(state.next_mood_check_time, expected_mood_reset(ctx, frame));
        assert!(state.randomly_offset_mood_check);
        assert_eq!(ctx.random.state(), expected.state());
    });
}

#[test]
fn an_attack_move_ending_draws_its_idle_before_the_main_idle() {
    with_game(|list, ctx, computer| {
        let team = ctx.players.players[computer]
            .default_team
            .expect("a default team");
        let unit = spawn(list, ctx, b"Trooper", team, [100.0, 100.0, 0.0]);
        update_objects(list, ctx).unwrap();
        set_aggressive(list, unit);
        let module = ai_module(list, unit);
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [120.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        // The move becomes an attack move, entering its sub-machine idle.
        update_objects(list, ctx).unwrap();
        assert!(matches!(
            ai_state(list, unit).machine.as_ref().unwrap().state,
            AiStateId::AttackMoveTo(_)
        ));
        // Out of retries, so the first update that finishes its internal
        // move also ends the attack move.
        let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = state.machine.as_mut().expect("a machine");
        let AiStateId::AttackMoveTo(attack) = &mut machine.state else {
            unreachable!("an attack move")
        };
        attack.retry_count = 0;
        let goal = attack.move_to.goal_position;
        set_position(list, ctx, unit, goal).unwrap();

        // `AIAttackMoveToState::onExit` first sets the sub-machine to idle
        // (the first draw), then the main `AI_IDLE` onEnter draws. Its move
        // may wait for its path first, which draws nothing.
        let mut expected = Random::from_state(ctx.random.state());
        let sub_offset = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        let main_offset = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        let frame = ctx.frame;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if matches!(
                ai_state(list, unit).machine.as_ref().unwrap().state,
                AiStateId::Idle
            ) {
                break;
            }
        }

        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        assert!(
            matches!(machine.state, AiStateId::Idle),
            "{:?}",
            machine.state
        );
        assert_eq!(machine.attack_move_idle_sleep_offset, sub_offset);
        assert_eq!(machine.idle_initial_sleep_offset, main_offset);
        assert_eq!(state.next_mood_check_time, expected_mood_reset(ctx, frame));
        assert_eq!(ctx.random.state(), expected.state());
    });
}

/// An attack-move sub-machine attack that fails: a position attack whose
/// locked weapon is not the current one (`AIAttackState::update`).
fn failing_position_attack(goal: [f32; 3], move_to: MoveToState) -> Box<AttackState> {
    Box::new(AttackState {
        stage: AttackStage::Aim,
        goal: INVALID_ID,
        victim_team: None,
        original_victim_pos: goal,
        can_turn_in_place: false,
        set_locomotor: false,
        pursue_move: move_to.clone(),
        approach_move: move_to,
        initial_pursue: true,
        initial_approach: true,
        prev_victim_pos: [0.0; 3],
        approach_timestamp: 0,
        stop_if_in_range: false,
        locked_weapon_on_enter: Some(2),
        follow: false,
        owner_goal: None,
    })
}

#[test]
fn an_attack_ending_with_its_attack_follow_path_draws_the_sub_machine_idle_twice_first() {
    with_game(|list, ctx, computer| {
        let team = ctx.players.players[computer]
            .default_team
            .expect("a default team");
        // An aircraft computes its paths at once, so the path its attack's
        // end asks for does not wait for the pathfinder.
        let unit = spawn(list, ctx, b"Copter", team, [280.0, 100.0, 10.0]);
        update_objects(list, ctx).unwrap();
        set_aggressive(list, unit);
        let module = ai_module(list, unit);
        ai_follow_waypoint_path(list, ctx, unit, module, 0, CommandSource::Ai).unwrap();
        // The aggressive unit's path becomes an attack-follow one.
        update_objects(list, ctx).unwrap();
        // At its last waypoint, with an attack that fails, so the update
        // that ends the attack also ends the path.
        let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = state.machine.as_mut().expect("a machine");
        let AiStateId::FollowWaypointPath(follow) = &mut machine.state else {
            unreachable!("a waypoint path: {:?}", machine.state)
        };
        assert!(follow.attack_follow);
        let goal = [300.0, 100.0, 0.0];
        follow.attack = Some(failing_position_attack(goal, follow.move_to.clone()));
        set_position(list, ctx, unit, [300.0, 100.0, 10.0]).unwrap();

        // The attack ends: its sub-machine enters `AI_IDLE` (the first
        // draw). The path then ends in the same update, and
        // `AIAttackFollowWaypointPathState::onExit` sets the sub-machine to
        // `AI_IDLE` again, which exits and re-enters it (the second draw)
        // before the main `AI_IDLE` onEnter (the third).
        let mut expected = Random::from_state(ctx.random.state());
        expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
        let sub_offset = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        let main_offset = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        update_objects(list, ctx).unwrap();

        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        assert!(
            matches!(machine.state, AiStateId::Idle),
            "{:?}",
            machine.state
        );
        assert_eq!(ctx.random.state(), expected.state());
        assert_eq!(
            machine.attack_follow_individuals_idle_sleep_offset,
            sub_offset
        );
        assert_eq!(machine.idle_initial_sleep_offset, main_offset);
    });
}
