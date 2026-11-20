// `FlightDeckBehavior::isAbleToGiveUpParkingSpace`: a missing or airborne
// jet gives up its space; an idle jet or one taxiing to parking does not; a
// busy jet with a pending entry command (or on a deck ordered to idle) has
// that command purged and gives up nothing; a jet reserved for takeoff keeps
// its space; any other busy jet gives it up.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::{ai_enter, ai_move_to_position_even_if_sleeping};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::flight_deck::is_able_to_give_up_parking_space;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiCommand, AiState, AiStateId, CommandSource, FlightDeck, ModuleState,
};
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
CommandButton Command_Stop
  Command = STOP
End
Object PendingCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 2
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    Runway2Spaces = R2S1 R2S2
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object PendingJet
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

fn id(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object].id
}

/// Make a carrier and run its first updates, which build its spaces and
/// runways.
fn make_carrier(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let carrier = new_object(list, ctx, template(ctx, b"PendingCarrier"), Some(team), 0).unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    assert!(deck(list, carrier).got_info);
    carrier
}

/// Make a jet produced by the carrier and parked in its first space.
fn make_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
) -> (usize, usize) {
    let jet = new_object(list, ctx, template(ctx, b"PendingJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, [100.0, 100.0, 0.0]).unwrap();
    list.objects[jet].producer = id(list, carrier);
    list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");
    deck_mut(list, carrier).spaces[0].object_in_space = id(list, jet);
    (jet, ai_module(list, jet))
}

/// A deck jet in a busy state that is not taxiing to parking, on its way in
/// to land: an entry command waits until it is down.
fn make_landing_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
) -> (usize, usize) {
    let (jet, module) = make_jet(list, ctx, team, carrier);
    let state = jet_ai_mut(list, jet);
    state.jet.as_mut().unwrap().landing_in_progress = true;
    state.machine.as_mut().unwrap().state = AiStateId::AwaitingRunway { landing: true };
    (jet, module)
}

fn pending_command(list: &ObjectList, jet: usize) -> Option<AiCommand> {
    jet_ai(list, jet)
        .jet
        .as_ref()
        .unwrap()
        .pending_command()
        .cloned()
}

fn is_able(list: &mut ObjectList, carrier: usize, jet: Option<usize>) -> std::io::Result<bool> {
    is_able_to_give_up_parking_space(list, carrier, deck_module(list, carrier), jet)
}

#[test]
fn a_pending_entry_on_an_idle_deck_is_purged_once_and_gives_up_nothing() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, module) = make_landing_jet(list, ctx, team, carrier);
        ai_enter(list, ctx, jet, module, carrier, CommandSource::Player).unwrap();
        assert_eq!(
            pending_command(list, jet),
            Some(AiCommand::Enter(id(list, carrier)))
        );
        assert_eq!(deck(list, carrier).designated_command, None);
        // The real stop button on the carrier sets its designated command.
        let stop = ctx
            .commands
            .find_button(b"Command_Stop")
            .expect("a stop button");
        do_command_button(list, ctx, carrier, stop, CommandSource::Player).unwrap();
        assert_eq!(
            deck(list, carrier).designated_command,
            Some(AiCommand::Idle)
        );

        assert!(!is_able(list, carrier, Some(jet)).unwrap());
        // A command the deck does not record resets its designated command
        // through the real dispatch, and the busy jet may give the space up.
        assert_eq!(pending_command(list, jet), None);
        assert!(!jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command);
        ai_enter(
            list,
            ctx,
            carrier,
            deck_module(list, carrier),
            jet,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(deck(list, carrier).designated_command, None);
        assert!(is_able(list, carrier, Some(jet)).unwrap());
        assert!(!jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command);
        // The deck's own idle order still refuses the space, without a
        // pending command to purge.
        do_command_button(list, ctx, carrier, stop, CommandSource::Player).unwrap();
        assert_eq!(
            deck(list, carrier).designated_command,
            Some(AiCommand::Idle)
        );
        assert!(!is_able(list, carrier, Some(jet)).unwrap());
        assert!(!jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command);
    });
}

#[test]
fn a_pending_entry_without_an_idle_deck_still_purges_and_gives_up_nothing() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, module) = make_landing_jet(list, ctx, team, carrier);
        ai_enter(list, ctx, jet, module, carrier, CommandSource::Player).unwrap();
        assert_eq!(
            pending_command(list, jet),
            Some(AiCommand::Enter(id(list, carrier)))
        );
        assert_eq!(deck(list, carrier).designated_command, None);

        // The entry command alone purges and refuses: EA tests the pending
        // command before the deck's designated one.
        assert!(!is_able(list, carrier, Some(jet)).unwrap());
        assert_eq!(pending_command(list, jet), None);
        assert!(!jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command);
    });
}

#[test]
fn a_pending_order_that_is_not_entry_gives_up_its_space_without_purging() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, module) = make_landing_jet(list, ctx, team, carrier);
        ai_move_to_position_even_if_sleeping(
            list,
            ctx,
            jet,
            module,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(
            pending_command(list, jet),
            Some(AiCommand::MoveTo([300.0, 300.0, 0.0]))
        );
        assert_eq!(deck(list, carrier).designated_command, None);

        assert!(is_able(list, carrier, Some(jet)).unwrap());
        assert_eq!(
            pending_command(list, jet),
            Some(AiCommand::MoveTo([300.0, 300.0, 0.0]))
        );
        assert!(jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command);
    });
}

#[test]
fn a_jet_taxiing_to_parking_keeps_its_pending_entry() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, module) = make_jet(list, ctx, team, carrier);
        // Parked, it keeps the entry command until it has taken off, which
        // puts it in the takeoff clearance state, taxiing to parking.
        ai_enter(list, ctx, jet, module, carrier, CommandSource::Player).unwrap();
        assert_eq!(
            pending_command(list, jet),
            Some(AiCommand::Enter(id(list, carrier)))
        );
        assert!(!is_able(list, carrier, Some(jet)).unwrap());
        // Taxiing to parking refuses before the command purge, as in EA.
        assert_eq!(
            pending_command(list, jet),
            Some(AiCommand::Enter(id(list, carrier)))
        );
        assert!(jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command);
    });
}

#[test]
fn a_takeoff_reservation_on_any_runway_keeps_the_space() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, _module) = make_landing_jet(list, ctx, team, carrier);
        let jet_id = id(list, jet);
        // Not reserved, the busy jet gives its space up.
        assert!(is_able(list, carrier, Some(jet)).unwrap());
        for runway in 0..deck(list, carrier).runways.len() {
            {
                let d = deck_mut(list, carrier);
                for other in &mut d.runways {
                    other.in_use_by_for_takeoff = INVALID_ID;
                }
                d.runways[runway].in_use_by_for_takeoff = jet_id;
            }
            assert!(
                !is_able(list, carrier, Some(jet)).unwrap(),
                "reserved on runway {runway}"
            );
        }
    });
}

#[test]
fn idle_taxiing_airborne_and_missing_jets_follow_the_parking_rule() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (idle, _module) = make_jet(list, ctx, team, carrier);
        // A jet made on the deck starts idle.
        assert!(is_able(list, carrier, Some(idle)).is_ok());
        assert!(!is_able(list, carrier, Some(idle)).unwrap());

        let (taxiing, _module) = make_jet(list, ctx, team, carrier);
        jet_ai_mut(list, taxiing).machine.as_mut().unwrap().state = AiStateId::ParkOrient;
        assert!(!is_able(list, carrier, Some(taxiing)).unwrap());

        let (airborne, _module) = make_jet(list, ctx, team, carrier);
        list.objects[airborne].status |= status_bit("AIRBORNE_TARGET");
        assert!(is_able(list, carrier, Some(airborne)).unwrap());

        assert!(is_able(list, carrier, None).unwrap());
    });
}

#[test]
fn a_busy_jet_never_stops_on_an_unported_error() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team);
        let (jet, module) = make_landing_jet(list, ctx, team, carrier);
        // Busy and not taxiing, with nothing pending.
        let result = is_able(list, carrier, Some(jet));
        assert!(result.is_ok(), "{result:?}");
        assert!(result.unwrap());

        ai_enter(list, ctx, jet, module, carrier, CommandSource::Player).unwrap();
        let result = is_able(list, carrier, Some(jet));
        assert!(result.is_ok(), "{result:?}");
        assert!(!result.unwrap());

        deck_mut(list, carrier).runways[0].in_use_by_for_takeoff = id(list, jet);
        let result = is_able(list, carrier, Some(jet));
        assert!(result.is_ok(), "{result:?}");
        assert!(!result.unwrap());
    });
}
