// A face command is an `AiCommand` like any other: a jet or Chinook's
// `aiDoCommand` keeps it in `m_mostRecentCommand`/`m_pendingCommand` while a
// flight leg or a take-off is in the way, and the update reconstitutes it
// through `aiDoCommand` again. The original values come from
// `AICommandParmsStorage::store`/`reconstitute` (ea-AIStates.cpp:98-132) and
// `JetAIUpdate::aiDoCommand`/`update` (ea-JetAIUpdate.cpp:2402-2486,
// 1889-1904), `ChinookAIUpdate::aiDoCommand`/`update`
// (ea-ChinookAIUpdate.cpp:1257-1352, 1096-1103).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::face::ai_face_command;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiCommand, AiState, AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType,
    ModuleState,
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
use std::f32::consts::FRAC_PI_2;

/// `IDLE_COUNTDOWN_DELAY`: two seconds at 30 logic frames per second.
const IDLE_COUNTDOWN_DELAY: i32 = 2 * 30;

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
  MinSpeed = 0
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Locomotor Taxi
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  MinSpeed = 0
  Acceleration = 300
  Braking = 300
  TurnRate = 360
End
Object Target
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object TurnJet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Rotor
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Airlifter
  KindOf = VEHICLE AIRCRAFT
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
  Locomotor = SET_NORMAL Rotor
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Locomotor Wing
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 10
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Locomotor JetTaxi
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 180
End
Object AirStrip
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 2
    HasRunways = Yes
    HealAmountPerSecond = 30
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
End
Object Raptor
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Wing
  Locomotor = SET_TAXIING JetTaxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let team = players.players[1].default_team.unwrap();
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
    f(&mut list, &mut ctx, team);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn ai_state_mut(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = ai_module(list, object);
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn machine_state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai_state(list, object)
        .machine
        .as_ref()
        .expect("a machine")
        .state
}

fn make(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    at: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let made = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, made, at).unwrap();
    made
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// A new AI module wakes next frame; the frame after that is the first real
/// `JetAIUpdate::update`, which finds the producer location and may fly.
fn settle(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    frame(list, ctx);
    frame(list, ctx);
}

fn face(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: Option<usize>,
    pos: [f32; 3],
) {
    let module = ai_module(list, object);
    ai_face_command(
        list,
        ctx,
        object,
        module,
        target,
        pos,
        CommandSource::Script,
    )
    .unwrap();
}

#[test]
fn jet_taking_off_keeps_face_object_pending_and_replays() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        settle(list, ctx);
        let target_id = list.objects[target].id;
        {
            let jet_state = ai_state_mut(list, jet).jet.as_mut().expect("a jet");
            jet_state.takeoff_in_progress = true;
            jet_state.has_pending_command = true;
            jet_state.most_recent_command = Some((
                AiCommand::MoveTo([300.0, 300.0, 0.0]),
                CommandSource::Script,
            ));
        }
        let before_machine = ai_state(list, jet).machine.clone();
        let before_source = ai_state(list, jet).last_command_source;

        face(list, ctx, jet, Some(target), [0.0; 3]);

        let state = ai_state(list, jet);
        let jet_state = state.jet.as_ref().expect("a jet");
        // `store` always replaces `m_mostRecentCommand`, and a take-off
        // keeps `HAS_PENDING_COMMAND` set without touching the machine.
        assert_eq!(
            jet_state.most_recent_command,
            Some((AiCommand::FaceObject(target_id), CommandSource::Script))
        );
        assert!(jet_state.has_pending_command);
        assert_eq!(state.machine, before_machine);
        assert_eq!(state.last_command_source, before_source);

        // The take-off completes; the machine is idle and replays the order.
        ai_state_mut(list, jet)
            .jet
            .as_mut()
            .expect("a jet")
            .takeoff_in_progress = false;
        ai_state_mut(list, jet)
            .machine
            .as_mut()
            .expect("a machine")
            .state = AiStateId::Idle;

        frame(list, ctx);
        let state = ai_state(list, jet);
        assert!(!state.jet.as_ref().expect("a jet").has_pending_command);
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_object, target_id);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: true,
                can_turn_in_place: true,
            }
        ));
        frame(list, ctx);
        frame(list, ctx);
        match ai_state(list, jet).locomotor_goal {
            LocomotorGoalType::Angle(angle) => {
                assert!((angle - FRAC_PI_2).abs() < 1e-4, "{angle}");
            }
            ref other => panic!("not an angle goal: {other:?}"),
        }
        let mut idled = false;
        for _ in 0..120 {
            frame(list, ctx);
            if machine_state(list, jet) == &AiStateId::Idle {
                idled = true;
                break;
            }
        }
        assert!(idled);
    });
}

#[test]
fn parked_or_taxiing_jet_face_takes_off_first() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        {
            let jet_state = ai_state_mut(list, jet).jet.as_mut().expect("a jet");
            // `getProducerLocation` is a no-op, so the jet stays parked.
            jet_state.has_producer_location = true;
            jet_state.producer_location = [100.0, 100.0, 0.0];
            jet_state.allow_air_loco = false;
            jet_state.taxi_in_progress = true;
        }

        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, jet, None, goal);

        let state = ai_state(list, jet);
        let jet_state = state.jet.as_ref().expect("a jet");
        assert_eq!(
            jet_state.most_recent_command,
            Some((AiCommand::FacePosition(goal), CommandSource::Script))
        );
        assert!(jet_state.has_pending_command);
        assert!(jet_state.takeoff_in_progress);
        assert_eq!(state.last_command_source, CommandSource::Ai);
        // `TAKING_OFF_AWAIT_CLEARANCE` with `NeedsRunway` default true.
        assert!(matches!(
            machine_state(list, jet),
            AiStateId::AwaitingRunway { landing: false }
        ));
        // No facing yet: only the take-off runs.
        assert!(!matches!(machine_state(list, jet), AiStateId::Face { .. }));
    });
}

#[test]
fn a_parked_jet_replays_a_face_order_after_a_real_takeoff() {
    with_game(|list, ctx, team| {
        // A real airfield with a runway, and a jet that has no reserved space
        // as made: it flies, returns to base when idle, lands, reloads and
        // parks with no air locomotors.
        make(list, ctx, b"AirStrip", [200.0, 200.0, 0.0], team);
        let jet = make(list, ctx, b"Raptor", [120.0, 200.0, 0.0], team);
        let target = make(list, ctx, b"Target", [120.0, 400.0, 0.0], team);
        let (mut flew, mut parked) = (false, false);
        for _ in 0..2400 {
            frame(list, ctx);
            let state = ai_state(list, jet);
            let allow_air = state.jet.as_ref().expect("a jet").allow_air_loco;
            flew |= allow_air;
            if flew && !allow_air && matches!(machine_state(list, jet), AiStateId::Idle) {
                parked = true;
                break;
            }
        }
        assert!(parked, "the jet never parked at the airfield");
        let target_id = list.objects[target].id;

        // The parked jet stores the face order and starts its take-off.
        face(list, ctx, jet, Some(target), [0.0; 3]);
        let state = ai_state(list, jet);
        let jet_state = state.jet.as_ref().expect("a jet");
        assert_eq!(
            jet_state.most_recent_command,
            Some((AiCommand::FaceObject(target_id), CommandSource::Script))
        );
        assert!(jet_state.has_pending_command);
        assert!(jet_state.takeoff_in_progress);
        assert!(!matches!(machine_state(list, jet), AiStateId::Face { .. }));

        // The real take-off completes and the jet, idle in the air, replays
        // the pending order through `aiDoCommand`; the goal proves the face
        // ran, whether it is still turning or already idle again.
        let mut replayed = false;
        for _ in 0..600 {
            frame(list, ctx);
            let state = ai_state(list, jet);
            let machine = state.machine.as_ref().expect("a machine");
            if !state.jet.as_ref().expect("a jet").has_pending_command
                && machine.goal_object == target_id
            {
                replayed = true;
                break;
            }
        }
        assert!(replayed, "the pending face order was never replayed");
        let state = ai_state(list, jet);
        assert!(state.jet.as_ref().expect("a jet").allow_air_loco);
        assert!(!state.jet.as_ref().expect("a jet").has_pending_command);
    });
}

#[test]
fn landed_chinook_face_position_pends_then_takes_off() {
    with_game(|list, ctx, team| {
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        {
            let state = ai_state_mut(list, chinook);
            state.chinook = Some(ChinookFlightStatus::Landed);
            state.chinook_pending = Some((
                AiCommand::MoveTo([300.0, 300.0, 0.0]),
                CommandSource::Script,
            ));
            state.chinook_pending_repair = Some((INVALID_ID, CommandSource::Script));
            state.chinook_to_land = true;
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
        }

        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, chinook, None, goal);

        let state = ai_state(list, chinook);
        assert_eq!(
            state.chinook_pending,
            Some((AiCommand::FacePosition(goal), CommandSource::Script))
        );
        assert_eq!(state.chinook_pending_repair, None);
        assert!(!state.chinook_to_land);
        assert_eq!(state.chinook, Some(ChinookFlightStatus::TakingOff));
        assert!(matches!(
            machine_state(list, chinook),
            AiStateId::ChinookFlight { landing: false, .. }
        ));
        assert_eq!(state.last_command_source, CommandSource::Ai);

        // Reconstituting through `aiDoCommand` while still landed pends the
        // order again and takes off once more instead of facing.
        {
            let state = ai_state_mut(list, chinook);
            state.chinook = Some(ChinookFlightStatus::Landed);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
        }
        frame(list, ctx);
        let state = ai_state(list, chinook);
        assert_eq!(
            state.chinook_pending,
            Some((AiCommand::FacePosition(goal), CommandSource::Script))
        );
        assert_eq!(state.chinook, Some(ChinookFlightStatus::TakingOff));
        assert!(matches!(
            machine_state(list, chinook),
            AiStateId::ChinookFlight { landing: false, .. }
        ));

        // The take-off completes; the idle update reconstitutes the order.
        {
            let state = ai_state_mut(list, chinook);
            state.chinook = Some(ChinookFlightStatus::Flying);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
        }
        frame(list, ctx);
        let state = ai_state(list, chinook);
        assert_eq!(state.chinook_pending, None);
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_position, goal);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: false,
                can_turn_in_place: true,
            }
        ));
    });
}

#[test]
fn chinook_flight_leg_stores_face_without_state_change() {
    for status in [
        ChinookFlightStatus::TakingOff,
        ChinookFlightStatus::Landing,
        ChinookFlightStatus::DoingCombatDrop,
    ] {
        with_game(|list, ctx, team| {
            let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
            let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
            settle(list, ctx);
            let target_id = list.objects[target].id;
            let before = {
                let state = ai_state_mut(list, chinook);
                state.chinook = Some(status);
                state.chinook_pending = Some((
                    AiCommand::MoveTo([300.0, 300.0, 0.0]),
                    CommandSource::Script,
                ));
                state.chinook_pending_repair = Some((INVALID_ID, CommandSource::Script));
                (
                    state.machine.clone(),
                    state.last_command_source,
                    state.chinook_to_land,
                )
            };

            face(list, ctx, chinook, Some(target), [0.0; 3]);

            let state = ai_state(list, chinook);
            assert_eq!(
                state.chinook_pending,
                Some((AiCommand::FaceObject(target_id), CommandSource::Script))
            );
            assert_eq!(state.chinook_pending_repair, None);
            assert_eq!(state.chinook, Some(status));
            assert_eq!(state.machine, before.0);
            assert_eq!(state.last_command_source, before.1);
            assert_eq!(state.chinook_to_land, before.2);
            assert!(!matches!(
                machine_state(list, chinook),
                AiStateId::Face { .. }
            ));

            // Only once flying and idle does the update replay it.
            {
                let state = ai_state_mut(list, chinook);
                state.chinook = Some(ChinookFlightStatus::Flying);
                state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            }
            frame(list, ctx);
            let state = ai_state(list, chinook);
            assert_eq!(state.chinook_pending, None);
            let machine = state.machine.as_ref().expect("a machine");
            assert_eq!(machine.goal_object, target_id);
            assert!(matches!(
                machine.state,
                AiStateId::Face {
                    object: true,
                    can_turn_in_place: true,
                }
            ));
        });
    }
}

#[test]
fn face_object_target_gone_at_replay_goes_idle() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        settle(list, ctx);
        let target_id = list.objects[target].id;
        {
            let state = ai_state_mut(list, jet);
            state.jet.as_mut().expect("a jet").has_pending_command = true;
            state.jet.as_mut().expect("a jet").most_recent_command =
                Some((AiCommand::FaceObject(target_id), CommandSource::Script));
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
        }
        destroy_object(list, ctx, target).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(target_id).is_none(), "the target is gone");

        // `AIFaceState::onEnter` fails on a null goal and the machine's
        // failure transition enters `AI_IDLE`, whose `onEnter` is the
        // frame's only logic random draw:
        // `GameLogicRandomValue(0, IDLE_COUNTDOWN_DELAY)`.
        let mut expected = Random::from_state(ctx.random.state());
        expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
        update_objects(list, ctx).unwrap();
        // Exact stream equality catches a second draw or the wrong range.
        assert_eq!(ctx.random.state(), expected.state());

        let state = ai_state(list, jet);
        assert!(!state.jet.as_ref().expect("a jet").has_pending_command);
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(machine.state, AiStateId::Idle);
        assert_eq!(machine.goal_object, INVALID_ID);
        // The same frame's first idle update consumes the offset unless its
        // mood check comes sooner (`ai.rs:1119-1121`), so the random stream
        // is the observable record of the draw.
        assert_eq!(machine.idle_initial_sleep_offset, 0);
    });
}
