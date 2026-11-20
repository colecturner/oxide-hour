// `ActionManager::canEnterObject`'s aircraft/`FS_AIRFIELD` special case
// (reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/RTS/ActionManager.cpp:586-616):
// a deck-height aircraft at or below its carrier's deck is refused, as is
// one not above its own layer; an airfield of the same player then admits it
// only when its space is reserved or its template can reserve an available
// one. `Object::isAboveTerrain` uses the object's layer height
// (reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Object.cpp:2775-2782),
// and `Object::getCarrierDeckHeight` reads its producer's parking behavior
// (reference/ea-Object.cpp:6334-6348).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::guard::can_enter_object;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
    LandingDeckHeightOffset = 10
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object BareAirfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object DeckAirfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = Space1
    Runway1Takeoff = TakeoffStart TakeoffEnd
    Runway1Landing = LandingStart LandingEnd
    LandingDeckHeightOffset = 10
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Fighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object OtherFighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object HeliFighter
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
End
Object NeutralBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.name.as_slice() == b"Computer")
        .expect("the named computer player");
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
    let mut keys = std::mem::take(&mut data.name_keys);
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
    new_map(&mut list, &mut ctx).unwrap();
    // The test objects clear no shroud, and a human's unit may not enter
    // what is fogged for it (`isObjectShroudedForAction`): every player
    // sees the whole map.
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

fn parking_module(list: &ObjectList, airfield: usize) -> usize {
    list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

/// The parking place's own update builds its spaces; no art gives it bones,
/// so they sit on the airfield's transform.
fn build_parking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    airfield: usize,
    module: usize,
) {
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
            unreachable!("a parking place");
        };
        if state.got_info {
            return;
        }
    }
    panic!("the parking place never built its info");
}

fn airfield(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> (usize, usize) {
    let airfield = spawn(list, ctx, name, team, pos);
    let module = parking_module(list, airfield);
    build_parking(list, ctx, airfield, module);
    (airfield, module)
}

fn parking_space(
    list: &mut ObjectList,
    airfield: usize,
    module: usize,
) -> &mut oxide_hour_logic::module::ParkingSpace {
    let ModuleState::ParkingPlace(state) = &mut list.objects[airfield].modules[module].state else {
        unreachable!("a parking place");
    };
    &mut state.spaces[0]
}

fn deck_module(list: &ObjectList, carrier: usize) -> usize {
    list.objects[carrier]
        .modules
        .iter()
        .position(|m| matches!(&m.state, ModuleState::Ai(ai) if ai.flight_deck.is_some()))
        .expect("a flight deck")
}

fn build_deck(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    carrier: usize,
    module: usize,
) {
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        let ModuleState::Ai(ai) = &list.objects[carrier].modules[module].state else {
            unreachable!("a flight deck");
        };
        if ai.flight_deck.as_ref().is_some_and(|deck| deck.got_info) {
            return;
        }
    }
    panic!("the flight deck never built its info");
}

fn deck_space(
    list: &mut ObjectList,
    carrier: usize,
    module: usize,
) -> &mut oxide_hour_logic::module::FlightDeckSpace {
    let ModuleState::Ai(ai) = &mut list.objects[carrier].modules[module].state else {
        unreachable!("a flight deck");
    };
    &mut ai
        .flight_deck
        .as_mut()
        .expect("a flight deck's state")
        .spaces[0]
}

fn can_enter(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, target: usize) -> bool {
    can_enter_object(list, ctx, object, target, CommandSource::Ai, false).unwrap()
}

#[test]
fn a_reserved_space_lets_the_aircraft_enter() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let (airfield, module) = airfield(list, ctx, b"Airfield", team, [10.0, 10.0, 0.0]);
        let fighter = spawn(list, ctx, b"Fighter", team, [20.0, 20.0, 100.0]);
        parking_space(list, airfield, module).object_in_space = list.objects[fighter].id;

        assert!(can_enter(list, ctx, fighter, airfield));

        // `hasReservedSpace` reads only `m_objectInSpace`; an exit
        // reservation for that same id does not change the answer.
        parking_space(list, airfield, module).reserved_for_exit = true;
        assert!(can_enter(list, ctx, fighter, airfield));
    });
}

#[test]
fn an_available_space_lets_the_aircraft_enter_but_an_exit_reservation_does_not() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let (airfield, module) = airfield(list, ctx, b"Airfield", team, [10.0, 10.0, 0.0]);
        let fighter = spawn(list, ctx, b"Fighter", team, [20.0, 20.0, 100.0]);

        assert!(can_enter(list, ctx, fighter, airfield));

        // An empty space held for an exit is not available.
        parking_space(list, airfield, module).reserved_for_exit = true;
        assert!(!can_enter(list, ctx, fighter, airfield));

        // A live occupant takes it too.
        parking_space(list, airfield, module).reserved_for_exit = false;
        let other = spawn(list, ctx, b"OtherFighter", team, [25.0, 20.0, 0.0]);
        parking_space(list, airfield, module).object_in_space = list.objects[other].id;
        assert!(!can_enter(list, ctx, fighter, airfield));
    });
}

#[test]
fn an_airfield_without_parking_or_built_spaces_refuses_the_aircraft() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let fighter = spawn(list, ctx, b"Fighter", team, [20.0, 20.0, 100.0]);
        let bare = spawn(list, ctx, b"BareAirfield", team, [10.0, 10.0, 0.0]);
        assert!(!can_enter(list, ctx, fighter, bare));

        // `hasAvailableSpaceFor` is false until the parking place's own
        // update has built its info.
        let unbuilt = spawn(list, ctx, b"Airfield", team, [15.0, 10.0, 0.0]);
        assert!(!can_enter(list, ctx, fighter, unbuilt));
        let module = parking_module(list, unbuilt);
        build_parking(list, ctx, unbuilt, module);
        assert!(can_enter(list, ctx, fighter, unbuilt));
    });
}

#[test]
fn an_enemy_aircraft_may_not_enter() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let (airfield, _module) = airfield(list, ctx, b"Airfield", human_team, [10.0, 10.0, 0.0]);
        let enemy = spawn(list, ctx, b"Fighter", computer_team, [20.0, 20.0, 100.0]);

        assert!(!can_enter(list, ctx, enemy, airfield));
    });
}

#[test]
fn an_aircraft_not_above_its_layer_may_not_enter() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let (airfield, _module) = airfield(list, ctx, b"Airfield", team, [10.0, 10.0, 0.0]);
        let fighter = spawn(list, ctx, b"Fighter", team, [20.0, 20.0, 0.0]);
        assert!(!can_enter(list, ctx, fighter, airfield));

        set_position(list, ctx, fighter, [20.0, 20.0, 100.0]).unwrap();
        assert!(can_enter(list, ctx, fighter, airfield));
    });
}

#[test]
fn a_deck_height_aircraft_at_or_below_the_carrier_deck_may_not_enter() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let (airfield, _module) = airfield(list, ctx, b"Airfield", team, [10.0, 10.0, 0.0]);
        let fighter = spawn(list, ctx, b"Fighter", team, [20.0, 20.0, 10.0]);
        list.objects[fighter].producer = list.objects[airfield].id;
        list.objects[fighter].status |= status_bit("DECK_HEIGHT_OFFSET");

        // `getCarrierDeckHeight() >= getPosition()->z` refuses the exact
        // deck height and anything below it.
        assert!(!can_enter(list, ctx, fighter, airfield));

        set_position(list, ctx, fighter, [20.0, 20.0, 11.0]).unwrap();
        assert!(can_enter(list, ctx, fighter, airfield));
    });
}

#[test]
fn a_helipad_unit_needs_a_reservation_rather_than_an_available_space() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let (airfield, module) = airfield(list, ctx, b"Airfield", team, [10.0, 10.0, 0.0]);
        let heli = spawn(list, ctx, b"HeliFighter", team, [20.0, 20.0, 100.0]);

        // `shouldReserveDoorWhenQueued` is false for PRODUCED_AT_HELIPAD,
        // so the free space alone does not admit it.
        assert!(!can_enter(list, ctx, heli, airfield));

        parking_space(list, airfield, module).object_in_space = list.objects[heli].id;
        assert!(can_enter(list, ctx, heli, airfield));
    });
}

#[test]
fn a_flight_deck_is_a_parking_place_behavior_interface_too() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let carrier = spawn(list, ctx, b"DeckAirfield", team, [10.0, 10.0, 0.0]);
        let module = deck_module(list, carrier);
        build_deck(list, ctx, carrier, module);
        let fighter = spawn(list, ctx, b"Fighter", team, [20.0, 20.0, 100.0]);

        assert!(can_enter(list, ctx, fighter, carrier));

        let other = spawn(list, ctx, b"OtherFighter", team, [25.0, 20.0, 0.0]);
        deck_space(list, carrier, module).object_in_space = list.objects[other].id;
        assert!(!can_enter(list, ctx, fighter, carrier));

        deck_space(list, carrier, module).object_in_space = list.objects[fighter].id;
        assert!(can_enter(list, ctx, fighter, carrier));
    });
}

#[test]
fn a_non_aircraft_enter_still_uses_the_contain_path() {
    with_game(|list, ctx, human, _computer| {
        let human_team = team(ctx, human);
        let neutral_team = team(ctx, 0);
        let rifleman = spawn(list, ctx, b"Rifleman", human_team, [20.0, 20.0, 0.0]);
        let bunker = spawn(list, ctx, b"NeutralBunker", neutral_team, [10.0, 10.0, 0.0]);

        assert!(can_enter(list, ctx, rifleman, bunker));
    });
}
