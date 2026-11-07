// `FlightDeckBehavior::buildInfo` steps `row` bones into each runway's
// `Runway<n>Spaces` list. The original's loop has a comma where it meant
// `&&`, so a runway that lists fewer spaces than `NumSpacesPerRunway`
// advances past the list and looks up an undefined bone name. The port
// deterministically takes `getSingleLogicalBonePosition`'s failed-lookup
// fallback, the carrier's position and transform: every row still gets a
// space and a payload jet, the extra ones on the carrier. This covers the
// first update and the on-demand build a runway reservation asks for.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::flight_deck::reserve_runway;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{FlightDeck, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectId, ObjectList,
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
Object ShortCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = R1S1
    DefaultConditionState
      Model = CARRIER
    End
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1
    Runway1Takeoff = R1S1 R1S1
    Runway1Landing = R1S1 R1S1
    Runway1Taxi = R1S1
    Runway1Creation = R1S1
    PayloadTemplate = RowPayload
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object MixedCarrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = R1S1
    ExtraPublicBone = R1S2
    ExtraPublicBone = R2S1
    DefaultConditionState
      Model = CARRIER
    End
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 2
    NumSpacesPerRunway = 2
    Runway1Spaces = R1S1 R1S2
    Runway2Spaces = R2S1
    Runway1Takeoff = R1S1 R1S1
    Runway1Landing = R1S1 R1S1
    Runway2Takeoff = R2S1 R2S1
    Runway2Landing = R2S1 R2S1
    PayloadTemplate = RowPayload
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object RowPayload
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

fn make_carrier(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    name: &[u8],
    orientation: f32,
) -> usize {
    let carrier = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, carrier, CARRIER_POSITION).unwrap();
    set_orientation(list, ctx, carrier, orientation).unwrap();
    carrier
}

fn assert_close(actual: [f32; 3], expected: [f32; 3]) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "{actual:?} != {expected:?}"
    );
}

fn assert_payload_at(
    list: &ObjectList,
    carrier: usize,
    space: &iron_dunes_logic::module::FlightDeckSpace,
    expected: [f32; 3],
) {
    let payload = list
        .find(space.object_in_space)
        .expect("a payload jet in the space");
    assert_eq!(list.objects[payload].producer, id(list, carrier));
    assert_ne!(
        list.objects[payload].status & status_bit("DECK_HEIGHT_OFFSET"),
        0
    );
    assert_close(list.objects[payload].position, expected);
    assert_close(space.prep, expected);
}

#[test]
fn a_short_runway_puts_its_extra_rows_on_the_carrier() {
    let art = carrier_art(&[("R1S1", [10.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0])]);
    with_game(Some(&art), |list, ctx, team| {
        let carrier = make_carrier(list, ctx, team, b"ShortCarrier", FRAC_PI_2);
        // New update modules wake at frame 1, so the deck builds on the
        // second update.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();

        let d = deck(list, carrier);
        assert!(d.got_info);
        assert!(d.has_payload);
        assert_eq!(d.spaces.len(), 2);
        assert_eq!(d.spaces[0].runway, 0);
        assert_eq!(d.spaces[1].runway, 0);
        // The listed bone is a quarter turn from the carrier's facing.
        assert_close(d.spaces[0].prep, [100.0, 110.0, 2.0]);
        assert!((d.spaces[0].orientation - FRAC_PI_2).abs() < 1e-5);
        // The row past the list has no bone: the carrier itself.
        assert_close(d.spaces[1].prep, CARRIER_POSITION);
        assert!((d.spaces[1].orientation - FRAC_PI_2).abs() < 1e-5);

        assert_payload_at(list, carrier, &d.spaces[0], [100.0, 110.0, 2.0]);
        assert_payload_at(list, carrier, &d.spaces[1], CARRIER_POSITION);
        assert_ne!(d.spaces[0].object_in_space, d.spaces[1].object_in_space);
    });
}

#[test]
fn a_mixed_deck_keeps_row_major_order_and_builds_on_demand() {
    let art = carrier_art(&[
        ("R1S1", [10.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0]),
        ("R1S2", [20.0, 0.0, 3.0], [0.0, 0.0, 0.0, 1.0]),
        ("R2S1", [30.0, 0.0, 4.0], [0.0, 0.0, 0.0, 1.0]),
    ]);
    with_game(Some(&art), |list, ctx, team| {
        let carrier = make_carrier(list, ctx, team, b"MixedCarrier", 0.0);
        let module = ai_module(list, carrier);
        assert!(!deck(list, carrier).got_info);
        // A reservation before the first update builds the deck on demand.
        assert!(!reserve_runway(
            list,
            ctx,
            carrier,
            module,
            iron_dunes_logic::object::INVALID_ID,
            false,
        )
        .unwrap());

        let d = deck(list, carrier);
        assert!(d.got_info);
        // Runway 1 space 1, runway 2 space 1, runway 1 space 2, then
        // runway 2 space 2, which has no bone and uses the carrier.
        let expected = [
            ([110.0, 100.0, 2.0], 0, [110.0, 100.0, 2.0]),
            ([130.0, 100.0, 4.0], 1, [130.0, 100.0, 4.0]),
            ([120.0, 100.0, 3.0], 0, [120.0, 100.0, 3.0]),
            (CARRIER_POSITION, 1, CARRIER_POSITION),
        ];
        assert_eq!(d.spaces.len(), expected.len());
        for (space, (prep, runway, payload)) in d.spaces.iter().zip(expected) {
            assert_close(space.prep, prep);
            assert_eq!(space.runway, runway);
            assert!((space.orientation - 0.0).abs() < 1e-5);
            assert_payload_at(list, carrier, space, payload);
        }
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

fn carrier_art(bones: &[(&str, [f32; 3], [f32; 4])]) -> RefCell<ArtLibrary> {
    let w3d = w3d_model("CARRIER", bones);
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\CARRIER.w3d")
            .then(|| w3d.clone()))
    }))
}
