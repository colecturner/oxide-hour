// The remaining movement stops: a dead unit's `AI_DEAD` state exiting
// (`AIDeadState::onExit` only clears the drawable's `DYING` condition), an
// order to a transport locked in `AIMoveAndEvacuateState` or
// `AIMoveAndDeleteState` (the machine refuses the clear and state change),
// following an empty path and an immobile unit's failed move (both enter
// the state's failure state, `AI_IDLE`), and an assault transport's base
// attack move and waypoint path (`AssaultTransportAIUpdate` overrides
// neither). References: reference/ea-AIStates.cpp:1477-1550,1616-1640,
// 3253-3310,4014-4100; reference/ea-AIUpdate.cpp:1109-1115,2888-2935,
// 3270-3310,3383-3415,3584-3610; reference/ea-AssaultTransportAIUpdate.h:83-104;
// reference/ea-StateMachine.cpp:351-370,563-650.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::evacuate::ai_move_to_and_evacuate;
use oxide_hour_logic::ai::moving::{
    ai_attack_move_to_position, ai_follow_path, ai_follow_waypoint_path, ai_move_to_position,
};
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiMachine, AiState, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 25
  TurnRate = 500
  Acceleration = 100
  Braking = 150
End
Locomotor Wheels
  Surfaces = GROUND
  Appearance = FOUR_WHEELS
  Speed = 40
  TurnRate = 120
  Acceleration = 1000
  Braking = 1000
End
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
Object Hauler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 12.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 10.0
  GeometryIsSmall = No
End
Object Crawler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 240.0
    InitialHealth = 240.0
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_NewAI
    MembersGetHealedAtLifeRatio = 0.5
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
";

fn waypoint(id: u32, name: &[u8], x: f32, y: f32) -> Waypoint {
    Waypoint {
        id,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }
}

fn with_game<F>(waypoints: Vec<Waypoint>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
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
            DictValue::AsciiString("FactionChina".into()),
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
    let team = players.players[1].default_team.expect("the human's team");
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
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
    f(&mut list, &mut ctx, team);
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

fn machine(list: &ObjectList, object: usize) -> &AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
}

fn state_of(list: &ObjectList, object: usize) -> &AiStateId {
    &machine(list, object).state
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

/// `AIDeadState::onExit` clears only the drawable's `DYING` condition, so
/// a revived unit's next command clears the old `AI_DEAD` state and moves.
#[test]
fn a_dead_units_state_can_be_cleared_for_a_later_command() {
    with_game(Vec::new(), |list, ctx, team| {
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        {
            let ModuleState::Ai(ai) = &mut list.objects[unit].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.is_ai_dead = true;
        }
        list.objects[unit].effectively_dead = true;
        for _ in 0..600 {
            update_objects(list, ctx).expect("the death transition is ported");
            if matches!(state_of(list, unit), AiStateId::Dead) {
                break;
            }
        }
        assert!(
            matches!(state_of(list, unit), AiStateId::Dead),
            "{:?}",
            state_of(list, unit)
        );

        // A heal or a script may clear the death flag again; the next
        // command then clears the dead state instead of stopping the map.
        list.objects[unit].effectively_dead = false;
        {
            let ModuleState::Ai(ai) = &mut list.objects[unit].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.is_ai_dead = false;
        }
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a revived unit's move clears AI_DEAD");
        assert!(
            matches!(state_of(list, unit), AiStateId::MoveTo(_)),
            "{:?}",
            state_of(list, unit)
        );
        assert_eq!(machine(list, unit).goal_position, [200.0, 200.0, 0.0]);
    });
}

/// `AIDeadState::onEnter` ends with `notifyOfObjectCreationOrDestruction`
/// (reference/ea-AIStates.cpp:1508): the frame a unit's AI goes dead,
/// unit-count script conditions must count again rather than reuse a cached
/// answer. In 00-31-22 an enemy's last artillery in a combat zone died at
/// 24073 and retail's "Guard Base After Artillery" script fired that frame.
#[test]
fn a_unit_entering_the_dead_state_marks_the_object_counts_changed() {
    with_game(Vec::new(), |list, ctx, team| {
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        {
            let ModuleState::Ai(ai) = &mut list.objects[unit].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.is_ai_dead = true;
        }
        list.objects[unit].effectively_dead = true;
        list.frame_object_count_changed = 0;
        let mut entered = None;
        for frame in 100..700 {
            ctx.frame = frame;
            update_objects(list, ctx).expect("the death transition is ported");
            if matches!(state_of(list, unit), AiStateId::Dead) {
                entered = Some(frame);
                break;
            }
        }
        let entered = entered.expect("the unit's AI goes dead");
        assert_eq!(list.frame_object_count_changed, entered);
    });
}

/// `AIMoveAndEvacuateState` locks the machine, so `StateMachine::clear` and
/// `setState` refuse an order while it runs. The base command still clears
/// the blocked flags and a player's command replaces the AI's source.
#[test]
fn an_order_to_a_transport_in_its_reinforcement_run_is_ignored() {
    with_game(Vec::new(), |list, ctx, team| {
        let hauler = spawn(list, ctx, b"Hauler", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hauler);
        ai_move_to_and_evacuate(
            list,
            ctx,
            hauler,
            module,
            [400.0, 100.0, 0.0],
            false,
            CommandSource::Script,
        )
        .expect("the reinforcement run starts");
        assert!(
            matches!(state_of(list, hauler), AiStateId::MoveAndEvacuate(_)),
            "{:?}",
            state_of(list, hauler)
        );

        ai_move_to_position(
            list,
            ctx,
            hauler,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("the locked transport ignores the move");
        assert!(
            matches!(state_of(list, hauler), AiStateId::MoveAndEvacuate(_)),
            "{:?}",
            state_of(list, hauler)
        );
        assert_eq!(machine(list, hauler).goal_position, [400.0, 100.0, 0.0]);
        assert_eq!(
            ai_state(list, hauler).last_command_source,
            CommandSource::Player
        );

        // An internally generated order does not replace the source.
        ai_move_to_position(
            list,
            ctx,
            hauler,
            module,
            [250.0, 250.0, 0.0],
            CommandSource::Ai,
        )
        .expect("the locked transport ignores the AI move");
        assert_eq!(
            ai_state(list, hauler).last_command_source,
            CommandSource::Player
        );
        assert_eq!(machine(list, hauler).goal_position, [400.0, 100.0, 0.0]);

        // `setGoalPath` does not check the lock, so a path command's goal
        // path still changes even though the state does not.
        ai_follow_path(
            list,
            ctx,
            hauler,
            module,
            vec![[500.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Script,
            false,
        )
        .expect("the locked transport records the follow path");
        assert!(
            matches!(state_of(list, hauler), AiStateId::MoveAndEvacuate(_)),
            "{:?}",
            state_of(list, hauler)
        );
        assert_eq!(machine(list, hauler).goal_path, vec![[500.0, 100.0, 0.0]]);
        assert_eq!(machine(list, hauler).goal_position, [500.0, 100.0, 0.0]);
    });
}

/// `privateHunt` clears the machine, sets the command source and enters
/// `AI_HUNT`; the locked machine refuses the clear and the state, so a
/// team hunt after a team evacuate leaves an airborne transport on its run
/// (reference/ea-AIUpdate.cpp:3635-3652). Without this a ShockWave
/// Gattling drone a script evacuated and then told to hunt left its run in
/// sw7craft s5-air-vs-nuke at 3213.
#[test]
fn a_hunt_order_to_a_transport_in_its_reinforcement_run_keeps_the_run() {
    with_game(Vec::new(), |list, ctx, team| {
        let hauler = spawn(list, ctx, b"Hauler", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hauler);
        ai_move_to_and_evacuate(
            list,
            ctx,
            hauler,
            module,
            [400.0, 100.0, 0.0],
            false,
            CommandSource::Script,
        )
        .expect("the reinforcement run starts");
        let draws = ctx.random.state();
        oxide_hour_logic::ai::hunt::ai_hunt(list, ctx, hauler, module, CommandSource::Script)
            .expect("the locked transport ignores the hunt");
        assert!(
            matches!(state_of(list, hauler), AiStateId::MoveAndEvacuate(_)),
            "{:?}",
            state_of(list, hauler)
        );
        assert_eq!(machine(list, hauler).goal_position, [400.0, 100.0, 0.0]);
        assert_eq!(
            ai_state(list, hauler).last_command_source,
            CommandSource::Script
        );
        // `AIHuntState::onEnter` never runs, so neither does its scan draw.
        assert_eq!(ctx.random.state(), draws);
    });
}

/// `aiDoCommand` asks `isAllowedToRespondToAiCommands` first, and the dead
/// do not listen: a dying transport its team is told to evacuate stays dead
/// and draws no idle sleep offset (reference/.../AIUpdate.cpp:2596-2632).
/// Without this a ShockWave Comanche shot down as its team evacuated left
/// its dead state for a frame in sw15craft a4-irondragon-4v4-long at 4520.
#[test]
fn a_dead_transport_ignores_a_move_and_evacuate_order() {
    with_game(Vec::new(), |list, ctx, team| {
        let hauler = spawn(list, ctx, b"Hauler", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hauler);
        {
            let ModuleState::Ai(ai) = &mut list.objects[hauler].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.is_ai_dead = true;
        }
        list.objects[hauler].effectively_dead = true;
        let draws = ctx.random.state();
        ai_move_to_and_evacuate(
            list,
            ctx,
            hauler,
            module,
            [400.0, 100.0, 0.0],
            false,
            CommandSource::Script,
        )
        .expect("the dead ignore the order");
        assert!(
            !matches!(state_of(list, hauler), AiStateId::MoveAndEvacuate(_)),
            "{:?}",
            state_of(list, hauler)
        );
        assert_eq!(ctx.random.state(), draws);
    });
}

/// `AIFollowPathState::onEnter` fails on an empty path; `AI_IDLE` is the
/// failure state. The clear still leaves the source and no goal path.
#[test]
fn an_empty_path_fails_to_idle() {
    with_game(Vec::new(), |list, ctx, team| {
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        ai_follow_path(
            list,
            ctx,
            unit,
            module,
            Vec::new(),
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("an empty path is a state failure, not a stop");
        assert!(
            matches!(state_of(list, unit), AiStateId::Idle),
            "{:?}",
            state_of(list, unit)
        );
        assert!(machine(list, unit).goal_path.is_empty());
        assert_eq!(machine(list, unit).goal_position, [0.0; 3]);
        assert_eq!(
            ai_state(list, unit).last_command_source,
            CommandSource::Player
        );
    });
}

/// `AIInternalMoveToState::onEnter` fails while `OBJECT_STATUS_IMMOBILE`
/// is set: each move state's failure state is `AI_IDLE`. The command's
/// goal is kept (the clear ran before the state's `onEnter`).
#[test]
fn an_immobile_units_moves_fail_to_idle() {
    with_game(Vec::new(), |list, ctx, team| {
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        list.objects[unit].status |= status_bit("IMMOBILE");

        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("an immobile unit's move fails to idle");
        assert!(
            matches!(state_of(list, unit), AiStateId::Idle),
            "{:?}",
            state_of(list, unit)
        );
        assert_eq!(machine(list, unit).goal_position, [200.0, 200.0, 0.0]);
        assert_eq!(
            ai_state(list, unit).last_command_source,
            CommandSource::Player
        );

        ai_follow_path(
            list,
            ctx,
            unit,
            module,
            vec![[200.0, 200.0, 0.0], [220.0, 220.0, 0.0]],
            INVALID_ID,
            CommandSource::Script,
            false,
        )
        .expect("an immobile unit's path fails to idle");
        assert!(
            matches!(state_of(list, unit), AiStateId::Idle),
            "{:?}",
            state_of(list, unit)
        );
        assert_eq!(
            machine(list, unit).goal_path,
            vec![[200.0, 200.0, 0.0], [220.0, 220.0, 0.0]]
        );
        assert_eq!(machine(list, unit).goal_position, [220.0, 220.0, 0.0]);
        assert_eq!(
            ai_state(list, unit).last_command_source,
            CommandSource::Script
        );

        ai_attack_move_to_position(
            list,
            ctx,
            unit,
            module,
            [250.0, 250.0, 0.0],
            CommandSource::Ai,
        )
        .expect("an immobile unit's attack move fails to idle");
        assert!(
            matches!(state_of(list, unit), AiStateId::Idle),
            "{:?}",
            state_of(list, unit)
        );
        assert_eq!(machine(list, unit).goal_position, [250.0, 250.0, 0.0]);
    });
}

/// `AIFollowPathState::onEnter` does not set `m_adjustDestinations` true:
/// the state object is made once per machine, so a follow path entered after
/// a multi-point one inherits the false it left, and the new first waypoint
/// is not snapped to a cell. This is the 00-03-45 frame-2000 lane point.
#[test]
fn a_follow_path_reentry_keeps_the_previous_adjusts_flag() {
    with_game(Vec::new(), |list, ctx, team| {
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        ai_follow_path(
            list,
            ctx,
            unit,
            module,
            vec![[200.0, 100.0, 0.0], [300.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("the first follow path starts");
        let AiStateId::FollowPath(state) = state_of(list, unit) else {
            panic!("not a follow path: {:?}", state_of(list, unit));
        };
        assert!(!state.move_to.adjusts_destination);
        assert!(!machine(list, unit).follow_path_adjusts[0]);

        // The second path starts at a non-cell point. The reused state
        // object still has `m_adjustDestinations == false`, so the first
        // waypoint stays exactly as the column gave it.
        ai_follow_path(
            list,
            ctx,
            unit,
            module,
            vec![[106.3, 107.7, 0.0], [300.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("the second follow path starts");
        let AiStateId::FollowPath(state) = state_of(list, unit) else {
            panic!("not a follow path: {:?}", state_of(list, unit));
        };
        assert!(!state.move_to.adjusts_destination);
        assert_eq!(state.move_to.goal_position, [106.3, 107.7, 0.0]);
    });
}

/// `AssaultTransportAIUpdate` does not override `aiAttackMoveToPosition`,
/// `aiFollowPath` or `aiFollowWaypointPath`; its override only resets its
/// own members and then lets the base dispatch run. The port admits the
/// base states instead of stopping on the module name.
#[test]
fn an_assault_transport_takes_the_base_attack_move_and_waypoint_path() {
    with_game(Vec::new(), |list, ctx, team| {
        let crawler = spawn(list, ctx, b"Crawler", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, crawler);
        ai_attack_move_to_position(
            list,
            ctx,
            crawler,
            module,
            [300.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .expect("an assault transport's attack move takes the base state");
        assert!(
            matches!(state_of(list, crawler), AiStateId::AttackMoveTo(_)),
            "{:?}",
            state_of(list, crawler)
        );
        assert_eq!(
            ai_state(list, crawler).last_command_source,
            CommandSource::Player
        );
    });

    let mut rally = waypoint(1, b"Rally", 300.0, 300.0);
    rally.links = vec![1];
    with_game(
        vec![rally, waypoint(2, b"Next", 400.0, 300.0)],
        |list, ctx, team| {
            let crawler = spawn(list, ctx, b"Crawler", team, [100.0, 100.0, 0.0]);
            let module = ai_module(list, crawler);
            ai_follow_waypoint_path(list, ctx, crawler, module, 0, CommandSource::Player)
                .expect("an assault transport's waypoint path takes the base state");
            assert!(
                matches!(state_of(list, crawler), AiStateId::FollowWaypointPath(_)),
                "{:?} source {:?} status {:#x} goal {:?}",
                state_of(list, crawler),
                ai_state(list, crawler).last_command_source,
                list.objects[crawler].status,
                machine(list, crawler).goal_position
            );
            assert_eq!(
                ai_state(list, crawler).last_command_source,
                CommandSource::Player
            );
        },
    );
}
