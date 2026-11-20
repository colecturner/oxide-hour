// `ProductionUpdate`'s parking-place exit: a jet's space is reserved when it
// is queued, the unit leaves on its hangar's internal bone and taxis out,
// while a helipad unit needs no door and moves to the airfield's pad. See
// reference/ea-ProductionUpdate.cpp:387-455 and :749-846, and
// reference/ea-ParkingPlaceBehavior.cpp:719-858.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState, TaxiMode};
use oxide_hour_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::production::{
    cancel_and_refund_all_production, production, production_module,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  AirborneTargetingHeight = 10
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Airfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  CommandSet = AirfieldSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object DooredAirfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  CommandSet = AirfieldSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
    NumDoorAnimations = 1
    DoorOpeningTime = 500
    DoorWaitOpenTime = 1000
    DoorCloseTime = 500
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Fighter
  KindOf = AIRCRAFT
  BuildCost = 100
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object HeliFighter
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  BuildCost = 100
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
CommandButton Command_Fighter
  Command = UNIT_BUILD
  Object = Fighter
End
CommandButton Command_HeliFighter
  Command = UNIT_BUILD
  Object = HeliFighter
End
CommandSet AirfieldSet
  1 = Command_Fighter
  2 = Command_HeliFighter
End
";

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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    players.players[human].can_build_units = true;
    players.players[human].can_build_base = true;
    players.players[human].energy_production = 1;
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = template(ctx, name);
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn parking_module(list: &ObjectList, airfield: usize) -> usize {
    list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

fn parking_state(
    list: &ObjectList,
    airfield: usize,
    module: usize,
) -> &oxide_hour_logic::module::ParkingPlace {
    let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
        unreachable!("a parking place");
    };
    state
}

/// The module's first update builds the spaces, all on the airfield's own
/// transform while no art is loaded.
fn build_parking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    airfield: usize,
    module: usize,
) {
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        if parking_state(list, airfield, module).got_info {
            return;
        }
    }
    panic!("the parking place never built its info");
}

/// The synthetic space's bones, which the exit path reads.
fn overwrite_space(list: &mut ObjectList, airfield: usize, module: usize) {
    let ModuleState::ParkingPlace(state) = &mut list.objects[airfield].modules[module].state else {
        unreachable!("a parking place");
    };
    let space = &mut state.spaces[0];
    space.hangar_start = [510.0, 500.0, 0.0];
    space.hangar_start_orient = 0.5;
    space.location = [520.0, 500.0, 0.0];
    space.orientation = 0.5;
    space.prep = [515.0, 500.0, 0.0];
    space.door = 0;
}

fn object_of_template(list: &ObjectList, template: usize) -> Option<usize> {
    list.objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == template)
}

fn ai_state(list: &ObjectList, object: usize) -> &AiStateId {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    &state.machine.as_ref().expect("a machine").state
}

fn press(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, airfield: usize, button: &[u8]) {
    let button = ctx.commands.find_button(button).expect("a button");
    do_command_button(list, ctx, airfield, button, CommandSource::Player).unwrap();
}

#[test]
fn a_queued_jet_leaves_on_its_hangar_bone_and_taxis_out() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        ctx.players.players[human].money = 1000;
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_parking(list, ctx, airfield, module);
        overwrite_space(list, airfield, module);

        press(list, ctx, airfield, b"Command_Fighter");
        let queued = production(list, ctx, airfield).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].exit_door, Some(0));
        assert!(queued.queue[0].parking_space_reserved);
        assert!(!queued.queue[0].exit_door_none_needed);
        assert_eq!(ctx.players.players[human].money, 900);

        let fighter = template(ctx, b"Fighter");
        let mut made = None;
        for _ in 0..300 {
            update_objects(list, ctx).unwrap();
            if let Some(jet) = object_of_template(list, fighter) {
                made = Some(jet);
                break;
            }
        }
        let jet = made.expect("the Fighter was never produced");
        let jet_id = list.objects[jet].id;

        assert_eq!(list.objects[jet].position, [510.0, 500.0, 0.0]);
        assert_eq!(list.objects[jet].orientation, 0.5);
        assert_eq!(list.objects[jet].producer, list.objects[airfield].id);
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, jet_id);
        assert!(!state.spaces[0].reserved_for_exit);
        assert!(matches!(
            ai_state(list, jet),
            AiStateId::Taxi(state) if state.mode == TaxiMode::FromHangar
        ));
        assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
    });
}

#[test]
fn cancelling_a_queued_jet_releases_the_parking_space_and_refunds() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        ctx.players.players[human].money = 1000;
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_parking(list, ctx, airfield, module);
        overwrite_space(list, airfield, module);

        press(list, ctx, airfield, b"Command_Fighter");
        let queued = production(list, ctx, airfield).unwrap();
        assert_eq!(queued.queue[0].exit_door, Some(0));
        assert!(queued.queue[0].parking_space_reserved);
        assert!(parking_state(list, airfield, module).spaces[0].reserved_for_exit);

        let production_module =
            production_module(list, ctx, airfield).expect("a production module");
        cancel_and_refund_all_production(list, ctx, airfield, production_module);

        assert_eq!(ctx.players.players[human].money, 1000);
        assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);
    });
}

#[test]
fn a_helipad_unit_needs_no_door_and_moves_to_the_airfields_pad() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        ctx.players.players[human].money = 1000;
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        set_orientation(list, ctx, airfield, 0.25).unwrap();
        let module = parking_module(list, airfield);
        build_parking(list, ctx, airfield, module);
        overwrite_space(list, airfield, module);

        press(list, ctx, airfield, b"Command_HeliFighter");
        let queued = production(list, ctx, airfield).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].exit_door, None);
        assert!(!queued.queue[0].parking_space_reserved);
        assert_eq!(ctx.players.players[human].money, 900);

        let heli = template(ctx, b"HeliFighter");
        let mut made = None;
        for _ in 0..300 {
            update_objects(list, ctx).unwrap();
            if let Some(object) = object_of_template(list, heli) {
                made = Some(object);
                break;
            }
        }
        let heli = made.expect("the HeliFighter was never produced");

        // No space was reserved or taken, and the unit stands on the
        // airfield's own transform because no `HeliPark01` bone exists.
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);
        assert_eq!(list.objects[heli].position, [500.0, 500.0, 0.0]);
        assert_eq!(list.objects[heli].orientation, 0.25);
        assert!(matches!(ai_state(list, heli), AiStateId::MoveTo(_)));
        assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
    });
}

#[test]
fn a_doored_airfield_waits_open_for_a_jet_but_not_for_a_helipad_unit() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        ctx.players.players[human].money = 2000;

        // A helipad unit needs no door, so on a fresh doored airfield no
        // door animation starts and the unit is made as soon as its build
        // completes.
        let heli_airfield = spawn(list, ctx, b"DooredAirfield", team, [300.0, 300.0, 0.0]);
        let heli_module = parking_module(list, heli_airfield);
        build_parking(list, ctx, heli_airfield, heli_module);
        overwrite_space(list, heli_airfield, heli_module);
        press(list, ctx, heli_airfield, b"Command_HeliFighter");
        let heli = template(ctx, b"HeliFighter");
        let mut made = false;
        for _ in 0..300 {
            update_objects(list, ctx).unwrap();
            let doors = production(list, ctx, heli_airfield).unwrap().doors;
            assert!(
                doors
                    .iter()
                    .all(|d| d.opened_frame == 0 && d.wait_open_frame == 0 && d.closed_frame == 0),
                "a helipad unit waited on a door animation"
            );
            if object_of_template(list, heli).is_some() {
                made = true;
                break;
            }
        }
        assert!(made, "the HeliFighter was never produced");
        let state = parking_state(list, heli_airfield, heli_module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);

        // A jet holds the one space of its own doored airfield and must wait
        // for door 0 to be waiting open before it appears.
        let airfield = spawn(list, ctx, b"DooredAirfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_parking(list, ctx, airfield, module);
        overwrite_space(list, airfield, module);
        press(list, ctx, airfield, b"Command_Fighter");
        let fighter = template(ctx, b"Fighter");
        let mut opened_frame = None;
        let mut created_frame = None;
        for _ in 0..300 {
            let frame = ctx.frame;
            update_objects(list, ctx).unwrap();
            let door = production(list, ctx, airfield).unwrap().doors[0];
            let exists = object_of_template(list, fighter).is_some();
            if opened_frame.is_none() && door.opened_frame != 0 {
                assert!(!exists, "the jet left before its door was open");
                opened_frame = Some(frame);
            }
            if exists {
                created_frame = Some(frame);
                break;
            }
        }
        let opened = opened_frame.expect("door 0 never opened");
        let created = created_frame.expect("the Fighter was never produced");
        assert!(
            created > opened,
            "the jet was made before the door had waited open"
        );
        // `DoorOpeningTime = 500` milliseconds is fifteen frames; the unit
        // is made on a later frame, after the door has reached waiting-open.
        assert!(created - opened > 15);
        assert_eq!(
            production(list, ctx, airfield).unwrap().doors[0].wait_open_frame,
            created
        );
        assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
        assert_eq!(
            list.objects[object_of_template(list, fighter).unwrap()].producer,
            list.objects[airfield].id
        );
    });
}
