// `FlightDeckBehavior`'s runway reservations: a jet with a space may reserve
// its runway. Takeoff looks only at the front row of spaces, landing at
// every space; a runway another jet holds for the same purpose refuses until
// it is released, and a dead jet's reservation is purged before either
// answer. A carrier has no takeoff line to transfer its reservation to.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::flight_deck::{
    release_runway, reserve_runway, runway_reservation,
    transfer_runway_reservation_to_next_in_line_for_takeoff, RunwayReservationType,
};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{FlightDeck, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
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
Object ReservationCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 2
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    Runway2Spaces = R2S1 R2S2
    Runway1Takeoff = R1TakeoffStart R1TakeoffEnd
    Runway1Landing = R1LandingStart R1LandingEnd
    Runway1Taxi = R1Taxi
    Runway1Creation = R1Creation
    Runway2Takeoff = R2TakeoffStart R2TakeoffEnd
    Runway2Landing = R2LandingStart R2LandingEnd
    Runway2Taxi = R2Taxi
    Runway2Creation = R2Creation
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object ReservationJet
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

fn make_carrier(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let carrier = new_object(
        list,
        ctx,
        template(ctx, b"ReservationCarrier"),
        Some(team),
        0,
    )
    .unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    // New update modules wake at frame 1, so the deck builds its spaces on
    // the second update.
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    assert!(deck(list, carrier).got_info);
    carrier
}

fn make_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
) -> usize {
    let jet = new_object(list, ctx, template(ctx, b"ReservationJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, [100.0, 100.0, 0.0]).unwrap();
    list.objects[jet].producer = id(list, carrier);
    jet
}

fn takeoff(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    carrier: usize,
    runway: usize,
) -> ObjectId {
    runway_reservation(
        list,
        ctx,
        carrier,
        deck_module(list, carrier),
        runway,
        RunwayReservationType::Takeoff,
    )
    .unwrap()
}

fn landing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    carrier: usize,
    runway: usize,
) -> ObjectId {
    runway_reservation(
        list,
        ctx,
        carrier,
        deck_module(list, carrier),
        runway,
        RunwayReservationType::Landing,
    )
    .unwrap()
}

#[test]
fn reserve_runway_builds_the_deck_but_a_jet_without_a_space_reserves_nothing() {
    with_game(|list, ctx, team| {
        let carrier = new_object(
            list,
            ctx,
            template(ctx, b"ReservationCarrier"),
            Some(team),
            0,
        )
        .unwrap();
        set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
        let jet = make_jet(list, ctx, team, carrier);
        let module = deck_module(list, carrier);
        let jet_id = id(list, jet);
        assert!(!deck(list, carrier).got_info);

        // `reserveRunway` calls `buildInfo` first, so an unbuilt deck makes
        // its spaces and runways here, but the jet holds none of them.
        assert!(!reserve_runway(list, ctx, carrier, module, jet_id, false).unwrap());
        assert!(deck(list, carrier).got_info);
        assert_eq!(deck(list, carrier).spaces.len(), 4);
        assert_eq!(deck(list, carrier).runways.len(), 2);
        assert!(!reserve_runway(list, ctx, carrier, module, jet_id, false).unwrap());
        assert!(!reserve_runway(list, ctx, carrier, module, jet_id, true).unwrap());
        for runway in 0..2 {
            assert_eq!(takeoff(list, ctx, carrier, runway), INVALID_ID);
            assert_eq!(landing(list, ctx, carrier, runway), INVALID_ID);
        }
    });
}

#[test]
fn takeoff_reserves_only_the_front_space_and_a_held_runway_refuses_until_release() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let front = make_jet(list, ctx, team, carrier);
        let rear = make_jet(list, ctx, team, carrier);
        let (front_id, rear_id) = (id(list, front), id(list, rear));
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].object_in_space = front_id;
            d.spaces[2].object_in_space = rear_id;
        }
        let module = deck_module(list, carrier);

        // A jet in the front space may reserve its runway for landing.
        assert!(reserve_runway(list, ctx, carrier, module, front_id, true).unwrap());
        assert_eq!(landing(list, ctx, carrier, 0), front_id);
        assert_eq!(takeoff(list, ctx, carrier, 0), INVALID_ID);
        // The same jet asking again is no change.
        assert!(reserve_runway(list, ctx, carrier, module, front_id, true).unwrap());
        assert_eq!(landing(list, ctx, carrier, 0), front_id);

        // A second jet on the same runway cannot take it until release.
        assert!(!reserve_runway(list, ctx, carrier, module, rear_id, true).unwrap());
        release_runway(list, ctx, carrier, module, front_id).unwrap();
        assert_eq!(landing(list, ctx, carrier, 0), INVALID_ID);
        assert!(reserve_runway(list, ctx, carrier, module, rear_id, true).unwrap());
        assert_eq!(landing(list, ctx, carrier, 0), rear_id);
        release_runway(list, ctx, carrier, module, rear_id).unwrap();

        // Takeoff reads only the front row: the front jet takes the runway,
        // and the rear jet cannot, even once it is released.
        assert!(reserve_runway(list, ctx, carrier, module, front_id, false).unwrap());
        assert_eq!(takeoff(list, ctx, carrier, 0), front_id);
        assert_eq!(landing(list, ctx, carrier, 0), INVALID_ID);
        assert!(!reserve_runway(list, ctx, carrier, module, rear_id, false).unwrap());
        release_runway(list, ctx, carrier, module, front_id).unwrap();
        assert_eq!(takeoff(list, ctx, carrier, 0), INVALID_ID);
        assert!(!reserve_runway(list, ctx, carrier, module, rear_id, false).unwrap());
        assert_eq!(takeoff(list, ctx, carrier, 0), INVALID_ID);

        // The other runway is untouched.
        assert_eq!(takeoff(list, ctx, carrier, 1), INVALID_ID);
        assert_eq!(landing(list, ctx, carrier, 1), INVALID_ID);
    });
}

#[test]
fn landing_reserves_from_any_space_and_release_clears_both_types() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let front = make_jet(list, ctx, team, carrier);
        let rear = make_jet(list, ctx, team, carrier);
        let (front_id, rear_id) = (id(list, front), id(list, rear));
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].object_in_space = front_id;
            d.spaces[2].object_in_space = rear_id;
        }
        let module = deck_module(list, carrier);

        // Landing reads every space, so the rear jet takes its runway.
        assert!(reserve_runway(list, ctx, carrier, module, rear_id, true).unwrap());
        assert_eq!(landing(list, ctx, carrier, 0), rear_id);
        // Takeoff is the runway's other reservation, held by another jet.
        assert!(reserve_runway(list, ctx, carrier, module, front_id, false).unwrap());
        assert_eq!(takeoff(list, ctx, carrier, 0), front_id);
        assert_eq!(landing(list, ctx, carrier, 0), rear_id);

        // A carrier has no next in line for takeoff: the transfer is a no-op.
        transfer_runway_reservation_to_next_in_line_for_takeoff(
            list, ctx, carrier, module, front_id,
        )
        .unwrap();
        assert_eq!(takeoff(list, ctx, carrier, 0), front_id);

        release_runway(list, ctx, carrier, module, front_id).unwrap();
        assert_eq!(takeoff(list, ctx, carrier, 0), INVALID_ID);
        assert_eq!(landing(list, ctx, carrier, 0), rear_id);
        release_runway(list, ctx, carrier, module, rear_id).unwrap();
        assert_eq!(landing(list, ctx, carrier, 0), INVALID_ID);

        // One jet may hold both reservations, and release clears both.
        assert!(reserve_runway(list, ctx, carrier, module, front_id, false).unwrap());
        assert!(reserve_runway(list, ctx, carrier, module, front_id, true).unwrap());
        assert_eq!(takeoff(list, ctx, carrier, 0), front_id);
        assert_eq!(landing(list, ctx, carrier, 0), front_id);
        release_runway(list, ctx, carrier, module, front_id).unwrap();
        assert_eq!(takeoff(list, ctx, carrier, 0), INVALID_ID);
        assert_eq!(landing(list, ctx, carrier, 0), INVALID_ID);
    });
}

#[test]
fn a_dead_jets_reservation_is_purged_before_a_new_one() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let stale = make_jet(list, ctx, team, carrier);
        let next = make_jet(list, ctx, team, carrier);
        let (stale_id, next_id) = (id(list, stale), id(list, next));
        let module = deck_module(list, carrier);
        deck_mut(list, carrier).spaces[0].object_in_space = stale_id;

        assert!(reserve_runway(list, ctx, carrier, module, stale_id, false).unwrap());
        assert!(reserve_runway(list, ctx, carrier, module, stale_id, true).unwrap());
        assert_eq!(takeoff(list, ctx, carrier, 0), stale_id);
        assert_eq!(landing(list, ctx, carrier, 0), stale_id);

        // A new front jet reserves after the dead jet's space and both
        // reservations are purged first.
        list.objects[stale].effectively_dead = true;
        deck_mut(list, carrier).spaces[0].object_in_space = next_id;
        assert!(reserve_runway(list, ctx, carrier, module, next_id, false).unwrap());
        assert_eq!(takeoff(list, ctx, carrier, 0), next_id);
        assert_eq!(landing(list, ctx, carrier, 0), INVALID_ID);

        // Reading a reservation purges a dead holder too.
        list.objects[next].effectively_dead = true;
        assert_eq!(takeoff(list, ctx, carrier, 0), INVALID_ID);
        assert_eq!(landing(list, ctx, carrier, 0), INVALID_ID);
        assert_eq!(deck(list, carrier).spaces[0].object_in_space, INVALID_ID);
    });
}
