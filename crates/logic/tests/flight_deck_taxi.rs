// `JetOrHeliTaxiState::onEnter` and `update` on a flight deck, and a
// returning jet's search for one: a carrier's jet lands over its runway's
// taxi bones and moves to its best space, takes off from the runway start,
// and reserves a space when its old airfield is gone. A land airfield's
// path stays as it was, and a helipad craft lands at the deck's approach
// height.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::jet::enter_taxi_state;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::flight_deck::calc_best_parking_assignment;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, FlightDeck, ModuleState, TaxiMode};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
Object TaxiCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 2
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    Runway2Spaces = R2S1 R2S2
    ApproachHeight = 50
    LandingDeckHeightOffset = 45
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object TaxiAirfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object TaxiJet
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object TaxiHeli
  KindOf = PRODUCED_AT_HELIPAD
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
    ReturnToBaseIdleTime = 1000000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    let team = players.players[human].default_team.expect("a team");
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
    f(&mut list, &mut ctx, team);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn id(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object].id
}

fn deck(list: &ObjectList, carrier: usize) -> &FlightDeck {
    list.objects[carrier]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(state) => state.flight_deck.as_ref(),
            _ => None,
        })
        .expect("a flight deck")
}

fn deck_mut(list: &mut ObjectList, carrier: usize) -> &mut FlightDeck {
    list.objects[carrier]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(state) => state.flight_deck.as_mut(),
            _ => None,
        })
        .expect("a flight deck")
}

fn deck_module(list: &ObjectList, carrier: usize) -> usize {
    list.objects[carrier]
        .modules
        .iter()
        .position(|m| match &m.state {
            ModuleState::Ai(state) => state.flight_deck.is_some(),
            _ => false,
        })
        .expect("a flight deck module")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn jet_ai(list: &ObjectList, jet: usize) -> &AiState {
    match &list.objects[jet].modules[ai_module(list, jet)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn jet_ai_mut(list: &mut ObjectList, jet: usize) -> &mut AiState {
    let module = ai_module(list, jet);
    match &mut list.objects[jet].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

/// The path's linked nodes, from its head to its tail.
fn path_positions(list: &ObjectList, jet: usize) -> Vec<[f32; 3]> {
    let path = jet_ai(list, jet).path.as_ref().expect("a path");
    let mut positions = Vec::new();
    let mut at = path.first();
    while let Some(node) = at {
        positions.push(path.nodes[node].position);
        at = path.nodes[node].next;
    }
    positions
}

/// Make a carrier and run its first updates, which build its spaces and
/// runways.
fn make_carrier(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let carrier = new_object(list, ctx, template(ctx, b"TaxiCarrier"), Some(team), 0).unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    assert!(deck(list, carrier).got_info);
    carrier
}

/// A jet produced by the carrier, parked in the given deck space.
fn make_deck_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
    space: usize,
    pos: [f32; 3],
) -> (usize, usize) {
    let jet = new_object(list, ctx, template(ctx, b"TaxiJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, pos).unwrap();
    list.objects[jet].producer = id(list, carrier);
    list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");
    deck_mut(list, carrier).spaces[space].object_in_space = id(list, jet);
    (jet, ai_module(list, jet))
}

/// A jet produced by a land airfield.
fn make_land_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    airfield: usize,
    pos: [f32; 3],
) -> (usize, usize) {
    let jet = new_object(list, ctx, template(ctx, b"TaxiJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, pos).unwrap();
    list.objects[jet].producer = id(list, airfield);
    (jet, ai_module(list, jet))
}

#[test]
fn a_deck_jet_taxis_over_its_runway_bones_to_its_best_space() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        // The spaces are row-major: runway 1's first space is index 0 and its
        // second is index 2. Put the runway's taxi bones and both preps where
        // the assertions can tell them apart.
        {
            let d = deck_mut(list, carrier);
            d.runways[0].taxi = vec![[105.0, 100.0, 0.0], [107.0, 100.0, 0.0]];
            d.runways[0].start = [130.0, 100.0, 0.0];
            d.spaces[0].prep = [110.0, 100.0, 0.0];
            d.spaces[2].prep = [115.0, 100.0, 0.0];
        }
        let (jet, module) = make_deck_jet(list, ctx, team, carrier, 2, [115.0, 100.0, 0.0]);
        let jet_id = id(list, jet);

        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::ToParking).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [
                [115.0, 100.0, 0.0],
                [105.0, 100.0, 0.0],
                [107.0, 100.0, 0.0],
                [110.0, 100.0, 0.0],
            ]
        );
        let d = deck(list, carrier);
        assert_eq!(d.spaces[0].object_in_space, jet_id);
        assert_eq!(d.spaces[2].object_in_space, INVALID_ID);

        // From the front space it starts down the runway, with no stop at the
        // prep point it already occupies.
        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::FromParking).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [[115.0, 100.0, 0.0], [130.0, 100.0, 0.0]]
        );
    });
}

#[test]
fn a_deck_jet_reserved_for_takeoff_does_not_taxi_to_the_runway_start() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        {
            let d = deck_mut(list, carrier);
            d.runways[0].start = [130.0, 100.0, 0.0];
            d.spaces[0].prep = [110.0, 100.0, 0.0];
        }
        let (jet, module) = make_deck_jet(list, ctx, team, carrier, 0, [110.0, 100.0, 0.0]);
        let jet_id = id(list, jet);
        // The takeoff clearance reserves the runway before the jet taxis from
        // its space, which makes the runway start its prep point in PPInfo.
        deck_mut(list, carrier).runways[0].in_use_by_for_takeoff = jet_id;

        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::FromParking).unwrap());
        assert_eq!(path_positions(list, jet), [[110.0, 100.0, 0.0]]);
    });
}

#[test]
fn a_land_airfield_jet_keeps_its_prep_intermediate_and_parking_path() {
    with_game(|list, ctx, team| {
        let airfield =
            new_object(list, ctx, template(ctx, b"TaxiAirfield"), Some(team), 0).unwrap();
        set_position(list, ctx, airfield, [100.0, 100.0, 0.0]).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        {
            let module = list.objects[airfield]
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
                .expect("a parking place");
            match &mut list.objects[airfield].modules[module].state {
                ModuleState::ParkingPlace(state) => {
                    state.got_info = true;
                    state.spaces[0].prep = [110.0, 100.0, 0.0];
                    state.spaces[0].location = [130.0, 120.0, 0.0];
                    state.spaces[0].orientation = 0.0;
                    state.runways[0].start = [140.0, 100.0, 0.0];
                    state.runways[0].end = [150.0, 100.0, 0.0];
                }
                _ => unreachable!("a parking place"),
            }
        }
        let (jet, module) = make_land_jet(list, ctx, team, airfield, [100.0, 100.0, 0.0]);

        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::ToParking).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [
                [100.0, 100.0, 0.0],
                [110.0, 100.0, 0.0],
                [110.0, 120.0, 0.0],
                [130.0, 120.0, 0.0],
            ]
        );

        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::FromParking).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [
                [100.0, 100.0, 0.0],
                [110.0, 120.0, 0.0],
                [110.0, 100.0, 0.0],
                [140.0, 100.0, 0.0],
            ]
        );

        // The deck-height branch looks only at the status, as in EA, so a
        // land-airfield producer still sends it straight to the runway start.
        list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");
        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::FromParking).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [[100.0, 100.0, 0.0], [140.0, 100.0, 0.0]]
        );
    });
}

#[test]
fn the_best_assignment_does_not_jump_a_blocked_space() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].prep = [110.0, 100.0, 0.0];
            d.spaces[2].prep = [115.0, 100.0, 0.0];
        }
        // The front jet is idle, so it will not give its space up.
        let (front, _front_module) =
            make_deck_jet(list, ctx, team, carrier, 0, [110.0, 100.0, 0.0]);
        let (back, _back_module) = make_deck_jet(list, ctx, team, carrier, 2, [115.0, 100.0, 0.0]);
        let (front_id, back_id) = (id(list, front), id(list, back));

        let best = calc_best_parking_assignment(list, carrier, deck_module(list, carrier), back_id)
            .unwrap()
            .expect("a space");
        assert!(!best.promoted);
        assert_eq!(best.pos, [115.0, 100.0, 0.0]);
        let d = deck(list, carrier);
        assert_eq!(d.spaces[0].object_in_space, front_id);
        assert_eq!(d.spaces[2].object_in_space, back_id);
    });
}

#[test]
fn a_taxi_update_appends_the_best_assignment_on_a_deck() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].prep = [110.0, 100.0, 0.0];
            d.spaces[2].prep = [115.0, 100.0, 0.0];
            // The first creation point is where it stands; the rest of the
            // creation points are the way from the hangar.
            d.runways[0].creation = vec![[100.0, 100.0, 0.0], [20.0, 20.0, 0.0], [30.0, 30.0, 0.0]];
        }
        let (jet, module) = make_deck_jet(list, ctx, team, carrier, 2, [100.0, 100.0, 0.0]);
        let jet_id = id(list, jet);

        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::FromHangar).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [
                [100.0, 100.0, 0.0],
                [20.0, 20.0, 0.0],
                [30.0, 30.0, 0.0],
                [115.0, 100.0, 0.0],
            ]
        );

        // A new module wakes on the next frame; that taxi update promotes it
        // and appends the new space's prep to its path.
        let mut promoted = false;
        for _ in 0..4 {
            update_objects(list, ctx).expect("the taxi update appends rather than aborting");
            if deck(list, carrier).spaces[0].object_in_space == jet_id {
                promoted = true;
                break;
            }
        }
        assert!(promoted, "the taxi update promoted the jet");
        assert_eq!(
            path_positions(list, jet),
            [
                [100.0, 100.0, 0.0],
                [20.0, 20.0, 0.0],
                [30.0, 30.0, 0.0],
                [115.0, 100.0, 0.0],
                [110.0, 100.0, 0.0],
            ]
        );
        let d = deck(list, carrier);
        assert_eq!(d.spaces[0].object_in_space, jet_id);
        assert_eq!(d.spaces[2].object_in_space, INVALID_ID);
    });
}

#[test]
fn a_returning_jet_finds_and_reserves_a_carrier_space() {
    with_game(|list, ctx, team| {
        // The nearer carrier is full; the farther one has room.
        let full = new_object(list, ctx, template(ctx, b"TaxiCarrier"), Some(team), 0).unwrap();
        set_position(list, ctx, full, [150.0, 100.0, 0.0]).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        for space in 0..4 {
            let _ = make_deck_jet(list, ctx, team, full, space, [150.0, 100.0, 0.0]);
        }
        let free = new_object(list, ctx, template(ctx, b"TaxiCarrier"), Some(team), 0).unwrap();
        set_position(list, ctx, free, [300.0, 100.0, 0.0]).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();

        let jet = new_object(list, ctx, template(ctx, b"TaxiJet"), Some(team), 0).unwrap();
        set_position(list, ctx, jet, [100.0, 100.0, 0.0]).unwrap();
        let jet_id = id(list, jet);
        // No live producer: once its idle time is up it returns for landing,
        // and the real entry calls findSuitableAirfield.
        jet_ai_mut(list, jet)
            .jet
            .as_mut()
            .unwrap()
            .return_to_base_frame = ctx.frame;

        let mut found = false;
        for _ in 0..4 {
            update_objects(list, ctx).expect("finding a carrier does not stop the frame");
            if list.objects[jet].producer != INVALID_ID {
                found = true;
                break;
            }
        }
        assert!(found, "the returning jet found an airfield");
        assert_eq!(list.objects[jet].producer, id(list, free));
        assert!(
            deck(list, free)
                .spaces
                .iter()
                .any(|space| space.object_in_space == jet_id),
            "the free carrier reserved a space"
        );
        assert!(
            deck(list, full)
                .spaces
                .iter()
                .all(|space| space.object_in_space != jet_id),
            "the full carrier was skipped"
        );
    });
}

#[test]
fn a_carrier_with_no_free_space_is_skipped() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        for space in 0..4 {
            let _ = make_deck_jet(list, ctx, team, carrier, space, [100.0, 100.0, 0.0]);
        }
        let jet = new_object(list, ctx, template(ctx, b"TaxiJet"), Some(team), 0).unwrap();
        set_position(list, ctx, jet, [100.0, 100.0, 0.0]).unwrap();
        let jet_id = id(list, jet);
        jet_ai_mut(list, jet)
            .jet
            .as_mut()
            .unwrap()
            .return_to_base_frame = ctx.frame;

        // Failing to find one is not an error and reserves nothing.
        for _ in 0..4 {
            update_objects(list, ctx).expect("a full carrier does not stop the frame");
        }
        assert_eq!(list.objects[jet].producer, INVALID_ID);
        assert!(
            deck(list, carrier)
                .spaces
                .iter()
                .all(|space| space.object_in_space != jet_id),
            "the full carrier reserved nothing"
        );
    });
}

#[test]
fn a_helipad_landing_uses_the_deck_approach_height() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let heli = new_object(list, ctx, template(ctx, b"TaxiHeli"), Some(team), 0).unwrap();
        set_position(list, ctx, heli, [100.0, 100.0, 10.0]).unwrap();
        list.objects[heli].producer = id(list, carrier);
        {
            let state = jet_ai_mut(list, heli);
            state.jet.as_mut().unwrap().landing_pos_for_helipad = [100.0, 100.0, 10.0];
            state.machine.as_mut().unwrap().state = AiStateId::ParkOrient;
        }

        // A new module wakes on the next frame: ParkOrient succeeds on it and
        // the Landing that follows is the heli flight whose approach we want.
        let mut reached = false;
        for _ in 0..4 {
            update_objects(list, ctx)
                .expect("a helipad landing on a carrier does not stop the frame");
            if matches!(
                jet_ai(list, heli).machine.as_ref().unwrap().state,
                AiStateId::HeliFlight(_)
            ) {
                reached = true;
                break;
            }
        }
        assert!(reached, "the heli reached its landing");
        let state = jet_ai(list, heli);
        let AiStateId::HeliFlight(flight) = &state.machine.as_ref().unwrap().state else {
            panic!(
                "a heli flight, not {:?}",
                state.machine.as_ref().unwrap().state
            );
        };
        assert!(flight.landing);
        // The stock carrier's ApproachHeight 50 plus LandingDeckHeightOffset 45.
        assert_eq!(flight.path[0], [100.0, 100.0, 105.0]);
        assert_eq!(flight.path[1], [100.0, 100.0, 10.0]);
    });
}
