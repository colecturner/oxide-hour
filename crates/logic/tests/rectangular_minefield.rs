// `GenerateMinefieldBehavior::placeMinesAroundRect` and
// `placeMinesAlongLine` on a real flat map: a box field lays its expanded
// perimeter from the object's transform matrix, and `AlwaysCircular` keeps
// the existing circular path.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::{GenerateMinefield, MinefieldGlobals};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::update_obj_values_from_map_properties;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Upgrade Upgrade_ChinaMines
  Type = OBJECT
End
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  ClipSize = 0
End
Object TestMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    NumVirtualMines = 8
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 1.0
End
Object TestBoxLayer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    DistanceAroundObject = 40.0
    SmartBorder = Yes
    SmartBorderSkipInterior = Yes
    AlwaysCircular = No
    Upgradable = Yes
    RandomJitter = 0%
  End
  Geometry = BOX
  GeometryMajorRadius = 50.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 10.0
End
Object TestCircularBoxLayer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    DistanceAroundObject = 40.0
    SmartBorder = Yes
    SmartBorderSkipInterior = Yes
    AlwaysCircular = Yes
    Upgradable = Yes
    RandomJitter = 0%
  End
  Geometry = BOX
  GeometryMajorRadius = 50.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 10.0
End
Object TestJitterBoxLayer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    DistanceAroundObject = 40.0
    SmartBorder = Yes
    SmartBorderSkipInterior = Yes
    AlwaysCircular = No
    Upgradable = Yes
    RandomJitter = 10%
  End
  Geometry = BOX
  GeometryMajorRadius = 50.0
  GeometryMinorRadius = 20.0
  GeometryHeight = 10.0
End
";

/// A flat 41 by 41 map with the partition and pathfinder built, so
/// `placeMineAt` runs through the real map and object lifecycle.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionChina".into()),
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
        frame: 2,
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
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

/// A box building at [100, 100, 0], on the human team, with its map
/// objects and partition already in place.
fn spawn_building(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let team = ctx.players.players[1].default_team.unwrap();
    let building = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, building, [100.0, 100.0, 0.0]).unwrap();
    pathfind::new_map(list, ctx);
    partition::update(list, ctx).unwrap();
    building
}

/// The real map-property grant of `Upgrade_ChinaMines`, which runs the
/// minefield's upgrade implementation.
fn grant_china_mines(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
) -> std::io::Result<()> {
    let mut properties = Dict::default();
    let key = ctx.name_keys.name_to_key(b"objectGrantUpgrade0");
    properties.set(key, DictValue::AsciiString(b"Upgrade_ChinaMines".to_vec()));
    update_obj_values_from_map_properties(list, building, &properties, ctx)
}

fn generate(list: &ObjectList, building: usize) -> &GenerateMinefield {
    list.objects[building]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(state) => Some(&**state),
            _ => None,
        })
        .expect("a GenerateMinefieldBehavior")
}

fn mine_positions(list: &ObjectList, building: usize) -> Vec<[f32; 3]> {
    generate(list, building)
        .mine_list
        .iter()
        .map(|&id| list.objects[list.find(id).expect("a generated mine")].position)
        .collect()
}

/// The distance from `pt` to the segment `start`..`end`, in the XY plane.
fn distance_to_segment(pt: [f32; 3], start: [f32; 3], end: [f32; 3]) -> f32 {
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let (px, py) = (pt[0] - start[0], pt[1] - start[1]);
    let len_sqr = dx * dx + dy * dy;
    let t = ((px * dx + py * dy) / len_sqr).clamp(0.0, 1.0);
    let (cx, cy) = (start[0] + t * dx, start[1] + t * dy);
    ((pt[0] - cx).powi(2) + (pt[1] - cy).powi(2)).sqrt()
}

/// A 50 by 20 box plus the mine's 5-unit radius is 55 by 25. Each long
/// edge is 110 long and each short edge 50. The retail
/// `REAL_TO_INT_CEIL` is `fast_float_ceil`, which adds just under one in
/// single precision before truncating, so an exact `110 / 10 = 11` becomes
/// 12 and an exact `50 / 10 = 5` becomes 6. Each edge places from one step
/// in through its far corner: 12 + 6 + 12 + 6 = 36 mines, with each
/// expanded corner placed once as an edge's end.
#[test]
fn a_box_smart_border_lays_mines_along_the_expanded_edges() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestBoxLayer");
        grant_china_mines(list, ctx, building).unwrap();

        let state = generate(list, building);
        assert!(state.generated);
        assert_eq!(state.mine_list.len(), 36);

        let positions = mine_positions(list, building);
        let corners = [
            [155.0, 125.0, 0.0],
            [45.0, 125.0, 0.0],
            [45.0, 75.0, 0.0],
            [155.0, 75.0, 0.0],
        ];
        let edges = [
            (corners[0], corners[1], 12),
            (corners[1], corners[2], 6),
            (corners[2], corners[3], 12),
            (corners[3], corners[0], 6),
        ];

        let mut first = 0;
        for (start, end, count) in edges {
            let edge = &positions[first..first + count];
            for &pt in edge {
                assert!(
                    distance_to_segment(pt, start, end) < 1e-3,
                    "{pt:?} is not on the edge {start:?}..{end:?}"
                );
                assert_eq!(pt[2], 0.0, "the flat map's ground height");
            }
            first += count;
        }
        assert_eq!(first, positions.len());

        // `skipOneAtStart` leaves the start corner to the previous edge and
        // includes the end corner, so every corner has exactly one mine.
        for corner in corners {
            let at_corner = positions
                .iter()
                .filter(|&&pt| (pt[0] - corner[0]).abs() < 1e-3 && (pt[1] - corner[1]).abs() < 1e-3)
                .count();
            assert_eq!(at_corner, 1, "corner {corner:?}");
        }
    });
}

/// Each line candidate takes two jitter draws and then `placeMineAt`'s
/// orientation draw, in that order, and the field consumes no other logic
/// random values.
#[test]
fn rectangular_jitter_is_two_draws_before_the_orientation() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestJitterBoxLayer");
        let mut expected = ctx.random.clone();
        grant_china_mines(list, ctx, building).unwrap();

        let state = generate(list, building);
        assert_eq!(state.mine_list.len(), 36);
        let mines: Vec<usize> = state
            .mine_list
            .iter()
            .map(|&id| list.find(id).expect("a generated mine"))
            .collect();
        let corners = [
            [155.0, 125.0, 0.0],
            [45.0, 125.0, 0.0],
            [45.0, 75.0, 0.0],
            [155.0, 75.0, 0.0],
        ];
        let edges = [
            (corners[0], corners[1], 12),
            (corners[1], corners[2], 6),
            (corners[2], corners[3], 12),
            (corners[3], corners[0], 6),
        ];

        let jitter = 0.5;
        let mut made = 0;
        for (start, end, count) in edges {
            let (dx, dy): (f32, f32) = (end[0] - start[0], end[1] - start[1]);
            let len = (dx * dx + dy * dy).sqrt();
            let inc = len / count as f32;
            let mut place = inc;
            for _ in 0..count {
                let x = start[0] + place * dx / len;
                let y = start[1] + place * dy / len;
                let jx = expected.real_f32(-jitter, jitter);
                let jy = expected.real_f32(-jitter, jitter);
                let orient = expected.real_f32(-std::f32::consts::PI, std::f32::consts::PI);
                let mine = &list.objects[mines[made]];
                assert!((mine.position[0] - (x + jx)).abs() < 1e-4);
                assert!((mine.position[1] - (y + jy)).abs() < 1e-4);
                assert_eq!(mine.position[2], 0.0);
                // `setPosition` re-aligns a slope sticker and `setTransformMatrix`
                // takes the angle back from the matrix (`Get_Z_Rotation`), which
                // can differ from the drawn angle in the last place.
                let r = mine.rotation.expect("an aligned rotation");
                assert_eq!(
                    mine.orientation,
                    iron_dunes_core::fast_math::x87_atan2(r[1][0], r[0][0])
                );
                assert!((mine.orientation - orient).abs() < 1e-6);
                made += 1;
                place += inc;
            }
        }
        assert_eq!(made, mines.len());
        assert_eq!(*ctx.random, expected);
    });
}

/// `AlwaysCircular` converts the box to a cylinder before the mine's
/// radius is added: the radius is the box's bounding circle
/// `sqrt(50^2 + 20^2)` plus 5, so `ceil(2 pi r / 10) = 37` mines, not the
/// bounding circle of the already-expanded 55 by 25 box.
#[test]
fn always_circular_keeps_the_existing_circle_path() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestCircularBoxLayer");
        grant_china_mines(list, ctx, building).unwrap();

        let radius = (50.0f32 * 50.0 + 20.0 * 20.0).sqrt() + 5.0;
        let state = generate(list, building);
        assert!(state.generated);
        assert_eq!(state.mine_list.len(), 37);
        assert_eq!(
            state.mine_list.len(),
            ((2.0 * std::f32::consts::PI * radius) / 10.0).ceil() as usize
        );

        let positions = mine_positions(list, building);
        for &pt in &positions {
            let (dx, dy) = (pt[0] - 100.0, pt[1] - 100.0);
            assert!(((dx * dx + dy * dy).sqrt() - radius).abs() < 1e-3);
            assert_eq!(pt[2], 0.0);
        }
        assert_eq!(positions[0], [100.0 + radius, 100.0, 0.0]);
    });
}

/// The stock map-property grant through `Upgrade_ChinaMines` still runs
/// the upgrade implementation and records every mine it makes.
#[test]
fn china_mines_generates_the_box_field_and_fills_the_mine_list() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestBoxLayer");
        let building_id = list.objects[building].id;
        let mine_template = template(ctx, b"TestMine");

        grant_china_mines(list, ctx, building).unwrap();

        let state = generate(list, building);
        assert!(state.generated);
        assert_eq!(state.mine_list.len(), 36);
        for &id in &state.mine_list {
            let mine = &list.objects[list.find(id).expect("a tracked mine is live")];
            assert_eq!(mine.template, mine_template);
            assert_eq!(mine.producer, building_id);
            assert!(!mine.effectively_dead);
        }
    });
}

/// The corners come from the object's transform matrix, not from adding
/// the radii to the target: a box turned a quarter turn swaps the major
/// and minor extents on the map.
#[test]
fn the_rectangle_follows_the_object_transform() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestBoxLayer");
        set_orientation(list, ctx, building, std::f32::consts::FRAC_PI_2).unwrap();

        grant_china_mines(list, ctx, building).unwrap();

        let mut positions = mine_positions(list, building);
        assert_eq!(positions.len(), 36);
        // The 55 by 25 rectangle is now 25 wide in x and 55 tall in y.
        let xs: Vec<f32> = positions.iter().map(|pt| pt[0]).collect();
        let ys: Vec<f32> = positions.iter().map(|pt| pt[1]).collect();
        let min_max = |v: &[f32]| {
            v.iter()
                .copied()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                })
        };
        let (min_x, max_x) = min_max(&xs);
        let (min_y, max_y) = min_max(&ys);
        assert!((min_x - 75.0).abs() < 1e-3);
        assert!((max_x - 125.0).abs() < 1e-3);
        assert!((min_y - 45.0).abs() < 1e-3);
        assert!((max_y - 155.0).abs() < 1e-3);
        positions.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(positions.windows(2).all(|w| w[0] != w[1]));
    });
}
