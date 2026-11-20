// A jet's or flying Chinook's `aiDoCommand` passes a face command to
// `AIUpdateInterface`, replacing a command already waiting outside a flight
// leg. A jet first finds its producer location and a Chinook forgets its
// airfield for healing before the command gate. A computer player's sleeping
// unit ignores the order. A missing current locomotor is not a stop:
// `AIFaceState::onEnter` simply cannot turn in place.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chinook::ai_get_repaired;
use iron_dunes_logic::ai::face::ai_face_command;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiCommand, AiState, AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType,
    ModuleState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::f32::consts::FRAC_PI_2;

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
Object Airfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
    HealAmountPerSecond = 60
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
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

fn assert_turns_to_north(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    frame(list, ctx);
    frame(list, ctx);
    match ai_state(list, object).locomotor_goal {
        LocomotorGoalType::Angle(angle) => {
            assert!((angle - FRAC_PI_2).abs() < 1e-4, "{angle}");
        }
        ref other => panic!("not an angle goal: {other:?}"),
    }
    let mut idled = false;
    for _ in 0..120 {
        frame(list, ctx);
        if machine_state(list, object) == &AiStateId::Idle {
            idled = true;
            break;
        }
    }
    assert!(idled);
    let angle = list.objects[object].orientation;
    assert!((angle - FRAC_PI_2).abs() < 0.035, "{angle}");
}

#[test]
fn a_jet_with_a_pending_command_replaces_it_and_faces_the_target() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        settle(list, ctx);
        let jet_state = ai_state_mut(list, jet).jet.as_mut().expect("a jet");
        jet_state.has_pending_command = true;
        jet_state.most_recent_command = Some((
            AiCommand::MoveTo([300.0, 300.0, 0.0]),
            CommandSource::Script,
        ));

        face(list, ctx, jet, Some(target), [0.0; 3]);

        let jet_state = ai_state(list, jet).jet.as_ref().expect("a jet");
        assert!(!jet_state.has_pending_command);
        assert_eq!(jet_state.pending_command(), None);
        let machine = ai_state(list, jet).machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_object, list.objects[target].id);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: true,
                can_turn_in_place: true,
            }
        ));
        assert_turns_to_north(list, ctx, jet);
    });
}

#[test]
fn a_jet_without_a_current_locomotor_faces_the_position_without_turning_in_place() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        ai_state_mut(list, jet).current_locomotor = None;

        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, jet, None, goal);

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

#[test]
fn a_jet_ordered_to_face_before_its_first_update_finds_its_producer_location() {
    with_game(|list, ctx, team| {
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        {
            let jet_state = ai_state(list, jet).jet.as_ref().expect("a jet");
            assert!(!jet_state.has_producer_location);
            assert!(!jet_state.allow_air_loco);
        }

        face(list, ctx, jet, Some(target), [0.0; 3]);

        let jet_state = ai_state(list, jet).jet.as_ref().expect("a jet");
        assert!(jet_state.has_producer_location);
        assert!(jet_state.allow_air_loco);
        assert!(matches!(
            machine_state(list, jet),
            AiStateId::Face {
                object: true,
                can_turn_in_place: true,
            }
        ));
        assert_turns_to_north(list, ctx, jet);
    });
}

#[test]
fn a_flying_chinook_ordered_to_face_forgets_its_repair_airfield() {
    with_game(|list, ctx, team| {
        let airfield = make(list, ctx, b"Airfield", [300.0, 300.0, 0.0], team);
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 40.0], team);
        attempt_damage(
            list,
            ctx,
            chinook,
            &DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 40.0,
                kill: false,
                status_type: 0,
            },
        )
        .unwrap();
        let airfield_id = list.objects[airfield].id;
        ai_get_repaired(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            airfield_id,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(ai_state(list, chinook).airfield_for_healing, airfield_id);
        assert_eq!(
            ai_state(list, chinook).chinook,
            Some(ChinookFlightStatus::Flying)
        );

        let goal = [100.0, 200.0, 0.0];
        face(list, ctx, chinook, None, goal);

        let state = ai_state(list, chinook);
        assert_eq!(state.airfield_for_healing, INVALID_ID);
        assert_eq!(state.chinook_pending, None);
        assert_eq!(state.chinook_pending_repair, None);
        assert!(!state.chinook_to_land);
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
fn a_sleeping_computer_jet_keeps_its_pending_command_and_does_not_face() {
    with_game(|list, ctx, team| {
        ctx.players.players[1].player_type = PlayerType::Computer;
        let jet = make(list, ctx, b"TurnJet", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        settle(list, ctx);
        let state = ai_state_mut(list, jet);
        state.attitude = -2; // `AI_SLEEP`.
        state.jet.as_mut().expect("a jet").has_pending_command = true;
        state.jet.as_mut().expect("a jet").most_recent_command = Some((
            AiCommand::MoveTo([300.0, 300.0, 0.0]),
            CommandSource::Script,
        ));
        let before_machine = ai_state(list, jet).machine.clone();
        let before_source = ai_state(list, jet).last_command_source;

        face(list, ctx, jet, Some(target), [0.0; 3]);

        let state = ai_state(list, jet);
        assert!(state.jet.as_ref().expect("a jet").has_pending_command);
        assert_eq!(state.machine, before_machine);
        assert_eq!(state.last_command_source, before_source);
    });
}

#[test]
fn a_sleeping_computer_chinook_forgets_its_airfield_but_keeps_its_pending_command() {
    with_game(|list, ctx, team| {
        ctx.players.players[1].player_type = PlayerType::Computer;
        let airfield = make(list, ctx, b"Airfield", [300.0, 300.0, 0.0], team);
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        settle(list, ctx);
        let airfield_id = list.objects[airfield].id;
        let state = ai_state_mut(list, chinook);
        state.attitude = -2; // `AI_SLEEP`.
        state.airfield_for_healing = airfield_id;
        state.chinook_pending = Some((
            AiCommand::MoveTo([300.0, 300.0, 0.0]),
            CommandSource::Script,
        ));
        let before_machine = ai_state(list, chinook).machine.clone();
        let before_source = ai_state(list, chinook).last_command_source;

        face(list, ctx, chinook, None, [100.0, 200.0, 0.0]);

        let state = ai_state(list, chinook);
        assert_eq!(state.airfield_for_healing, INVALID_ID);
        assert!(state.chinook_pending.is_some());
        assert_eq!(state.machine, before_machine);
        assert_eq!(state.last_command_source, before_source);
    });
}

#[test]
fn a_flying_chinook_with_a_pending_command_replaces_it_and_faces_the_target() {
    with_game(|list, ctx, team| {
        let chinook = make(list, ctx, b"Airlifter", [100.0, 100.0, 0.0], team);
        let target = make(list, ctx, b"Target", [100.0, 200.0, 0.0], team);
        settle(list, ctx);
        assert_eq!(
            ai_state(list, chinook).chinook,
            Some(ChinookFlightStatus::Flying)
        );
        let target_id = list.objects[target].id;
        let state = ai_state_mut(list, chinook);
        state.chinook_pending = Some((
            AiCommand::MoveTo([300.0, 300.0, 0.0]),
            CommandSource::Script,
        ));
        state.chinook_pending_repair = Some((target_id, CommandSource::Script));
        state.chinook_to_land = true;

        face(list, ctx, chinook, Some(target), [0.0; 3]);

        let state = ai_state(list, chinook);
        assert_eq!(state.chinook_pending, None);
        assert_eq!(state.chinook_pending_repair, None);
        assert!(!state.chinook_to_land);
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(machine.goal_object, list.objects[target].id);
        assert!(matches!(
            machine.state,
            AiStateId::Face {
                object: true,
                can_turn_in_place: true,
            }
        ));
        assert_turns_to_north(list, ctx, chinook);
    });
}
