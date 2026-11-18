// `GenericObjectCreationNugget`'s `LIKE_EXISTING` branch for a structure,
// as the GLA sneak attack tunnel starts: flatten the terrain under the made
// object, stand it on the flattened ground, then stamp its footprint into
// the pathfinder before the other dispositions. See
// `reference/ea-ObjectCreationList.cpp:1047-1083`,
// `reference/ea-TerrainLogic.cpp:2644-2770` and
// `reference/ea-AIPathfind.h:913-916`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::is_significantly_above_terrain;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use iron_dunes_logic::pathfind::{
    self, remove_object_from_pathfind_map, CellType, PATHFIND_CELL_SIZE_F,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

// The start object's stock geometry: a 25-unit cylinder marked not small.
const OBJECTS: &str = "\
PlayerTemplate FactionGLA
  Side = GLA
  PlayableSide = Yes
End
ObjectCreationList OCL_CreateSneakAttackTunnelStart
  CreateObject
    ObjectNames = GLASneakAttackTunnelNetworkStart
    Disposition = LIKE_EXISTING
  End
End
Object GLASneakAttackTunnelNetworkStart
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 25.0
  GeometryHeight = 20.0
  GeometryIsSmall = No
End
Object SneakAttackOCLSite
  KindOf = STRUCTURE IMMOBILE
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_CreateSneakAttackTunnelStart
    MinDelay = 1
    MaxDelay = 1
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  GeometryIsSmall = Yes
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, &Terrain<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    // A high column through the middle of the created footprint: its
    // average is lower than the ground at the object's origin, so
    // `flattenTerrain` must lower it.
    let mut heights = vec![0u8; 61 * 61];
    for y in 0..61 {
        heights[y * 61 + 30] = 40;
    }
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: heights,
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionGLA".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    let own = players.players[1].default_team.expect("a team");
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
    f(&mut list, &mut ctx, &terrain, own);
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

fn obstacle_cells(list: &ObjectList) -> Vec<(i32, i32)> {
    let mut cells: Vec<_> = (0..=list.pathfinder.extent_hi[0])
        .flat_map(|x| (0..=list.pathfinder.extent_hi[1]).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            list.pathfinder
                .cell(x, y)
                .is_some_and(|c| c.kind == CellType::Obstacle)
        })
        .collect();
    cells.sort_unstable();
    cells
}

#[test]
fn a_sneak_attack_tunnel_start_flattens_the_ground_and_marks_its_footprint() {
    with_game(|list, ctx, terrain, own| {
        let source = spawn(list, ctx, b"SneakAttackOCLSite", own, [300.0, 200.0, 0.0]);
        // The source's own transform, not an OCL offset, is what the made
        // structure inherits through `LIKE_EXISTING`.
        let angle = 0.75;
        set_orientation(list, ctx, source, angle).unwrap();
        let source_id = list.objects[source].id;
        let source_team = list.objects[source].team;

        // `new_object` alone leaves the map clear; the OCL's structure
        // branch is what registers a footprint.
        assert_eq!(obstacle_cells(list), []);
        assert_eq!(terrain.ground_height(300.0, 200.0), 25.0);
        assert!(terrain.lowered.borrow().is_empty());

        let mut made = None;
        for _ in 0..10 {
            update_objects(list, ctx).expect("the sneak attack OCL is ported");
            if let Some(object) = list
                .objects
                .iter()
                .position(|o| o.producer == source_id && o.id != source_id)
            {
                made = Some(object);
                break;
            }
        }
        let made = made.expect("the OCL made the tunnel start");

        // Team, producer and the created transform before the ground
        // adjustment survive.
        assert_eq!(list.objects[made].team, source_team);
        assert_eq!(list.objects[made].producer, source_id);
        assert!((list.objects[made].orientation - angle).abs() < 1e-6);
        assert_eq!(
            list.objects[made].position,
            [300.0, 200.0, 6.25],
            "the created X/Y and orientation stay; Z is the flattened ground"
        );

        // The high column inside the 25-unit circle averages to 5.952381
        // world units, so `floor(0.5 + 5.952381 / 0.625)` is raw height
        // 10. Every lowered cell is the column under the footprint and its
        // one-cell border. The source sees 6.25 as the ground; one cell
        // beyond the border is untouched.
        let lowered = terrain.lowered.borrow();
        let expected: Vec<_> = (17..=23).map(|y| ((30, y), 10u8)).collect();
        assert_eq!(
            lowered.iter().map(|(&at, &h)| (at, h)).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(terrain.ground_height(300.0, 200.0), 6.25);
        assert_eq!(terrain.ground_height(300.0, 230.0), 6.25);
        assert_eq!(terrain.ground_height(300.0, 240.0), 25.0);
        drop(lowered);

        // `Pathfinder::internal_classifyObjectFootprint` for the stock
        // 25-unit cylinder, sampled in half cells and bounded to the
        // extent. Exactly these 24 cells become obstacles of the made
        // object, without any footprint from the source.
        let expected = [
            (27, 19),
            (27, 20),
            (28, 18),
            (28, 19),
            (28, 20),
            (28, 21),
            (29, 17),
            (29, 18),
            (29, 19),
            (29, 20),
            (29, 21),
            (29, 22),
            (30, 17),
            (30, 18),
            (30, 19),
            (30, 20),
            (30, 21),
            (30, 22),
            (31, 18),
            (31, 19),
            (31, 20),
            (31, 21),
            (32, 19),
            (32, 20),
        ];
        assert_eq!(obstacle_cells(list), expected);
        assert_eq!(list.pathfinder.infos_in_use, expected.len());
        let id = list.objects[made].id;
        for &(x, y) in &expected {
            let info = list
                .pathfinder
                .cell(x, y)
                .and_then(|c| c.info)
                .expect("an obstacle info");
            assert_eq!(info.obstacle, id);
        }

        remove_object_from_pathfind_map(list, ctx, made).unwrap();
        assert_eq!(obstacle_cells(list), []);
        assert_eq!(list.pathfinder.infos_in_use, 0);

        // The footprint's cell size and the fixture's ground values are
        // the source's, not scaled test constants.
        assert_eq!(PATHFIND_CELL_SIZE_F, 10.0);
        assert_eq!(list.objects[made].geometry.major_radius, 25.0);
        assert!(!list.objects[made].geometry.is_small);
    });
}

// `classifyObjectFootprint` reads `getHeightAboveTerrain`, which caches the
// height until the object moves (note 284). A structure stamped into the
// map on its flattened ground keeps that height of 0 when a later
// `flattenTerrain` lowers the ground under it, so it is never significantly
// above the terrain, and `findAttackPath` still checks the view to it
// (`reference/community-AIPathfind.cpp:526`, `:7036`).
#[test]
fn a_structure_keeps_the_height_its_footprint_cached_when_the_ground_drops() {
    with_game(|list, ctx, terrain, own| {
        let source = spawn(list, ctx, b"SneakAttackOCLSite", own, [300.0, 200.0, 0.0]);
        let source_id = list.objects[source].id;
        let mut made = None;
        for _ in 0..10 {
            update_objects(list, ctx).expect("the sneak attack OCL is ported");
            if let Some(object) = list
                .objects
                .iter()
                .position(|o| o.producer == source_id && o.id != source_id)
            {
                made = Some(object);
                break;
            }
        }
        let made = made.expect("the OCL made the tunnel start");
        assert_eq!(list.objects[made].position, [300.0, 200.0, 6.25]);

        // A neighbour's flatten lowers the column under it to the floor.
        for y in 17..=23 {
            terrain.lowered.borrow_mut().insert((30, y), 0);
        }
        assert_eq!(terrain.ground_height(300.0, 200.0), 0.0);
        // The stock GameData.ini gravity: significant is above 0.64.
        ctx.minefield.gravity = -0.071_111_12;
        assert!(
            !is_significantly_above_terrain(list, ctx, made),
            "the height cached when the footprint was stamped is still 0"
        );
    });
}
