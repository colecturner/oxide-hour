// `GenerateMinefieldBehavior::placeMines`'s non-smart branches:
// `placeMinesAroundCircle` for a border-only field at the geometry
// expanded by `DistanceAroundObject`, and `placeMinesInFootprint` for a
// field filling that expanded geometry. A smart border keeps the existing
// ring path. All run through the real INI, map, partition and object
// lifecycle, with the stock `Upgrade_ChinaMines` grant as the entry point.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::{GenerateMinefield, MinefieldGlobals};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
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
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object TestBorderCylinder
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    DistanceAroundObject = 20.0
    BorderOnly = Yes
    SmartBorder = No
    AlwaysCircular = No
    RandomJitter = 0%
    Upgradable = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object TestFootprintCylinder
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    DistanceAroundObject = 20.0
    MinesPerSquareFoot = 0.1
    BorderOnly = No
    SmartBorder = No
    AlwaysCircular = No
    RandomJitter = 0%
    Upgradable = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object TestSmartCylinder
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    DistanceAroundObject = 12.0
    SmartBorder = Yes
    SmartBorderSkipInterior = Yes
    AlwaysCircular = No
    RandomJitter = 0%
    Upgradable = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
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

/// A field at [100, 100, 0], on the human team, with its map objects and
/// partition already in place.
fn spawn_building(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let team = ctx.players.players[1].default_team.unwrap();
    let building = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, building, [100.0, 100.0, 0.0]).unwrap();
    pathfind::new_map(list, ctx);
    partition::update(list, ctx).unwrap();
    building
}

/// The real map-property grant of `Upgrade_ChinaMines`, which runs the
/// minefield's upgrade implementation and so `placeMines`.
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

fn radius_from(pt: [f32; 3], center: [f32; 3]) -> f32 {
    let (dx, dy) = (pt[0] - center[0], pt[1] - center[1]);
    (dx * dx + dy * dy).sqrt()
}

/// A radius-10 border-only cylinder expanded by `DistanceAroundObject`
/// 20 puts every mine on the radius-30 circle. `placeMinesAroundCircle`
/// computes `REAL_TO_INT_CEIL(2 pi 30 / (2 * 1))`: 94.247 rounded up to
/// 95, from angle zero while below `2 pi` less half a step. With no
/// jitter every mine stays centered on that circle.
#[test]
fn a_border_only_cylinder_rings_the_expanded_radius_once() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestBorderCylinder");
        grant_china_mines(list, ctx, building).unwrap();

        let state = generate(list, building);
        assert!(state.generated);
        assert_eq!(state.mine_list.len(), 95);
        assert_eq!(
            state.mine_list.len(),
            ((2.0 * std::f32::consts::PI * 30.0) / 2.0).ceil() as usize
        );

        let center = [100.0, 100.0, 0.0];
        let positions = mine_positions(list, building);
        for &pt in &positions {
            assert!(
                (radius_from(pt, center) - 30.0).abs() < 1e-3,
                "{pt:?} is not on the radius-30 border"
            );
            assert_eq!(pt[2], 0.0);
        }
        // Angle zero is the +x point.
        assert!((positions[0][0] - 130.0).abs() < 1e-3);
        assert!((positions[0][1] - 100.0).abs() < 1e-3);
    });
}

/// A non-border cylinder expanded by 20 holds `ceil(0.1 * pi * 30^2)` =
/// 283 candidates at most. Points inside the object's original radius-10
/// footprint are skipped, and `placeMineAt` can also skip a candidate
/// under a structure or on bad ground, so the count is somewhere in
/// `1..=283`; every mine that is made is between the two footprints and
/// at least two mine radii (2 units) from every other.
#[test]
fn a_footprint_field_fills_the_expanded_cylinder_outside_the_original() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestFootprintCylinder");
        grant_china_mines(list, ctx, building).unwrap();

        let state = generate(list, building);
        assert!(state.generated);
        let expected = ((0.1 * std::f32::consts::PI * 30.0 * 30.0).ceil()) as usize;
        assert_eq!(expected, 283);
        assert!(!state.mine_list.is_empty());
        assert!(state.mine_list.len() <= expected);

        let center = [100.0, 100.0, 0.0];
        let positions = mine_positions(list, building);
        for &pt in &positions {
            let radius = radius_from(pt, center);
            assert!(radius > 10.0, "{pt:?} is inside the original footprint");
            assert!(
                radius <= 30.0 + 1e-3,
                "{pt:?} is outside the expanded footprint"
            );
            assert_eq!(pt[2], 0.0);
        }
        for (i, &a) in positions.iter().enumerate() {
            for &b in &positions[i + 1..] {
                let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
                assert!(
                    dx * dx + dy * dy >= 4.0,
                    "{a:?} and {b:?} are closer than two mine radii"
                );
            }
        }
    });
}

/// The smart-border path is unchanged: with no jitter and the interior
/// skipped, a radius-10 cylinder with `DistanceAroundObject` 12 grows once
/// by the mine's radius to 11, places `ceil(2 pi 11 / 2)` = 35 mines on
/// that one ring, and expanding again to 13 ends the loop. No generation
/// FX is needed (the original's is a client effect).
#[test]
fn a_smart_border_keeps_the_existing_ring_path() {
    with_game(|list, ctx| {
        let building = spawn_building(list, ctx, b"TestSmartCylinder");
        grant_china_mines(list, ctx, building).unwrap();

        let state = generate(list, building);
        assert!(state.generated);
        assert_eq!(state.mine_list.len(), 35);
        assert_eq!(
            state.mine_list.len(),
            ((2.0 * std::f32::consts::PI * 11.0) / 2.0).ceil() as usize
        );

        let center = [100.0, 100.0, 0.0];
        let positions = mine_positions(list, building);
        for &pt in &positions {
            assert!((radius_from(pt, center) - 11.0).abs() < 1e-3);
            assert_eq!(pt[2], 0.0);
        }
        assert!((positions[0][0] - 111.0).abs() < 1e-3);
        assert!((positions[0][1] - 100.0).abs() < 1e-3);
    });
}
