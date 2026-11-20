// `JetAwaitingRunwayState` on a flight deck: a fixed-wing jet taking off
// reserves its carrier's front runway, a second jet on the same runway
// waits, a carrier's transfer is a no-op (it controls launches itself), and
// the runway is released when the jet goes. A landing jet reserves the
// carrier's landing strip from any space and flies its separate landing
// bones rather than stopping on an unported case.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_to_position_even_if_sleeping;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiState, AiStateId, CommandSource, FlightDeck, LocomotorGoalType, ModuleState,
    PauseBeforeTakeoffState,
};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::pathfind::path::Path;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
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
CommandButton Command_Stop
  Command = STOP
End
Object RunwayCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    Runway1Takeoff = T1 T2
    Runway1Landing = L1 L2
    Runway1Taxi = X1
    Runway1Creation = C1 C2
    ApproachHeight = 0
    LandingDeckHeightOffset = 45
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object RunwayJet
  Behavior = JetAIUpdate ModuleTag_AI
    TakeoffPause = 0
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

fn machine_state(list: &ObjectList, jet: usize) -> &AiStateId {
    &jet_ai(list, jet).machine.as_ref().expect("a machine").state
}

fn machine_state_mut(list: &mut ObjectList, jet: usize) -> &mut AiStateId {
    &mut jet_ai_mut(list, jet)
        .machine
        .as_mut()
        .expect("a machine")
        .state
}

/// Fly the jet's current flight to each of its goal points in turn through
/// the real update and state machine, so its `onExit` runs. The pathfinder
/// has no terrain to search here, so each waypoint is given as a completed
/// one-node path, as arriving at it would leave one.
fn finish_jet_flight(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, jet: usize) {
    for _ in 0..20 {
        let target = {
            let Some(machine) = jet_ai(list, jet).machine.as_ref() else {
                return;
            };
            let AiStateId::JetFlight(flight) = &machine.state else {
                return;
            };
            let index = flight.follow.index.max(0) as usize;
            machine.goal_path.get(index).copied().expect("a waypoint")
        };
        set_position(list, ctx, jet, target).unwrap();
        {
            let ai = jet_ai_mut(list, jet);
            let mut path = Path::default();
            path.prepend_node(target, LAYER_GROUND);
            ai.path = Some(path);
            ai.waiting_for_path = false;
            ai.path_timestamp = ctx.frame;
            ai.locomotor_goal = LocomotorGoalType::PositionOnPath;
            if let AiStateId::JetFlight(flight) = &mut ai.machine.as_mut().expect("a machine").state
            {
                flight.follow.move_to.waiting_for_path = false;
                flight.follow.move_to.path_timestamp = ctx.frame;
                flight.follow.move_to.path_goal_position = target;
                flight.follow.move_to.goal_position = target;
            }
        }
        update_objects(list, ctx).unwrap();
    }
    panic!("the flight did not finish: {:?}", machine_state(list, jet));
}

/// Make a carrier and run its first updates, which build its spaces and
/// runways.
fn make_carrier(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let carrier = new_object(list, ctx, template(ctx, b"RunwayCarrier"), Some(team), 0).unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    assert!(deck(list, carrier).got_info);
    // Distinct points so the two spaces and the takeoff and landing strips
    // cannot be confused with one another.
    {
        let d = deck_mut(list, carrier);
        d.spaces[0].prep = [100.0, 100.0, 0.0];
        d.spaces[1].prep = [95.0, 100.0, 0.0];
        d.runways[0].start = [120.0, 100.0, 0.0];
        d.runways[0].end = [140.0, 100.0, 0.0];
        d.runways[0].landing_start = [120.0, 90.0, 0.0];
        d.runways[0].landing_end = [100.0, 90.0, 0.0];
    }
    carrier
}

/// A jet produced by the carrier, parked in the given deck space.
fn make_deck_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
    space: usize,
) -> (usize, usize) {
    let pos = deck(list, carrier).spaces[space].prep;
    let jet = new_object(list, ctx, template(ctx, b"RunwayJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, pos).unwrap();
    list.objects[jet].producer = id(list, carrier);
    list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");
    deck_mut(list, carrier).spaces[space].object_in_space = id(list, jet);
    (jet, ai_module(list, jet))
}

#[test]
fn a_deck_takeoff_reserves_the_front_runway_and_a_carrier_transfer_is_a_no_op() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (front, front_module) = make_deck_jet(list, ctx, team, carrier, 0);
        let (back, back_module) = make_deck_jet(list, ctx, team, carrier, 1);
        let (front_id, back_id) = (id(list, front), id(list, back));
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            INVALID_ID
        );

        // Order the front jet to take off through the real move command. A
        // parked jet answers by waiting for a runway.
        ai_move_to_position_even_if_sleeping(
            list,
            ctx,
            front,
            front_module,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(matches!(
            machine_state(list, front),
            AiStateId::AwaitingRunway { landing: false }
        ));

        // Its update takes the front runway and starts taxiing.
        let mut took_runway = false;
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            if deck(list, carrier).runways[0].in_use_by_for_takeoff == front_id {
                took_runway = true;
                break;
            }
        }
        assert!(took_runway, "the front jet reserved its runway");
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_landing,
            INVALID_ID
        );

        // The back jet asks too, but the same runway is held. A carrier
        // cannot start a takeoff from the back row, so it waits.
        ai_move_to_position_even_if_sleeping(
            list,
            ctx,
            back,
            back_module,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert!(matches!(
            machine_state(list, back),
            AiStateId::AwaitingRunway { landing: false }
        ));
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            front_id
        );
        // Not promoted forward, it waits: retail only rewrites its path when
        // `calcBestParkingAssignment` returns true.
        assert!(jet_ai(list, back).path.is_none());
        assert_eq!(jet_ai(list, back).ignore_obstacle, INVALID_ID);

        // The final pause asks to hand the runway to the next in line. A
        // carrier controls launches itself, so its transfer is a no-op and
        // the runway remains held.
        {
            let runway_end = deck(list, carrier).runways[0].end;
            let machine = jet_ai_mut(list, front).machine.as_mut().unwrap();
            machine.sleep_till = 0;
            machine.goal_position = runway_end;
            machine.state = AiStateId::PauseBeforeTakeoff(PauseBeforeTakeoffState {
                when_takeoff: ctx.frame + 1000,
                when_transfer: ctx.frame,
                waited_for_taxi: front_id,
                reset_timer: true,
                can_turn_in_place: false,
            });
        }
        update_objects(list, ctx).unwrap();
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            front_id,
            "a carrier's transfer is a no-op"
        );

        // Leaving the deck gives the runway and the space up.
        destroy_object(list, ctx, front).unwrap();
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            INVALID_ID
        );
        assert_eq!(deck(list, carrier).spaces[0].object_in_space, INVALID_ID);

        // The waiting back jet moves up into the front space when its
        // update cannot get a runway, and can then reserve it.
        let mut reserved = false;
        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
            if deck(list, carrier).runways[0].in_use_by_for_takeoff == back_id {
                reserved = true;
                break;
            }
        }
        assert!(reserved, "the promoted jet took the free runway");
        assert_eq!(deck(list, carrier).spaces[0].object_in_space, back_id);
        assert_eq!(deck(list, carrier).spaces[1].object_in_space, INVALID_ID);

        destroy_object(list, ctx, back).unwrap();
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            INVALID_ID
        );
    });
}

#[test]
fn a_deck_landing_reserves_the_landing_strip_and_flies_its_landing_bones() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        // The landing jet holds the back space, which landing may use even
        // though takeoff looks only at the front row.
        let (jet, _module) = make_deck_jet(list, ctx, team, carrier, 1);
        let jet_id = id(list, jet);
        {
            let state = jet_ai_mut(list, jet);
            let jet = state.jet.as_mut().unwrap();
            jet.allow_air_loco = true;
            jet.has_producer_location = true;
        }
        list.objects[jet].status |= status_bit("AIRBORNE_TARGET");

        // Order it home through the real stop command.
        let stop = ctx
            .commands
            .find_button(b"Command_Stop")
            .expect("a stop button");
        do_command_button(list, ctx, jet, stop, CommandSource::Player).unwrap();
        assert!(matches!(
            machine_state(list, jet),
            AiStateId::ReturningForLanding(_)
        ));

        // The approach leg has arrived; the real awaiting-runway update
        // reserves the landing strip, then the flight enters on the landing
        // bones. Every frame must complete without an Unsupported stop.
        *machine_state_mut(list, jet) = AiStateId::AwaitingRunway { landing: true };
        let mut landed = false;
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            if matches!(machine_state(list, jet), AiStateId::JetFlight(_)) {
                landed = true;
                break;
            }
        }
        assert!(landed, "the landing flight was entered");
        assert_eq!(deck(list, carrier).runways[0].in_use_by_for_landing, jet_id);
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            INVALID_ID
        );
        // The approach is three quarters of a landing strip past its start,
        // at the approach height plus the deck height offset.
        assert_eq!(
            jet_ai(list, jet).machine.as_ref().unwrap().goal_path,
            [[135.0, 90.0, 45.0], [120.0, 90.0, 0.0], [100.0, 90.0, 0.0],]
        );

        // Death releases the landing strip too.
        destroy_object(list, ctx, jet).unwrap();
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_landing,
            INVALID_ID
        );
    });
}

#[test]
fn a_finished_deck_takeoff_releases_its_runway_on_exit() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, module) = make_deck_jet(list, ctx, team, carrier, 0);
        let jet_id = id(list, jet);
        ai_move_to_position_even_if_sleeping(
            list,
            ctx,
            jet,
            module,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(deck(list, carrier).runways[0].in_use_by_for_takeoff, jet_id);

        // End the pause now, facing its own position, so the real state
        // machine enters the takeoff flight.
        {
            let pos = list.objects[jet].position;
            let machine = jet_ai_mut(list, jet).machine.as_mut().unwrap();
            machine.sleep_till = 0;
            machine.goal_position = pos;
            machine.state = AiStateId::PauseBeforeTakeoff(PauseBeforeTakeoffState {
                when_takeoff: ctx.frame,
                when_transfer: ctx.frame,
                waited_for_taxi: jet_id,
                reset_timer: true,
                can_turn_in_place: false,
            });
        }
        let afterburner = oxide_hour_logic::art::condition_bit("JETAFTERBURNER");
        assert_eq!(list.objects[jet].module_conditions & afterburner, 0);
        update_objects(list, ctx).unwrap();
        assert!(matches!(machine_state(list, jet), AiStateId::JetFlight(_)));
        assert_eq!(deck(list, carrier).runways[0].in_use_by_for_takeoff, jet_id);
        // The pause turns the afterburners on (`JetAIUpdate.cpp:1445-1449`)
        // and the takeoff's `onExit` off again (905).
        assert_ne!(list.objects[jet].module_conditions & afterburner, 0);

        finish_jet_flight(list, ctx, jet);
        assert!(matches!(machine_state(list, jet), AiStateId::Idle));
        assert_eq!(list.objects[jet].module_conditions & afterburner, 0);
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_takeoff,
            INVALID_ID,
            "the takeoff's onExit released its runway"
        );
    });
}

#[test]
fn a_finished_deck_landing_releases_its_runway_on_exit() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, _module) = make_deck_jet(list, ctx, team, carrier, 1);
        let jet_id = id(list, jet);
        {
            let state = jet_ai_mut(list, jet);
            let jet = state.jet.as_mut().unwrap();
            jet.allow_air_loco = true;
            jet.has_producer_location = true;
        }
        list.objects[jet].status |= status_bit("AIRBORNE_TARGET");
        let stop = ctx
            .commands
            .find_button(b"Command_Stop")
            .expect("a stop button");
        do_command_button(list, ctx, jet, stop, CommandSource::Player).unwrap();
        *machine_state_mut(list, jet) = AiStateId::AwaitingRunway { landing: true };
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert!(matches!(machine_state(list, jet), AiStateId::JetFlight(_)));
        assert_eq!(deck(list, carrier).runways[0].in_use_by_for_landing, jet_id);

        finish_jet_flight(list, ctx, jet);
        assert!(matches!(machine_state(list, jet), AiStateId::Taxi(_)));
        assert_eq!(
            deck(list, carrier).runways[0].in_use_by_for_landing,
            INVALID_ID,
            "the landing's onExit released its runway"
        );
    });
}
