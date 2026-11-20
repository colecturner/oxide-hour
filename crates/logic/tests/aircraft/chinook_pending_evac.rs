// `ChinookAIUpdate::aiDoCommand` stores a move-and-evacuate order given while
// it is taking off, landing or combat dropping instead of acting on it: the
// order waits in `m_pendingCommand` and the next idle update re-runs
// `aiDoCommand`, which enters `MOVE_TO_AND_EVAC` (or `_AND_EXIT_INIT`) where
// the flight leg left the Chinook. The pending slot has only the command;
// `goal_path` carries the destination and `and_exit`, while the machine's goal
// object and position stay with a combat drop or evacuation run in progress.
// A landed Chinook still compares the destination with `THRESH = 3.0`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::combat_drop::Rope;
use oxide_hour_logic::ai::evacuate::ai_move_to_and_evacuate;
use oxide_hour_logic::ai::moving::ai_move_to_position;
use oxide_hour_logic::art::Matrix3D;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiCommand, AiStateId, ChinookFlightStatus, CommandSource, ModuleState,
};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::{partition, pathfind};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `EVAC_EXIT_MARKER`: the machine goal object of an evacuation that leaves.
const EVAC_EXIT_MARKER: u32 = u32::MAX;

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
  AllowAirborneMotiveForce = Yes
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Object Trooper
  KindOf = INFANTRY CAN_RAPPEL
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 2
End
Object DropBunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 15
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object Airlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = InstantDeathBehavior ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_of(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn state_of(list: &ObjectList, object: usize) -> &AiStateId {
    &ai_of(list, object).machine.as_ref().unwrap().state
}

fn status_of(list: &ObjectList, object: usize) -> Option<ChinookFlightStatus> {
    ai_of(list, object).chinook
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// A fresh Chinook on the ground at `position`, in the given status and state.
fn chinook_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    position: [f32; 3],
    status: ChinookFlightStatus,
    state: AiStateId,
) -> usize {
    let team = ctx.players.players[1].default_team.unwrap();
    let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
    let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
    set_position(list, ctx, chinook, position).unwrap();
    {
        let module = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
            unreachable!("an AI module")
        };
        ai.chinook = Some(status);
        ai.machine.as_mut().unwrap().state = state;
    }
    chinook
}

#[test]
fn taking_off_defers_move_and_evacuate() {
    with_game(|list, ctx| {
        let state = AiStateId::ChinookFlight {
            dest: [50.0, 50.0, 10.0],
            landing: false,
        };
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 0.0],
            ChinookFlightStatus::TakingOff,
            state.clone(),
        );
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            [250.0, 50.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();

        assert_eq!(
            ai_of(list, chinook).chinook_pending,
            Some((AiCommand::MoveTo([250.0, 50.0, 0.0]), CommandSource::Script))
        );
        let m = ai_of(list, chinook).machine.as_ref().unwrap();
        // The pending slot carries the command; `goal_path` marks it as an
        // evacuation order. The machine's goal object and position are left
        // alone, as `AICommandParms::store` only copies the command.
        assert_eq!(m.goal_path, vec![[250.0, 50.0, 0.0]]);
        assert_eq!(m.goal_object, INVALID_ID);
        assert_eq!(m.goal_position, [0.0; 3]);
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::TakingOff)
        );
        assert_eq!(state_of(list, chinook), &state);
    });
}

#[test]
fn landing_and_combat_drop_defer_and_keep_and_exit() {
    // The original stores before its command switch, so the 3-unit `THRESH`
    // does not apply to a Chinook already taking off, landing or dropping.
    let close = [52.0, 50.0, 0.0];

    let landing = AiStateId::ChinookFlight {
        dest: [50.0, 50.0, 0.0],
        landing: true,
    };
    with_game(|list, ctx| {
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 0.0],
            ChinookFlightStatus::Landing,
            landing.clone(),
        );
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            close,
            true,
            CommandSource::Script,
        )
        .unwrap();

        assert_eq!(
            ai_of(list, chinook).chinook_pending,
            Some((AiCommand::MoveTo(close), CommandSource::Script))
        );
        let m = ai_of(list, chinook).machine.as_ref().unwrap();
        // `and_exit` is a second `goal_path` entry; the goal object stays
        // untouched, as it would otherwise no longer describe the state (or a
        // combat drop's building) in progress.
        assert_eq!(m.goal_path.len(), 2);
        assert_eq!(m.goal_path[0], close);
        assert_eq!(m.goal_object, INVALID_ID);
        assert_eq!(m.goal_position, [0.0; 3]);
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landing));
        assert_eq!(state_of(list, chinook), &landing);
    });

    let drop = AiStateId::ChinookCombatDrop(Vec::new());
    with_game(|list, ctx| {
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 0.0],
            ChinookFlightStatus::DoingCombatDrop,
            drop.clone(),
        );
        // `ChinookCombatDropState::onEnter` holds it: `DISABLED_HELD`. The
        // Chinook handles this command itself, before the base private call's
        // `isMobile()` test, so the order is still stored.
        list.objects[chinook].disabled_mask = 1 << 3;
        // A live drop's `update` gives each remaining rappeller this target;
        // storing the pending order must not change it.
        let drop_target = [40.0, 60.0, 5.0];
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.machine.as_mut().unwrap().goal_object = 12345;
            ai.machine.as_mut().unwrap().goal_position = drop_target;
        }
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            close,
            true,
            CommandSource::Script,
        )
        .unwrap();

        assert_eq!(
            ai_of(list, chinook).chinook_pending,
            Some((AiCommand::MoveTo(close), CommandSource::Script))
        );
        let m = ai_of(list, chinook).machine.as_ref().unwrap();
        assert_eq!(m.goal_path.len(), 2);
        assert_eq!(m.goal_path[0], close);
        assert_eq!(m.goal_object, 12345);
        assert_eq!(m.goal_position, drop_target);
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::DoingCombatDrop)
        );
        assert_eq!(state_of(list, chinook), &drop);
    });
}

/// Store the order during a flight leg, then run frames until the idle update
/// consumes it. The evacuation state must start where the Chinook is then,
/// keep `and_exit`, and aim at the pending destination.
fn resumes_after_flight(status: ChinookFlightStatus, state: AiStateId, expect_airborne: bool) {
    with_game(|list, ctx| {
        let chinook = chinook_at(list, ctx, [50.0, 50.0, 0.0], status, state);
        let module = ai_module(list, chinook);
        let destination = [250.0, 50.0, 0.0];
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            destination,
            true,
            CommandSource::Script,
        )
        .unwrap();
        assert!(ai_of(list, chinook).chinook_pending.is_some());
        let m = ai_of(list, chinook).machine.as_ref().unwrap();
        assert_eq!(m.goal_path.len(), 2);
        assert_eq!(m.goal_path[0], destination);
        assert_eq!(m.goal_object, INVALID_ID);

        let mut started = false;
        for _ in 0..4000 {
            let before = list.objects[chinook].position;
            frame(list, ctx);
            let AiStateId::MoveAndEvacuate(evac) = state_of(list, chinook) else {
                continue;
            };
            assert!(ai_of(list, chinook).chinook_pending.is_none());
            assert_eq!(
                ai_of(list, chinook).machine.as_ref().unwrap().goal_position,
                destination
            );
            assert!(evac.and_exit, "and_exit crosses the flight leg");
            // `MOVE_TO_AND_EVAC_AND_EXIT_INIT` records the position on entry,
            // after the flight leg, not where the order was given.
            let d = [0, 1, 2].map(|i| evac.origin[i] - before[i]);
            assert!(
                d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 1.0,
                "origin {:?} should be the position at the start of the state, near {before:?}",
                evac.origin
            );
            if expect_airborne {
                assert!(
                    evac.origin[2] > 3.0,
                    "the origin is airborne after the take-off: {:?}",
                    evac.origin
                );
            }
            started = true;
            break;
        }
        assert!(started, "the pending evacuation order is consumed");
    });
}

#[test]
fn pending_run_resumes_after_the_flight_leg() {
    resumes_after_flight(
        ChinookFlightStatus::TakingOff,
        AiStateId::ChinookFlight {
            dest: [50.0, 50.0, 10.0],
            landing: false,
        },
        false,
    );
    // Landing still looks at `THRESH`: far from the destination, it takes off
    // again first, then resumes in the air.
    resumes_after_flight(
        ChinookFlightStatus::Landing,
        AiStateId::ChinookFlight {
            dest: [50.0, 50.0, 0.0],
            landing: true,
        },
        true,
    );
    resumes_after_flight(
        ChinookFlightStatus::DoingCombatDrop,
        AiStateId::ChinookCombatDrop(Vec::new()),
        false,
    );
}

#[test]
fn short_landed_run_still_enters_at_once() {
    with_game(|list, ctx| {
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 0.0],
            ChinookFlightStatus::Landed,
            AiStateId::Idle,
        );
        let module = ai_module(list, chinook);
        let destination = [52.0, 50.0, 0.0];
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            destination,
            false,
            CommandSource::Script,
        )
        .unwrap();

        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landed));
        assert!(ai_of(list, chinook).chinook_pending.is_none());
        let AiStateId::MoveAndEvacuate(evac) = state_of(list, chinook) else {
            panic!("a short landed run enters the evacuation state at once");
        };
        assert_eq!(
            ai_of(list, chinook).machine.as_ref().unwrap().goal_position,
            destination
        );
        assert_eq!(evac.origin, [50.0, 50.0, 0.0]);
        assert!(!evac.and_exit);
    });
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn contain(list: &mut ObjectList, ctx: &NewObjectContext<'_>, container: usize, rider: usize) {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport");
    let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state else {
        unreachable!("a transport")
    };
    contain.contained.push(rider);
    list.set_contained_by(rider, Some(container));
    list.objects[rider].contained_by_frame = ctx.frame;
}

/// A second evacuation order arriving during `LAND_AND_EVAC` must wait for
/// `EVAC_AND_TAKEOFF` (riders out, team active) and the take-off that follows;
/// it must not make the landing succeed straight into an idle state.
#[test]
fn a_second_order_during_evac_landing_does_not_skip_the_evacuation() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        ctx.teams.teams[team].active = false;
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 0.0],
            ChinookFlightStatus::Landing,
            AiStateId::ChinookFlight {
                dest: [50.0, 50.0, 0.0],
                landing: true,
            },
        );
        let rider = spawn(list, ctx, b"Trooper", Some(team), [50.0, 50.0, 0.0]);
        contain(list, ctx, chinook, rider);
        let chinook_id = list.objects[chinook].id;
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            // `LAND_AND_EVAC`: a run that stays when it has emptied.
            ai.machine.as_mut().unwrap().goal_object = chinook_id;
            ai.machine.as_mut().unwrap().goal_position = [20.0, 20.0, 0.0];
        }
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            [250.0, 50.0, 0.0],
            true,
            CommandSource::Script,
        )
        .unwrap();

        {
            let m = ai_of(list, chinook).machine.as_ref().unwrap();
            assert_eq!(m.goal_object, list.objects[chinook].id);
            assert_eq!(m.goal_position, [20.0, 20.0, 0.0]);
            assert_eq!(m.goal_path.len(), 2);
        }

        let mut evacuated = false;
        let mut resumed = false;
        for _ in 0..4000 {
            frame(list, ctx);
            if !evacuated && ctx.teams.teams[team].active {
                evacuated = true;
                assert_eq!(list.objects[rider].contained_by, None);
            }
            if let AiStateId::MoveAndEvacuate(evac) = state_of(list, chinook) {
                assert!(evac.and_exit, "the second order's and_exit survived");
                assert_eq!(
                    ai_of(list, chinook).machine.as_ref().unwrap().goal_position,
                    [250.0, 50.0, 0.0]
                );
                assert!(ai_of(list, chinook).chinook_pending.is_none());
                resumed = true;
                break;
            }
        }
        assert!(evacuated, "EVAC_AND_TAKEOFF emptied the container");
        assert!(resumed, "the second order runs after the take-off");
    });
}

/// A second evacuation order arriving during `TAKEOFF_AND_EXIT` is stored in
/// `m_pendingCommand`, but `TAKEOFF_AND_EXIT` succeeds into `HEAD_OFF_MAP`,
/// never `AI_IDLE`, so it is never reconstituted.
#[test]
fn a_second_order_during_takeoff_and_exit_still_heads_off_map() {
    with_game(|list, ctx| {
        let origin = [-500.0, -500.0, 0.0];
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 10.0],
            ChinookFlightStatus::TakingOff,
            AiStateId::ChinookFlight {
                dest: [50.0, 50.0, 10.0],
                landing: false,
            },
        );
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.machine.as_mut().unwrap().goal_object = EVAC_EXIT_MARKER;
            ai.machine.as_mut().unwrap().goal_position = origin;
        }
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            [250.0, 50.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();
        assert!(ai_of(list, chinook).chinook_pending.is_some());

        let mut headed = false;
        let mut left = false;
        for _ in 0..4000 {
            frame(list, ctx);
            if !list.is_live(chinook) {
                left = true;
                break;
            }
            assert!(
                !matches!(state_of(list, chinook), AiStateId::MoveAndEvacuate(_)),
                "TAKEOFF_AND_EXIT must head off the map instead of resuming the order"
            );
            if matches!(state_of(list, chinook), AiStateId::MoveAndDelete(_)) {
                headed = true;
            }
        }
        assert!(headed, "TAKEOFF_AND_EXIT enters HEAD_OFF_MAP");
        assert!(left, "the Chinook leaves the map");
    });
}

/// An ordinary command stored during `TAKEOFF_AND_EXIT` replaces only the
/// pending command; the take-off leg keeps its own marker and still heads off
/// the map, as `aiDoCommand` does not touch the state machine's goal.
#[test]
fn an_ordinary_command_during_takeoff_and_exit_still_heads_off_map() {
    with_game(|list, ctx| {
        let origin = [-500.0, -500.0, 0.0];
        let chinook = chinook_at(
            list,
            ctx,
            [50.0, 50.0, 10.0],
            ChinookFlightStatus::TakingOff,
            AiStateId::ChinookFlight {
                dest: [50.0, 50.0, 10.0],
                landing: false,
            },
        );
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.machine.as_mut().unwrap().goal_object = EVAC_EXIT_MARKER;
            ai.machine.as_mut().unwrap().goal_position = origin;
        }
        let module = ai_module(list, chinook);
        ai_move_to_position(
            list,
            ctx,
            chinook,
            module,
            [250.0, 50.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        assert!(ai_of(list, chinook).chinook_pending.is_some());
        {
            let m = ai_of(list, chinook).machine.as_ref().unwrap();
            assert_eq!(m.goal_object, EVAC_EXIT_MARKER);
            assert_eq!(m.goal_position, origin);
            assert!(m.goal_path.is_empty());
        }

        let mut headed = false;
        let mut left = false;
        for _ in 0..4000 {
            frame(list, ctx);
            if !list.is_live(chinook) {
                left = true;
                break;
            }
            let state = state_of(list, chinook);
            assert!(
                !matches!(state, AiStateId::MoveTo(_) | AiStateId::MoveAndEvacuate(_)),
                "the take-off leg heads off the map, not to the stored command"
            );
            if matches!(state, AiStateId::MoveAndDelete(_)) {
                headed = true;
            }
        }
        assert!(headed, "TAKEOFF_AND_EXIT enters HEAD_OFF_MAP");
        assert!(left, "the Chinook leaves the map");
    });
}

/// A live combat drop uses the machine's goal object and position for each
/// remaining rappeller. A pending evacuation order must leave them alone.
#[test]
fn a_pending_order_during_a_live_drop_keeps_the_building_target() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let bunker = spawn(list, ctx, b"DropBunker", None, [300.0, 200.0, 0.0]);
        let bunker_id = list.objects[bunker].id;
        let target = list.objects[bunker].position;
        // The rope starts at the hovering Chinook, above the rappel's roof
        // height, so the rider stays in `AIRappelState` this frame.
        let mut drop_start = Matrix3D::IDENTITY;
        drop_start.translate([300.0, 200.0, 40.0]);
        let chinook = chinook_at(
            list,
            ctx,
            [300.0, 200.0, 40.0],
            ChinookFlightStatus::DoingCombatDrop,
            AiStateId::ChinookCombatDrop(vec![Rope {
                drop_start,
                rope_speed: 0.0,
                rope_len: 10.0,
                rope_len_max: 10.0,
                next_drop_time: 0,
                rappellers: Vec::new(),
            }]),
        );
        list.objects[chinook].disabled_mask |= 1 << 3;
        list.objects[chinook].disabled_till_frame[3] = u32::MAX;
        let rider = spawn(list, ctx, b"Trooper", Some(team), [300.0, 200.0, 40.0]);
        contain(list, ctx, chinook, rider);
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.machine.as_mut().unwrap().goal_object = bunker_id;
            ai.machine.as_mut().unwrap().goal_position = target;
        }
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            [250.0, 50.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();
        {
            let m = ai_of(list, chinook).machine.as_ref().unwrap();
            assert_eq!(m.goal_object, bunker_id);
            assert_eq!(m.goal_position, target);
            assert_eq!(m.goal_path.len(), 1);
        }

        let mut dropped = false;
        for _ in 0..20 {
            frame(list, ctx);
            if list.objects[rider].contained_by.is_none() {
                // `aiRappelInto(getMachineGoalObject(), ...)`: the remaining
                // rappeller goes into the building, not the Chinook.
                assert_eq!(
                    ai_of(list, rider).machine.as_ref().unwrap().goal_object,
                    bunker_id
                );
                dropped = true;
                break;
            }
        }
        assert!(dropped, "the live drop let a rappeller out");
    });
}
