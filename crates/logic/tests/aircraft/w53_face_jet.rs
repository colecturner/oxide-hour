// `JetOrHeliTaxiState::onEnter` for a jet whose airfield marks it at deck
// height (`ParkingPlaceBehavior`'s `LandingDeckHeightOffset`). EA's carrier
// branches call `getTaxiLocations` and `getCreationLocations`, which a land
// airfield answers with NULL. Taxiing to parking would then append an
// uninitialised `calcBestParkingAssignment` point, so that path stays an
// explicit stop; a jet leaving the hangar fails the state (`STATE_FAILURE`,
// which becomes idle) instead of crashing on a missing creation location.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::jet::enter_taxi_state;
use oxide_hour_logic::ai::moving::ai_follow_path;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::locomotor::{ALLOW_INVALID_POSITION, PRECISE_Z_POS, ULTRA_ACCURATE};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, ModuleState, TaxiMode};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;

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
Object DeckAirfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = Yes
    LandingDeckHeightOffset = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object DeckJet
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

/// An airfield whose parking place is built, with its one space and runway
/// placed where the path can tell every point apart.
fn make_airfield(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let airfield = new_object(list, ctx, template(ctx, b"DeckAirfield"), Some(team), 0).unwrap();
    set_position(list, ctx, airfield, [100.0, 100.0, 0.0]).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place");
    match &mut list.objects[airfield].modules[module].state {
        ModuleState::ParkingPlace(state) => {
            assert!(state.got_info);
            state.spaces[0].prep = [110.0, 100.0, 0.0];
            state.spaces[0].location = [130.0, 120.0, 0.0];
            state.spaces[0].orientation = 0.0;
            state.runways[0].start = [140.0, 100.0, 0.0];
            state.runways[0].end = [150.0, 100.0, 0.0];
        }
        _ => unreachable!("a parking place"),
    }
    airfield
}

/// A jet produced by the airfield, deck-height as `reserveSpace` would mark
/// it once the airfield holds its space.
fn make_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    airfield: usize,
    at: [f32; 3],
) -> (usize, usize) {
    let jet = new_object(list, ctx, template(ctx, b"DeckJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, at).unwrap();
    list.objects[jet].producer = id(list, airfield);
    let module = ai_module(list, jet);
    (jet, module)
}

#[test]
fn a_land_airfield_deck_height_jet_to_parking_names_the_uninitialised_point() {
    with_game(|list, ctx, team| {
        let airfield = make_airfield(list, ctx, team);
        let (jet, module) = make_jet(list, ctx, team, airfield, [100.0, 100.0, 0.0]);
        // Landing on a land airfield with `LandingDeckHeightOffset` marks it
        // deck-height, as `reserveSpace` does.
        list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");

        // EA's carrier branch asks a land airfield for its taxi bones (NULL)
        // and best assignment (FALSE, with `pos` unwritten) but appends the
        // uninitialised point anyway. Retail therefore has no defined path.
        let err = enter_taxi_state(list, ctx, jet, module, TaxiMode::ToParking)
            .expect_err("an uninitialised best-parking point has no port");
        assert_eq!(err.kind(), io::ErrorKind::Unsupported, "{err}");
        assert!(err.to_string().contains("uninitialised"), "{err}");
    });
}

#[test]
fn a_land_airfield_deck_height_jet_starts_from_its_space() {
    with_game(|list, ctx, team| {
        let airfield = make_airfield(list, ctx, team);
        let (jet, module) = make_jet(list, ctx, team, airfield, [110.0, 100.0, 0.0]);
        list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");

        // `FROM_PARKING` only reads the runway points, as in EA: the runway
        // start, since the prep point is not where it stands.
        assert!(enter_taxi_state(list, ctx, jet, module, TaxiMode::FromParking).unwrap());
        assert_eq!(
            path_positions(list, jet),
            [[110.0, 100.0, 0.0], [140.0, 100.0, 0.0]]
        );
    });
}

#[test]
fn a_land_airfield_deck_height_jet_fails_from_the_hangar_into_idle() {
    with_game(|list, ctx, team| {
        let airfield = make_airfield(list, ctx, team);
        let (jet, module) = make_jet(list, ctx, team, airfield, [100.0, 100.0, 0.0]);

        // A factory exit is the real entry into `TAXI_FROM_HANGAR`:
        // `follow_exit_production_path` calls `set_state`, which enters the
        // taxi state, sees `STATE_FAILURE` from the land airfield's NULL
        // `getCreationLocations`, and follows the failure transition to idle.
        ai_follow_path(
            list,
            ctx,
            jet,
            module,
            vec![[100.0, 100.0, 0.0]],
            INVALID_ID,
            CommandSource::Script,
            true,
        )
        .unwrap();

        // `enter_taxi` reserved the space and marked the jet deck-height
        // before the failure, so this really entered the taxi state.
        assert!(list.objects[jet].status & status_bit("DECK_HEIGHT_OFFSET") != 0);
        let state = jet_ai(list, jet);
        assert!(matches!(
            state.machine.as_ref().expect("a machine").state,
            AiStateId::Idle
        ));
        let jet_state = state.jet.as_ref().expect("a jet");
        assert!(!jet_state.takeoff_in_progress);
        assert!(!jet_state.landing_in_progress);
        assert!(!jet_state.taxi_in_progress);
        // `JetOrHeliTaxiState::onExit` cleared the path and its flags.
        assert!(!state.can_path_through_units);
        assert!(state.path.is_none());
        let current = state.current_locomotor.expect("a locomotor");
        let cleared = PRECISE_Z_POS | ULTRA_ACCURATE | ALLOW_INVALID_POSITION;
        assert_eq!(state.locomotor_set.locomotors[current].flags & cleared, 0);
    });
}
