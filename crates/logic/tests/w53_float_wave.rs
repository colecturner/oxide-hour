// FloatUpdate's water snap and the object creation list's `FLOATING`
// disposition. The original is `reference/ea-FloatUpdate.cpp` (lines
// 100-132) and `reference/ea-ObjectCreationList.cpp` (lines 1236-1243).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object FloatBuoy
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FloatUpdate ModuleTag_Float
    Enabled = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object FloatWreck
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FloatUpdate ModuleTag_Float
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
ObjectCreationList OCL_FloatBuoy
  CreateObject
    ObjectNames = FloatBuoy
    Count = 1
    Disposition = LIKE_EXISTING FLOATING
  End
End
ObjectCreationList OCL_FloatWreck
  CreateObject
    ObjectNames = FloatWreck
    Count = 1
    Disposition = LIKE_EXISTING FLOATING
  End
End
Object FloatBuoySite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_FloatBuoy
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object FloatWreckSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_FloatWreck
    MinDelay = 1
    MaxDelay = 1
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// A flat map with a square water area at z 50.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    with_ground(0, f);
}

/// [`with_game`] with the height map's raw height: a raw unit is 10/16
/// of a world unit, so 200 is z 125.
fn with_ground<F>(raw_height: u8, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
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
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![raw_height; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let triggers = [PolygonTrigger {
        is_water_area: true,
        points: vec![
            [100, 100, 50],
            [300, 100, 50],
            [300, 300, 50],
            [100, 300, 50],
        ],
        ..PolygonTrigger::default()
    }];
    let terrain = Terrain::new(&height_map, &triggers, false);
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
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// A made module first updates in the frame after its creation frame.
fn run_frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> std::io::Result<()> {
    update_objects(list, ctx)
}

#[test]
fn an_enabled_float_snaps_to_the_water_then_to_zero_away_from_it() {
    with_game(|list, ctx| {
        let buoy = spawn(list, ctx, b"FloatBuoy", [200.0, 200.0, 7.0]);
        // Frame 0 schedules; frame 1 runs FloatUpdate and snaps to the
        // area's z, which is 50 even though the ground is below it.
        run_frame(list, ctx).unwrap();
        run_frame(list, ctx).unwrap();
        assert_eq!(list.objects[buoy].position[2], 50.0);

        // Outside every water area `isUnderwater` leaves `waterZ`
        // untouched; the port's deterministic zero is used.
        set_position(list, ctx, buoy, [10.0, 10.0, 7.0]).unwrap();
        run_frame(list, ctx).unwrap();
        assert_eq!(list.objects[buoy].position[2], 0.0);
    });
}

#[test]
fn an_enabled_float_snaps_even_when_the_ground_is_above_the_water() {
    // `isUnderwater` answers false here, but it still writes the water
    // height, and FloatUpdate ignores the answer: z becomes 50, below
    // the ground's z 125.
    with_ground(200, |list, ctx| {
        let buoy = spawn(list, ctx, b"FloatBuoy", [200.0, 200.0, 7.0]);
        run_frame(list, ctx).unwrap();
        run_frame(list, ctx).unwrap();
        assert_eq!(list.objects[buoy].position[2], 50.0);
    });
}

#[test]
fn a_float_disabled_by_its_data_keeps_its_height() {
    with_game(|list, ctx| {
        let wreck = spawn(list, ctx, b"FloatWreck", [200.0, 200.0, 7.0]);
        run_frame(list, ctx).unwrap();
        run_frame(list, ctx).unwrap();
        assert_eq!(list.objects[wreck].position[2], 7.0);
    });
}

#[test]
fn an_ocl_floating_nugget_leaves_an_enabled_float_alone() {
    with_game(|list, ctx| {
        let site = spawn(list, ctx, b"FloatBuoySite", [200.0, 200.0, 7.0]);
        let mut frames = 0;
        while list.objects.len() == 1 && frames < 20 {
            run_frame(list, ctx).expect("FLOATING must not stop an enabled FloatUpdate");
            frames += 1;
        }
        assert_eq!(list.objects.len(), 2, "the list made one buoy");
        let made = (0..list.objects.len())
            .find(|&i| i != site)
            .expect("the made buoy");
        assert_eq!(
            list.objects[made].template,
            ctx.things.find_index(b"FloatBuoy").unwrap()
        );
        // The made buoy floats on the next frame.
        run_frame(list, ctx).unwrap();
        assert_eq!(list.objects[made].position[2], 50.0);
    });
}

#[test]
fn an_ocl_floating_nugget_names_a_disabled_float_update_stop() {
    with_game(|list, ctx| {
        spawn(list, ctx, b"FloatWreckSite", [200.0, 200.0, 7.0]);
        let mut error = None;
        for _ in 0..20 {
            if let Err(e) = run_frame(list, ctx) {
                error = Some(e);
                break;
            }
        }
        let error = error.expect("a disabled FloatUpdate is an explicit stop");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        let message = error.to_string();
        assert!(message.contains("disabled float update"), "{message}");
        assert!(message.contains("runtime enabled state"), "{message}");
    });
}
