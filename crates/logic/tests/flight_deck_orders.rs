// `FlightDeckBehavior`'s own orders (`aiDoCommand`,
// `propagateOrdersToPlanes`, `hasTakeoffOrders`,
// `propagateOrderToSpecificPlane` and the launch waves of `update()`), a
// deck jet's `JetOrHeliParkOrientState` hover point, a jet's stored force
// attack replayed as one, and `findSuitableAirfield`'s map status filter.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_force_attack_object_with_max_shots;
use iron_dunes_logic::ai::group::group_idle;
use iron_dunes_logic::ai::moving::{ai_attack_move_to_position, ai_enter};
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiCommand, AiState, AiStateId, CommandSource, FlightDeck, ModuleState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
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
Object OrdersCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
    LaunchWaveDelay = 1000
    LaunchRampDelay = 500
    LowerRampDelay = 2000
    CatapultFireDelay = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object OrdersJet
  Behavior = JetAIUpdate ModuleTag_AI
    TakeoffPause = 0
    ParkingOffset = 10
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
    // A map, so the partition can find the carrier.
    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![0; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        terrain: Some(&terrain),
        art: None,
    };
    list.partition.init(&data.global_data, Some(&terrain));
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

fn carrier(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let carrier = new_object(list, ctx, template(ctx, b"OrdersCarrier"), Some(team), 0).unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    assert!(deck(list, carrier).got_info);
    carrier
}

/// A jet made by the carrier, parked on the prep point of `space`.
fn deck_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
    space: usize,
) -> usize {
    let pos = deck(list, carrier).spaces[space].prep;
    let jet = new_object(list, ctx, template(ctx, b"OrdersJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, pos).unwrap();
    list.objects[jet].producer = id(list, carrier);
    list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");
    deck_mut(list, carrier).spaces[space].object_in_space = id(list, jet);
    jet
}

fn recent(list: &ObjectList, jet: usize) -> Option<(AiCommand, CommandSource)> {
    jet_ai(list, jet)
        .jet
        .as_ref()
        .unwrap()
        .most_recent_command
        .clone()
}

/// A player's attack move on the carrier is recorded with its position
/// and passed at once to a jet that may give up its space (an airborne
/// one), not to an idle parked one. A command the deck does not record
/// resets the command alone. The port used to record the command only.
#[test]
fn a_deck_order_is_recorded_with_its_position_and_passed_to_jets_already_out() {
    with_game(|list, ctx, team| {
        let carrier = carrier(list, ctx, team);
        let parked = deck_jet(list, ctx, team, carrier, 0);
        let out = deck_jet(list, ctx, team, carrier, 1);
        list.objects[out].status |= status_bit("AIRBORNE_TARGET");
        let module = deck_module(list, carrier);
        let goal = [300.0, 250.0, 0.0];
        ai_attack_move_to_position(list, ctx, carrier, module, goal, CommandSource::Player)
            .unwrap();
        let d = deck(list, carrier);
        assert_eq!(d.designated_command, Some(AiCommand::AttackMove(goal)));
        assert_eq!(d.designated_position, goal);
        assert_eq!(d.designated_target, INVALID_ID);
        assert_eq!(
            recent(list, out),
            Some((AiCommand::AttackMove(goal), CommandSource::Ai)),
            "the airborne jet gets the deck's order"
        );
        assert_eq!(recent(list, parked), None, "the idle parked jet waits");

        // An entry order is not recorded: the command resets, the
        // position stays.
        ai_enter(list, ctx, carrier, module, out, CommandSource::Player).unwrap();
        let d = deck(list, carrier);
        assert_eq!(d.designated_command, None);
        assert_eq!(d.designated_position, goal);

        // The AI's own commands never touch the deck's order.
        ai_attack_move_to_position(list, ctx, carrier, module, goal, CommandSource::Ai).unwrap();
        assert_eq!(deck(list, carrier).designated_command, None);
    });
}

/// With takeoff orders, the parked front jet raises its runway's ramp
/// (`DOOR_2_OPENING`), and once `LaunchRampDelay` has passed it gets the
/// deck's order; the ramp is lowered `LowerRampDelay` later. The port
/// used to launch no wave and never raise a ramp.
#[test]
fn a_launch_wave_raises_the_ramp_then_orders_the_front_jet() {
    with_game(|list, ctx, team| {
        let carrier = carrier(list, ctx, team);
        let jet = deck_jet(list, ctx, team, carrier, 0);
        let module = deck_module(list, carrier);
        let goal = [300.0, 250.0, 0.0];
        ai_attack_move_to_position(list, ctx, carrier, module, goal, CommandSource::Player)
            .unwrap();
        assert_eq!(recent(list, jet), None);

        let mut raised = None;
        let mut ordered = None;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            let d = deck(list, carrier);
            if raised.is_none() && d.ramp_up[0] {
                raised = Some(ctx.frame);
                assert_ne!(
                    list.objects[carrier].module_conditions & condition_bit("DOOR_2_OPENING"),
                    0
                );
            }
            if ordered.is_none() && recent(list, jet).is_some() {
                ordered = Some(ctx.frame);
                break;
            }
        }
        let raised = raised.expect("the ramp is raised");
        let ordered = ordered.expect("the front jet gets the order");
        assert_eq!(ordered - raised, 15, "LaunchRampDelay is 500 ms");
        assert_eq!(
            recent(list, jet),
            Some((AiCommand::AttackMove(goal), CommandSource::Ai))
        );
        let d = deck(list, carrier);
        assert!(d.ramp_up[0]);
        assert_eq!(d.lower_ramp_frame[0], ordered - 1 + 60);
        assert_eq!(d.next_launch_wave_frame[0], ordered - 1 + 30);
    });
}

/// `JetOrHeliParkOrientState` on a carrier hovers the jet over its space's
/// prep point; the parking offset moves only an airfield's space. The port
/// used to put a deck jet on the offset space.
#[test]
fn a_deck_jet_turning_to_park_stands_on_its_prep_point() {
    with_game(|list, ctx, team| {
        let carrier = carrier(list, ctx, team);
        let jet = deck_jet(list, ctx, team, carrier, 0);
        let prep = deck(list, carrier).spaces[0].prep;
        let orientation = deck(list, carrier).spaces[0].orientation;
        list.objects[jet].orientation = orientation + 1.0;
        set_position(list, ctx, jet, [prep[0] + 3.0, prep[1] - 4.0, prep[2]]).unwrap();
        jet_ai_mut(list, jet).machine.as_mut().unwrap().state = AiStateId::ParkOrient;
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(
            jet_ai(list, jet).machine.as_ref().unwrap().state,
            AiStateId::ParkOrient
        );
        let p = list.objects[jet].position;
        assert_eq!([p[0], p[1]], [prep[0], prep[1]]);
    });
}

/// A jet's stored `AICMD_FORCE_ATTACK_OBJECT` is replayed as a force
/// attack, so the command it stores again keeps the force. The port used
/// to replay it as a plain object attack.
#[test]
fn a_pending_force_attack_is_replayed_as_a_force_attack() {
    with_game(|list, ctx, team| {
        let carrier = carrier(list, ctx, team);
        let jet = deck_jet(list, ctx, team, carrier, 0);
        let victim = new_object(list, ctx, template(ctx, b"OrdersJet"), Some(team), 0).unwrap();
        set_position(list, ctx, victim, [200.0, 200.0, 0.0]).unwrap();
        let module = ai_module(list, jet);
        // Parked and not allowed its air locomotor, the order waits.
        ai_force_attack_object_with_max_shots(
            list,
            ctx,
            jet,
            module,
            victim,
            i32::MAX,
            CommandSource::Player,
        )
        .unwrap();
        let forced = AiCommand::AttackObject {
            victim: id(list, victim),
            max_shots: Some(i32::MAX),
            force: true,
        };
        assert_eq!(
            recent(list, jet),
            Some((forced.clone(), CommandSource::Player))
        );
        // Ready to fly and idle, it replays the stored command.
        {
            let state = jet_ai_mut(list, jet);
            let j = state.jet.as_mut().unwrap();
            j.allow_air_loco = true;
            j.has_pending_command = true;
            j.takeoff_in_progress = false;
            j.landing_in_progress = false;
            state.machine.as_mut().unwrap().state = AiStateId::Idle;
        }
        let mut replayed = false;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if !jet_ai(list, jet).jet.as_ref().unwrap().has_pending_command {
                replayed = true;
                break;
            }
        }
        assert!(replayed, "the pending command is replayed");
        assert_eq!(recent(list, jet), Some((forced, CommandSource::Player)));
    });
}

/// `findSuitableAirfield`'s `PartitionFilterSameMapStatus` refuses an
/// airfield on the other side of the map's edge from the jet, after
/// `PartitionFilterHasParkingPlace` has reserved a space there. The port
/// used to send an off-map jet to an on-map carrier.
#[test]
fn an_off_map_jet_refuses_an_on_map_deck_but_keeps_the_space_it_reserved() {
    for off_map in [false, true] {
        with_game(|list, ctx, team| {
            let carrier = carrier(list, ctx, team);
            let jet = new_object(list, ctx, template(ctx, b"OrdersJet"), Some(team), 0).unwrap();
            set_position(list, ctx, jet, [150.0, 150.0, 0.0]).unwrap();
            list.objects[jet].off_map = off_map;
            list.objects[jet].status |= status_bit("AIRBORNE_TARGET");
            jet_ai_mut(list, jet).jet.as_mut().unwrap().allow_air_loco = true;
            partition::update(list, ctx).unwrap();
            // An airborne jet told to idle returns for landing and looks
            // for an airfield, having no producer.
            group_idle(list, ctx, &[jet], CommandSource::Player).unwrap();
            let jet_id = id(list, jet);
            assert!(
                deck(list, carrier)
                    .spaces
                    .iter()
                    .any(|s| s.object_in_space == jet_id),
                "the parking place filter reserved a space (off map: {off_map})"
            );
            let expected: ObjectId = if off_map {
                INVALID_ID
            } else {
                id(list, carrier)
            };
            assert_eq!(list.objects[jet].producer, expected, "off map: {off_map}");
        });
    }
}
