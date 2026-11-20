// A jet or flying Chinook whose `aiDoCommand` passes a face command to
// `AIUpdateInterface` enters `AI_FACE_OBJECT`/`AI_FACE_POSITION`; a command
// already waiting is replaced. A command given during a flight leg, or to a
// grounded craft that must take off first, is kept pending in the command
// storage and replayed through `aiDoCommand` once the update is idle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::evacuate::ai_move_to_and_evacuate;
use oxide_hour_logic::ai::face::ai_face_command;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiCommand, AiState, AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType,
    ModuleState,
};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::{partition, pathfind};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::f32::consts::FRAC_PI_2;
use std::io;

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
Locomotor Cruise
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  MinSpeed = 10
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
Object CruiseJet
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
  Locomotor = SET_NORMAL Cruise
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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
  Locomotor = SET_NORMAL Rotor
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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
) -> io::Result<()> {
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
}

#[test]
fn an_airborne_jet_faces_a_target_object_and_turns_in_place() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        // The first update is the real lifecycle entry point that finds the
        // producer location and chooses the air locomotor.
        settle(list, ctx);
        let state = ai_state(list, jet);
        assert!(state.jet.as_ref().expect("a jet").allow_air_loco);
        assert!(state.current_locomotor.is_some());
        assert_eq!(list.objects[jet].orientation, 0.0);

        face(list, ctx, jet, Some(target), [0.0; 3]).unwrap();
        let machine = ai_state(list, jet).machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_object, list.objects[target].id);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: true,
                can_turn_in_place: true,
            }
        ));

        // The command wakes the AI for the next frame; then
        // `AIFaceState::update` runs: MinSpeed 0 turns in place.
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
        let angle = list.objects[jet].orientation;
        assert!((angle - FRAC_PI_2).abs() < 0.035, "{angle}");
    });
}

#[test]
fn a_flying_chinook_faces_a_position_and_turns_in_place() {
    with_game(|list, ctx, team| {
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        let state = ai_state(list, chinook);
        assert_eq!(state.chinook, Some(ChinookFlightStatus::Flying));
        assert!(state.current_locomotor.is_some());
        assert_eq!(list.objects[chinook].orientation, 0.0);

        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, chinook, None, goal).unwrap();
        let machine = ai_state(list, chinook).machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_position, goal);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: false,
                can_turn_in_place: true,
            }
        ));

        frame(list, ctx);
        frame(list, ctx);
        match ai_state(list, chinook).locomotor_goal {
            LocomotorGoalType::Angle(angle) => {
                assert!((angle - FRAC_PI_2).abs() < 1e-4, "{angle}");
            }
            ref other => panic!("not an angle goal: {other:?}"),
        }

        let mut idled = false;
        for _ in 0..120 {
            frame(list, ctx);
            if machine_state(list, chinook) == &AiStateId::Idle {
                idled = true;
                break;
            }
        }
        assert!(idled);
        let angle = list.objects[chinook].orientation;
        assert!((angle - FRAC_PI_2).abs() < 0.035, "{angle}");
    });
}

#[test]
fn a_flying_chinook_leaves_its_evacuation_leg_to_face() {
    with_game(|list, ctx, team| {
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        assert_eq!(
            ai_state(list, chinook).chinook,
            Some(ChinookFlightStatus::Flying)
        );
        let module = ai_module(list, chinook);
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            module,
            [300.0, 300.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(
            machine_state(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));

        // A Chinook's evacuation leg does not lock its machine; the face
        // command clears it just as the base update would.
        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, chinook, None, goal).unwrap();
        assert!(matches!(
            machine_state(list, chinook),
            AiStateId::Face {
                object: false,
                can_turn_in_place: true,
            }
        ));
        assert_eq!(
            ai_state(list, chinook)
                .machine
                .as_ref()
                .expect("a machine")
                .goal_position,
            goal
        );
    });
}

#[test]
fn a_jet_that_cannot_turn_in_place_faces_with_a_position_goal() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"CruiseJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        settle(list, ctx);
        assert!(
            ai_state(list, jet)
                .jet
                .as_ref()
                .expect("a jet")
                .allow_air_loco
        );

        face(list, ctx, jet, Some(target), [0.0; 3]).unwrap();
        assert!(matches!(
            machine_state(list, jet),
            AiStateId::Face {
                object: true,
                can_turn_in_place: false,
            }
        ));

        // `AIFaceState::update`: a nonzero MinSpeed heads for the place.
        frame(list, ctx);
        frame(list, ctx);
        assert_eq!(
            ai_state(list, jet).locomotor_goal,
            LocomotorGoalType::PositionExplicit(list.objects[target].position)
        );
    });
}

#[test]
fn a_landed_chinook_keeps_a_face_order_and_takes_off() {
    with_game(|list, ctx, team| {
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        ai_state_mut(list, chinook).chinook = Some(ChinookFlightStatus::Landed);
        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, chinook, None, goal).unwrap();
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
    });
}

#[test]
fn a_chinook_in_a_flight_leg_keeps_the_face_order_pending() {
    for status in [
        ChinookFlightStatus::TakingOff,
        ChinookFlightStatus::Landing,
        ChinookFlightStatus::DoingCombatDrop,
    ] {
        with_game(|list, ctx, team| {
            let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
            frame(list, ctx);
            let before = ai_state_mut(list, chinook).machine.clone();
            ai_state_mut(list, chinook).chinook = Some(status);
            let goal = [100.0, 200.0, 0.0];
            face(list, ctx, chinook, None, goal).unwrap();
            let state = ai_state(list, chinook);
            assert_eq!(
                state.chinook_pending,
                Some((AiCommand::FacePosition(goal), CommandSource::Script))
            );
            assert_eq!(state.chinook, Some(status));
            assert_eq!(state.machine, before);
        });
    }
}

#[test]
fn a_flying_chinook_with_a_pending_command_replaces_it_and_faces() {
    with_game(|list, ctx, team| {
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        ai_state_mut(list, chinook).chinook_pending = Some((
            AiCommand::MoveTo([300.0, 300.0, 0.0]),
            CommandSource::Script,
        ));
        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, chinook, None, goal).unwrap();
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
fn a_jet_that_may_not_fly_keeps_a_face_order_and_takes_off() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        ai_state_mut(list, jet)
            .jet
            .as_mut()
            .expect("a jet")
            .allow_air_loco = false;
        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, jet, None, goal).unwrap();
        let state = ai_state(list, jet);
        let jet_state = state.jet.as_ref().expect("a jet");
        assert_eq!(
            jet_state.most_recent_command,
            Some((AiCommand::FacePosition(goal), CommandSource::Script))
        );
        assert!(jet_state.has_pending_command);
        // `TAKING_OFF_AWAIT_CLEARANCE` with `NeedsRunway` default true.
        assert!(matches!(
            machine_state(list, jet),
            AiStateId::AwaitingRunway { landing: false }
        ));
    });
}

#[test]
fn a_jet_in_a_takeoff_or_landing_keeps_the_face_order_pending() {
    for (takeoff, landing) in [(true, false), (false, true)] {
        with_game(|list, ctx, team| {
            let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
            frame(list, ctx);
            let jet_state = ai_state_mut(list, jet).jet.as_mut().expect("a jet");
            jet_state.takeoff_in_progress = takeoff;
            jet_state.landing_in_progress = landing;
            let before = ai_state(list, jet).machine.clone();
            let goal = [100.0, 200.0, 0.0];
            face(list, ctx, jet, None, goal).unwrap();
            let state = ai_state(list, jet);
            let jet_state = state.jet.as_ref().expect("a jet");
            assert_eq!(
                jet_state.most_recent_command,
                Some((AiCommand::FacePosition(goal), CommandSource::Script))
            );
            assert!(jet_state.has_pending_command);
            assert_eq!(state.machine, before);
        });
    }
}

#[test]
fn a_jet_with_a_pending_command_replaces_it_and_faces() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        let jet_state = ai_state_mut(list, jet).jet.as_mut().expect("a jet");
        jet_state.has_pending_command = true;
        jet_state.most_recent_command = Some((
            AiCommand::MoveTo([300.0, 300.0, 0.0]),
            CommandSource::Script,
        ));
        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, jet, None, goal).unwrap();
        let state = ai_state(list, jet);
        assert!(!state.jet.as_ref().expect("a jet").has_pending_command);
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
fn a_jet_without_a_current_locomotor_faces_without_turning_in_place() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        ai_state_mut(list, jet).current_locomotor = None;
        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, jet, None, goal).unwrap();
        let machine = ai_state(list, jet).machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_position, goal);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: false,
                can_turn_in_place: false,
            }
        ));
        frame(list, ctx);
        frame(list, ctx);
        assert_eq!(
            ai_state(list, jet).locomotor_goal,
            LocomotorGoalType::PositionExplicit(goal)
        );
    });
}
