//! `DynamicGeometryInfoUpdate` and `FirestormDynamicGeometryInfoUpdate`
//! through the real INI, object lifecycle and frame loop. The originals are
//! `reference/ea-DynamicGeometryInfoUpdate.cpp` and
//! `reference/ea-FirestormDynamicGeometryInfoUpdate.cpp`.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{health, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

// Durations: 90 ms is 3 frames, 990 ms is 30 and 490 ms is 15 (rounded
// up from 2.7, 29.7 and 14.7).
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Firestorm
  KindOf = IMMOBILE
  Behavior = FirestormDynamicGeometryInfoUpdate ModuleTag_Firestorm
    InitialDelay = 90
    InitialHeight = 20
    InitialMajorRadius = 10
    FinalHeight = 40
    FinalMajorRadius = 30
    TransitionTime = 990
    DelayBetweenDamageFrames = 490
    DamageAmount = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
  GeometryMinorRadius = 7
  GeometryHeight = 1
End
Object Pulsing
  KindOf = IMMOBILE
  Behavior = DynamicGeometryInfoUpdate ModuleTag_Geometry
    InitialMajorRadius = 2
    InitialMinorRadius = 3
    InitialHeight = 4
    FinalMajorRadius = 12
    FinalMinorRadius = 13
    FinalHeight = 14
    TransitionTime = 300
    ReverseAtTransitionTime = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 1
  GeometryMinorRadius = 1
  GeometryHeight = 1
End
Object Tree
  KindOf = IMMOBILE
  Body = HighlanderBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Victim
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    list.partition.init(&data.global_data, Some(&terrain));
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
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn run_until(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
}

#[test]
fn a_firestorm_grows_its_cylinder_and_burns_what_it_covers_on_its_damage_frames() {
    with_game(|list, ctx| {
        let firestorm = spawn(list, ctx, b"Firestorm", [200.0, 200.0, 0.0]);
        // Inside the starting circle by its bounding sphere: 12 away with
        // a radius of 4.
        let near = spawn(list, ctx, b"Victim", [212.0, 200.0, 0.0]);
        // Over it, but more than MaxHeightForDamage (20) above.
        let above = spawn(list, ctx, b"Victim", [200.0, 200.0, 25.0]);
        // Beyond even the final 30 unit circle.
        let far = spawn(list, ctx, b"Victim", [260.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // The damage scan runs once `frame - m_lastDamageFrame` (from 0)
        // reaches 15, and every 15 frames after.
        run_until(list, ctx, 15);
        assert_eq!(health(&list.objects[near]), 100.0);
        run_until(list, ctx, 16);
        assert_eq!(health(&list.objects[near]), 90.0);
        run_until(list, ctx, 31);
        assert_eq!(health(&list.objects[near]), 80.0);
        assert_eq!(health(&list.objects[above]), 100.0);
        assert_eq!(health(&list.objects[far]), 100.0);

        // The transition ends at its final values; a cylinder's minor
        // radius is its major one, whatever the template said.
        run_until(list, ctx, 60);
        let geometry = list.objects[firestorm].geometry;
        assert_eq!(geometry.major_radius, 30.0);
        assert_eq!(geometry.minor_radius, 30.0);
        assert_eq!(geometry.height, 40.0);
    });
}

// `doDamageScan` sets one damage info before the scan and hands it to every
// object in range (retail 0x68bbb9-0x68bc55), so a highlander body at one
// hit point, which binds the amount to nothing, spares the victims scanned
// after it. The scan order is the partition's: here the tree comes first.
#[test]
fn a_highlander_in_a_firestorm_binds_the_damage_for_later_victims() {
    with_game(|list, ctx| {
        let _firestorm = spawn(list, ctx, b"Firestorm", [200.0, 200.0, 0.0]);
        let near = spawn(list, ctx, b"Victim", [205.0, 200.0, 0.0]);
        let tree = spawn(list, ctx, b"Tree", [212.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();

        run_until(list, ctx, 16);
        assert_eq!(health(&list.objects[tree]), 1.0);
        assert_eq!(health(&list.objects[near]), 100.0);
    });
}

#[test]
fn a_reversing_geometry_grows_then_shrinks_back_and_stops() {
    with_game(|list, ctx| {
        let pulsing = spawn(list, ctx, b"Pulsing", [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let mut largest = 0.0f32;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            largest = largest.max(list.objects[pulsing].geometry.major_radius);
        }
        // A box keeps all three: up to the final values, then back.
        assert_eq!(largest, 12.0);
        let geometry = list.objects[pulsing].geometry;
        assert_eq!(
            (
                geometry.major_radius,
                geometry.minor_radius,
                geometry.height
            ),
            (2.0, 3.0, 4.0)
        );
    });
}
