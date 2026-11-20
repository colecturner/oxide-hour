// `FlightDeckBehavior::update`'s parking cleanup: an idle jet behind a
// vacated front space is promoted into it, one per runway per cleanup, and
// the next cleanup is delayed by the human follow period.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, FlightDeck, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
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
Object CleanupCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 2
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    Runway2Spaces = R2S1 R2S2
    ParkingCleanupPeriod = 1000
    HumanFollowPeriod = 3000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object CleanupCarrierLong
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 2
    NumSpacesPerRunway = 3
    Runway1Spaces = R1S1 R1S2 R1S3
    Runway2Spaces = R2S1 R2S2 R2S3
    ParkingCleanupPeriod = 1000
    HumanFollowPeriod = 3000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object CleanupJet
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

const CLEANUP_FRAMES: u32 = 30;
const HUMAN_FOLLOW_FRAMES: u32 = 90;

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

fn jet_ai(list: &ObjectList, jet: usize) -> &AiState {
    list.objects[jet]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(state) if state.jet.is_some() => Some(state),
            _ => None,
        })
        .expect("a jet")
}

fn jet_ai_mut(list: &mut ObjectList, jet: usize) -> &mut AiState {
    list.objects[jet]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(state) if state.jet.is_some() => Some(state),
            _ => None,
        })
        .expect("a jet")
}

/// Make a carrier and run its first update, which builds its spaces.
fn make_carrier(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    name: &[u8],
) -> usize {
    let carrier = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    // New update modules wake at frame 1, so the deck builds its spaces on
    // the second update.
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    carrier
}

fn jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
    pos: [f32; 3],
    status: u128,
) -> usize {
    let jet = new_object(list, ctx, template(ctx, b"CleanupJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, pos).unwrap();
    list.objects[jet].producer = list.objects[carrier].id;
    list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET") | status;
    jet
}

fn id(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object].id
}

fn has_path_to(list: &ObjectList, jet: usize, position: [f32; 3]) -> bool {
    jet_ai(list, jet)
        .path
        .as_ref()
        .is_some_and(|path| path.nodes.iter().any(|node| node.position == position))
}

fn reassigned(list: &ObjectList, jet: usize) -> bool {
    list.objects[jet].status & status_bit("REASSIGN_PARKING") != 0
}

#[test]
fn a_cleanup_promotes_an_idle_jet_into_a_vacated_front_space() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team, b"CleanupCarrier");
        let front1 = jet(
            list,
            ctx,
            team,
            carrier,
            [100.0, 100.0, 100.0],
            status_bit("AIRBORNE_TARGET"),
        );
        // Runway 2's front space is empty instead.
        let rear1 = jet(list, ctx, team, carrier, [100.0, 130.0, 0.0], 0);
        let rear2 = jet(list, ctx, team, carrier, [200.0, 130.0, 0.0], 0);
        let (front1_id, rear1_id, rear2_id) = (id(list, front1), id(list, rear1), id(list, rear2));
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].prep = [100.0, 100.0, 0.0];
            d.spaces[1].prep = [200.0, 100.0, 0.0];
            d.spaces[2].prep = [100.0, 130.0, 0.0];
            d.spaces[3].prep = [200.0, 130.0, 0.0];
            d.spaces[0].object_in_space = front1_id;
            d.spaces[1].object_in_space = INVALID_ID;
            d.spaces[2].object_in_space = rear1_id;
            d.spaces[3].object_in_space = rear2_id;
            d.next_cleanup_frame = ctx.frame;
        }
        let now = ctx.frame;
        update_objects(list, ctx).expect("the cleanup promotes rather than aborting");

        let d = deck(list, carrier);
        assert_eq!(d.spaces[0].object_in_space, id(list, rear1));
        assert_eq!(d.spaces[2].object_in_space, id(list, front1));
        assert_eq!(d.spaces[1].object_in_space, id(list, rear2));
        assert_eq!(d.spaces[3].object_in_space, INVALID_ID);
        assert_eq!(d.next_cleanup_frame, now + HUMAN_FOLLOW_FRAMES);
        // The promoted jets enter taxiing in the same frame, which consumes
        // the reassignment status and taxis straight to the new front prep.
        assert!(!reassigned(list, rear1));
        assert!(!reassigned(list, rear2));
        assert!(has_path_to(list, rear1, [100.0, 100.0, 0.0]));
        assert!(has_path_to(list, rear2, [200.0, 100.0, 0.0]));
    });
}

#[test]
fn a_reassigned_jet_taxis_to_the_front_prep_not_the_hangar_creation_points() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team, b"CleanupCarrier");
        let front = jet(
            list,
            ctx,
            team,
            carrier,
            [100.0, 100.0, 100.0],
            status_bit("AIRBORNE_TARGET"),
        );
        let rear = jet(list, ctx, team, carrier, [100.0, 130.0, 0.0], 0);
        let (front_id, rear_id) = (id(list, front), id(list, rear));
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].prep = [100.0, 100.0, 0.0];
            d.spaces[2].prep = [100.0, 130.0, 0.0];
            d.spaces[0].object_in_space = front_id;
            d.spaces[2].object_in_space = rear_id;
            d.next_cleanup_frame = ctx.frame;
            // Without the reassignment branch the taxi path would skip the
            // first creation bone and pass through the other two.
            d.runways[0].creation = vec![[10.0, 10.0, 0.0], [20.0, 20.0, 0.0], [30.0, 30.0, 0.0]];
        }
        update_objects(list, ctx).expect("the cleanup promotes rather than aborting");

        assert!(!reassigned(list, rear));
        assert!(has_path_to(list, rear, [100.0, 100.0, 0.0]));
        assert!(!has_path_to(list, rear, [20.0, 20.0, 0.0]));
        assert!(!has_path_to(list, rear, [30.0, 30.0, 0.0]));
    });
}

#[test]
fn one_jet_per_runway_moves_up_and_the_next_cleanup_waits_for_human_follow() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team, b"CleanupCarrierLong");
        let front1 = jet(
            list,
            ctx,
            team,
            carrier,
            [100.0, 100.0, 100.0],
            status_bit("AIRBORNE_TARGET"),
        );
        let front2 = jet(
            list,
            ctx,
            team,
            carrier,
            [200.0, 100.0, 100.0],
            status_bit("AIRBORNE_TARGET"),
        );
        let middle1 = jet(list, ctx, team, carrier, [100.0, 130.0, 0.0], 0);
        let middle2 = jet(list, ctx, team, carrier, [200.0, 130.0, 0.0], 0);
        let rear1 = jet(list, ctx, team, carrier, [100.0, 160.0, 0.0], 0);
        let rear2 = jet(list, ctx, team, carrier, [200.0, 160.0, 0.0], 0);
        let ids = [
            id(list, front1),
            id(list, front2),
            id(list, middle1),
            id(list, middle2),
            id(list, rear1),
            id(list, rear2),
        ];
        {
            let d = deck_mut(list, carrier);
            for (row, y) in [100.0, 130.0, 160.0].into_iter().enumerate() {
                d.spaces[row * 2].prep = [100.0, y, 0.0];
                d.spaces[row * 2 + 1].prep = [200.0, y, 0.0];
            }
            for (space, id) in d.spaces.iter_mut().zip(ids) {
                space.object_in_space = id;
            }
            d.next_cleanup_frame = ctx.frame;
        }
        let now = ctx.frame;
        update_objects(list, ctx).unwrap();

        let d = deck(list, carrier);
        // The middle row moves up on both runways, but the rear row does not
        // move up again in the same cleanup.
        assert_eq!(d.spaces[0].object_in_space, id(list, middle1));
        assert_eq!(d.spaces[1].object_in_space, id(list, middle2));
        assert_eq!(d.spaces[2].object_in_space, id(list, front1));
        assert_eq!(d.spaces[3].object_in_space, id(list, front2));
        assert_eq!(d.spaces[4].object_in_space, id(list, rear1));
        assert_eq!(d.spaces[5].object_in_space, id(list, rear2));
        assert_eq!(d.next_cleanup_frame, now + HUMAN_FOLLOW_FRAMES);

        // Until the human follow period is up, the rear row stays put.
        let next_cleanup = d.next_cleanup_frame;
        while ctx.frame < next_cleanup {
            let d = deck(list, carrier);
            assert_eq!(d.spaces[4].object_in_space, id(list, rear1));
            assert_eq!(d.spaces[5].object_in_space, id(list, rear2));
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ctx.frame, now + HUMAN_FOLLOW_FRAMES);

        // The next cleanup moves the rear row into the spaces the airborne
        // front jets still hold.
        update_objects(list, ctx).unwrap();
        let d = deck(list, carrier);
        assert_eq!(d.spaces[2].object_in_space, id(list, rear1));
        assert_eq!(d.spaces[3].object_in_space, id(list, rear2));
        assert_eq!(d.spaces[4].object_in_space, id(list, front1));
        assert_eq!(d.spaces[5].object_in_space, id(list, front2));
        assert_eq!(d.next_cleanup_frame, now + 2 * HUMAN_FOLLOW_FRAMES);
    });
}

#[test]
fn a_non_movable_intervening_jet_blocks_the_promotion() {
    with_game(|list, ctx, team| {
        let carrier = make_carrier(list, ctx, team, b"CleanupCarrierLong");
        let front = jet(
            list,
            ctx,
            team,
            carrier,
            [100.0, 100.0, 100.0],
            status_bit("AIRBORNE_TARGET"),
        );
        // Taxiing to parking: not idle (so not movable forward) and not
        // able to give up its own space, so it is a real blocker.
        let blocking = jet(list, ctx, team, carrier, [100.0, 130.0, 0.0], 0);
        let rear = jet(list, ctx, team, carrier, [100.0, 160.0, 0.0], 0);
        jet_ai_mut(list, blocking).machine.as_mut().unwrap().state = AiStateId::ParkOrient;
        let (front_id, blocking_id, rear_id) =
            (id(list, front), id(list, blocking), id(list, rear));
        {
            let d = deck_mut(list, carrier);
            d.spaces[0].prep = [100.0, 100.0, 0.0];
            d.spaces[2].prep = [100.0, 130.0, 0.0];
            d.spaces[2].orientation = std::f32::consts::PI / 2.0;
            d.spaces[4].prep = [100.0, 160.0, 0.0];
            d.spaces[0].object_in_space = front_id;
            d.spaces[2].object_in_space = blocking_id;
            d.spaces[4].object_in_space = rear_id;
            d.next_cleanup_frame = ctx.frame;
        }
        let now = ctx.frame;
        update_objects(list, ctx).expect("a busy jet leaves the frame alone");

        let d = deck(list, carrier);
        assert_eq!(d.spaces[0].object_in_space, id(list, front));
        assert_eq!(d.spaces[2].object_in_space, id(list, blocking));
        assert_eq!(d.spaces[4].object_in_space, id(list, rear));
        assert_eq!(d.next_cleanup_frame, now + CLEANUP_FRAMES);
        assert!(!reassigned(list, rear));
        assert!(!has_path_to(list, rear, d.spaces[0].prep));
    });
}
