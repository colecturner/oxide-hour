// `FlightDeckBehavior::reserveSpace` calls `buildInfo` first: a jet asking
// for a space before the deck's first update makes the deck build its
// spaces, runways and payload jets there and then, rather than stopping on
// an unported case. The deck's payload holds its space until it is
// released, and a later reserve purges a dead holder and reuses the space.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_follow_path;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, FlightDeck, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;
use std::f32::consts::FRAC_PI_2;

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
Object ReserveCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = Park01
    DefaultConditionState
      Model = CARRIER
    End
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = Park01
    Runway1Takeoff = Park01 Park01
    Runway1Landing = Park01 Park01
    Runway1Taxi = Park01
    Runway1Creation = Park01
    PayloadTemplate = ReservePayload
    LandingDeckHeightOffset = 45
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object ReservePayload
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
Object ReserveJet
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

const CARRIER_POSITION: [f32; 3] = [100.0, 100.0, 0.0];

fn with_game<F>(art: Option<&RefCell<ArtLibrary>>, f: F)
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
        art,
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// A jet produced by the carrier, at the deck's height, as a door exit
/// leaves it.
fn make_exit_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    carrier: usize,
) -> (usize, usize) {
    let jet = new_object(list, ctx, template(ctx, b"ReserveJet"), Some(team), 0).unwrap();
    set_position(list, ctx, jet, CARRIER_POSITION).unwrap();
    list.objects[jet].producer = id(list, carrier);
    list.objects[jet].status |= status_bit("DECK_HEIGHT_OFFSET");
    (jet, ai_module(list, jet))
}

/// `aiFollowPath` with `exit_production`: a jet leaving its factory by the
/// door, whose taxi state reserves a deck space before any deck update.
fn follow_exit_production(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    jet: usize,
    module: usize,
    carrier: usize,
) {
    let result = ai_follow_path(
        list,
        ctx,
        jet,
        module,
        vec![CARRIER_POSITION],
        id(list, carrier),
        CommandSource::Player,
        true,
    );
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_reserve_before_the_first_update_builds_the_deck_and_its_payload() {
    let art = carrier_art();
    with_game(Some(&art), |list, ctx, team| {
        let carrier =
            new_object(list, ctx, template(ctx, b"ReserveCarrier"), Some(team), 0).unwrap();
        set_position(list, ctx, carrier, CARRIER_POSITION).unwrap();
        set_orientation(list, ctx, carrier, FRAC_PI_2).unwrap();
        let (jet, module) = make_exit_jet(list, ctx, team, carrier);
        let jet_id = id(list, jet);
        assert!(!deck(list, carrier).got_info);

        follow_exit_production(list, ctx, jet, module, carrier);

        let d = deck(list, carrier);
        assert!(d.got_info);
        assert_eq!(d.spaces.len(), 1);
        // Park01 is 10 along the model's x and 2 up; the carrier's quarter
        // turn sends the 10 along world y, exactly as
        // `getSingleLogicalBonePosition` places the space's bone.
        let expected = [100.0, 110.0, 2.0];
        assert!(
            d.spaces[0]
                .prep
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-5),
            "{:?}",
            d.spaces[0].prep
        );
        assert!((d.spaces[0].orientation - FRAC_PI_2).abs() < 1e-5);
        assert_eq!(d.spaces[0].runway, 0);
        assert_eq!(d.runways.len(), 1);

        let payload_id = d.spaces[0].object_in_space;
        assert_ne!(payload_id, INVALID_ID);
        assert_ne!(payload_id, jet_id);
        let payload = list.find(payload_id).expect("the deck's payload jet");
        assert_eq!(list.objects[payload].producer, id(list, carrier));
        assert!(
            list.objects[payload]
                .position
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-5),
            "{:?}",
            list.objects[payload].position
        );
        assert_ne!(
            list.objects[payload].status & status_bit("DECK_HEIGHT_OFFSET"),
            0
        );
        // The payload the build made holds the only space, so the jet that
        // asked for one did not take it.
        assert_eq!(d.spaces[0].object_in_space, payload_id);
    });
}

#[test]
fn a_space_is_reused_only_after_its_jet_is_released_or_effectively_dead() {
    with_game(None, |list, ctx, team| {
        let carrier =
            new_object(list, ctx, template(ctx, b"ReserveCarrier"), Some(team), 0).unwrap();
        set_position(list, ctx, carrier, CARRIER_POSITION).unwrap();
        let (first, first_module) = make_exit_jet(list, ctx, team, carrier);
        follow_exit_production(list, ctx, first, first_module, carrier);
        let payload_id = deck(list, carrier).spaces[0].object_in_space;
        assert_ne!(payload_id, INVALID_ID);

        // Another jet reserves nothing while the payload holds the space.
        let (second, second_module) = make_exit_jet(list, ctx, team, carrier);
        follow_exit_production(list, ctx, second, second_module, carrier);
        assert_eq!(deck(list, carrier).spaces[0].object_in_space, payload_id);

        // Releasing the payload through its deletion callback frees the
        // space, and the next reserve takes it.
        let payload = list.find(payload_id).expect("the payload jet");
        destroy_object(list, ctx, payload).unwrap();
        assert_eq!(deck(list, carrier).spaces[0].object_in_space, INVALID_ID);
        follow_exit_production(list, ctx, second, second_module, carrier);
        assert_eq!(
            deck(list, carrier).spaces[0].object_in_space,
            id(list, second)
        );

        // An effectively dead holder is purged by the next reserve.
        let (third, third_module) = make_exit_jet(list, ctx, team, carrier);
        list.objects[second].effectively_dead = true;
        follow_exit_production(list, ctx, third, third_module, carrier);
        assert_eq!(
            deck(list, carrier).spaces[0].object_in_space,
            id(list, third)
        );
    });
}

/// A W3D file of one model and its tree, named `name`: a root, then
/// each bone on it with its translation and quaternion.
fn w3d_model(model: &str, bones: &[(&str, [f32; 3], [f32; 4])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, t, q) in bones {
        pivots.push(pivot(n, 0, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// `Art\W3D\CARRIER.w3d`: `PARK01` at the model's (10, 0, 2).
fn carrier_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "CARRIER",
        &[("PARK01", [10.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0])],
    );
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\CARRIER.w3d")
            .then(|| w3d.clone()))
    }))
}
