// `GenerateMinefieldBehavior::placeMineAt` on a partition that has already
// updated: the highest layer of the candidate point, the underwater and
// cliff skips, the random orientation, and the structure query with the
// mine's footprint shrunk by `SkipIfThisMuchUnderStructure`.
//
// The Upgrade_ChinaEMPMines replacement in `frame.rs` is a separate,
// unresolved stop and is not reached here.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::{GenerateMinefield, MinefieldGlobals};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::update_obj_values_from_map_properties;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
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
  GeometryMajorRadius = 10.0
  GeometryHeight = 1.0
End
Object TestLayer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    MineName = TestMine
    SmartBorder = Yes
    AlwaysCircular = Yes
    Upgradable = Yes
    SkipIfThisMuchUnderStructure = 50%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object TestStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
; A wall without stock walls' STRUCTURE kind: a stock wall piece is a
; STRUCTURE standing where the candidate is, and placeMineAt's own structure
; rule would skip the mine before the candidate's wall layer could matter.
Object TestWall
  KindOf = WALK_ON_TOP_OF_WALL IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 50.0
  GeometryMinorRadius = 50.0
  GeometryHeight = 20.0
End
";

#[derive(Clone, Copy, PartialEq)]
enum Ground {
    Flat,
    Underwater,
    Cliff,
}

/// A flat 41 by 41 map, all cliffs or one large water area as the test
/// needs, with the partition's cells already made.
fn with_game<F>(ground: Ground, wall_height: f32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.ai_data.wall_height = wall_height;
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

    let flip_state_width = (41 + 7) / 8;
    let mut height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    if ground == Ground::Cliff {
        height_map.flip_state_width = flip_state_width;
        height_map.cell_cliff_state = vec![0xff; 41 * flip_state_width as usize];
    }
    let mut triggers = Vec::new();
    if ground == Ground::Underwater {
        triggers.push(PolygonTrigger {
            is_water_area: true,
            points: vec![[50, 50, 50], [150, 50, 50], [150, 150, 50], [50, 150, 50]],
            ..PolygonTrigger::default()
        });
    }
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

/// The mine layer at [100, 100, 0] on the human team.
fn spawn_layer(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> usize {
    let template = template(ctx, b"TestLayer");
    let team = ctx.players.players[1].default_team.unwrap();
    let layer = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, layer, [100.0, 100.0, 0.0]).unwrap();
    layer
}

/// The real map-property grant of Upgrade_ChinaMines, which runs the
/// minefield's upgrade implementation.
fn grant_china_mines(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    layer: usize,
) -> std::io::Result<()> {
    let mut properties = Dict::default();
    let key = ctx.name_keys.name_to_key(b"objectGrantUpgrade0");
    properties.set(key, DictValue::AsciiString(b"Upgrade_ChinaMines".to_vec()));
    update_obj_values_from_map_properties(list, layer, &properties, ctx)
}

fn generate(list: &ObjectList, layer: usize) -> &GenerateMinefield {
    list.objects[layer]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(g) => Some(&**g),
            _ => None,
        })
        .expect("a GenerateMinefieldBehavior")
}

/// `bounding_circle_radius` (the mine is a cylinder of radius 10) plus the
/// building's 10: one ring of `ceil(2 pi 20 / 20) = 7` mines, and the next
/// footprint is past the standard 40.
#[test]
fn an_upgraded_minefield_rings_after_the_partition_updates() {
    with_game(Ground::Flat, 0.0, |list, ctx| {
        let layer = spawn_layer(list, ctx);
        let layer_id = list.objects[layer].id;
        let team = list.objects[layer].team;
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        assert!(list.partition.updated_since_last_reset);

        let mut expected = ctx.random.clone();
        grant_china_mines(list, ctx, layer).unwrap();

        let state = generate(list, layer);
        assert_eq!(state.mine_list.len(), 7);
        let mines: Vec<_> = state
            .mine_list
            .iter()
            .map(|&id| list.find(id).expect("a generated mine"))
            .collect();
        let pi = std::f32::consts::PI;
        for &mine in &mines {
            let orient = expected.real_f32(-pi, pi);
            let made = &list.objects[mine];
            // `setPosition` re-aligns a slope sticker and `setTransformMatrix`
            // takes the angle back from the matrix (`Get_Z_Rotation`), which
            // can differ from the drawn angle in the last place.
            let r = made.rotation.expect("an aligned rotation");
            assert_eq!(
                made.orientation,
                iron_dunes_core::fast_math::x87_atan2(r[1][0], r[0][0])
            );
            assert!((made.orientation - orient).abs() < 1e-6);
            assert_eq!(made.layer, LAYER_GROUND);
            assert_eq!(made.team, team);
            assert_eq!(made.producer, layer_id);
            assert_eq!(made.template, template(ctx, b"TestMine"));
        }
        // One orientation per placed mine, and no other logic draw.
        assert_eq!(*ctx.random, expected);
        // Every mine object made is in the list.
        assert_eq!(list.objects.len(), 1 + 7);
        assert_eq!(
            generate(list, layer).mine_list,
            list.objects
                .iter()
                .skip(1)
                .map(|o| o.id)
                .collect::<Vec<_>>()
        );
    });
}

/// The shrunk mine footprint is a radius of 5. A structure 8 units from a
/// ring point is inside the partition search of the full footprint (radius
/// 10) and would collide with it, but the shrunk footprint (radius 5,
/// searched to 5.5) neither reaches it nor collides, so the mine is placed.
/// At 5.5 units the shrunk footprint does collide, so that mine is skipped.
#[test]
fn a_structure_within_the_shrunk_mine_footprint_skips_that_candidate() {
    for (at, expected) in [([125.5, 100.0, 0.0], 6), ([128.0, 100.0, 0.0], 7)] {
        with_game(Ground::Flat, 0.0, |list, ctx| {
            let layer = spawn_layer(list, ctx);
            let structure =
                new_object(list, ctx, template(ctx, b"TestStructure"), None, 0).unwrap();
            set_position(list, ctx, structure, at).unwrap();
            pathfind::new_map(list, ctx);
            partition::update(list, ctx).unwrap();

            grant_china_mines(list, ctx, layer).unwrap();

            assert_eq!(generate(list, layer).mine_list.len(), expected);
            // The skipped candidate is the one at angle zero, [120, 100].
            let near_first = generate(list, layer).mine_list.iter().any(|&id| {
                let mine = &list.objects[list.find(id).unwrap()];
                let (dx, dy) = (mine.position[0] - 120.0, mine.position[1] - 100.0);
                dx * dx + dy * dy < 1.0
            });
            assert_eq!(near_first, expected == 7);
        });
    }
}

/// `getHighestLayerForDestination` at the candidate point decides the
/// underwater and cliff guards, but the original never changes the new
/// mine's layer: a mine starts on `LAYER_GROUND` and `Thing::setPosition`
/// aligns one that sticks to the terrain down to the ground. A bridge over
/// underwater candidates therefore keeps the underwater skip away and the
/// mines stay at ground height.
#[test]
fn a_bridge_over_water_keeps_the_underwater_skip_away() {
    with_game(Ground::Underwater, 0.0, |list, ctx| {
        let layer = spawn_layer(list, ctx);
        list.bridges.push(Bridge::new(
            b"Deck".to_vec(),
            BridgeInfo {
                from: [60.0, 100.0, 5.0],
                to: [140.0, 100.0, 5.0],
                bridge_width: 100.0,
                from_left: [60.0, 150.0, 5.0],
                from_right: [60.0, 50.0, 5.0],
                to_left: [140.0, 150.0, 5.0],
                to_right: [140.0, 50.0, 5.0],
            },
        ));
        let deck = list.pathfinder.add_bridge(0);
        assert_ne!(deck, LAYER_GROUND);
        list.bridges[0].layer = deck;
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();

        grant_china_mines(list, ctx, layer).unwrap();

        let state = generate(list, layer);
        assert_eq!(state.mine_list.len(), 7);
        for &id in &state.mine_list {
            let mine = &list.objects[list.find(id).unwrap()];
            assert_eq!(mine.layer, LAYER_GROUND);
            assert_eq!(mine.position[2], 0.0);
        }
    });
}

/// A wall over the candidate point, which `getHighestLayerForDestination`
/// calls the wall layer, is not rejected and does not move the mine onto
/// it.
#[test]
fn a_wall_over_a_candidate_does_not_reject_the_mine() {
    with_game(Ground::Flat, 40.0, |list, ctx| {
        let layer = spawn_layer(list, ctx);
        let wall = new_object(list, ctx, template(ctx, b"TestWall"), None, 0).unwrap();
        set_position(list, ctx, wall, [100.0, 100.0, 0.0]).unwrap();
        let wall_id = list.objects[wall].id;
        list.pathfinder.add_wall_piece(wall_id);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();

        grant_china_mines(list, ctx, layer).unwrap();

        let state = generate(list, layer);
        assert_eq!(state.mine_list.len(), 7);
        for &id in &state.mine_list {
            assert_eq!(list.objects[list.find(id).unwrap()].layer, LAYER_GROUND);
        }
    });
}

/// An underwater or cliff candidate places no mine and aborts nothing. The
/// layer is checked first, so the orientation is never drawn for either.
#[test]
fn underwater_and_cliff_candidates_place_nothing() {
    for ground in [Ground::Underwater, Ground::Cliff] {
        with_game(ground, 0.0, |list, ctx| {
            let layer = spawn_layer(list, ctx);
            pathfind::new_map(list, ctx);
            partition::update(list, ctx).unwrap();

            let expected = ctx.random.clone();
            grant_china_mines(list, ctx, layer).unwrap();

            assert!(generate(list, layer).mine_list.is_empty());
            assert_eq!(list.objects.len(), 1);
            assert_eq!(*ctx.random, expected);
        });
    }
}

/// `TerrainLogic::alignOnTerrain` for an object that sticks to the slope,
/// set above a wall nearer the walls' height than the ground: the wall layer
/// gives the walls' height (`W3DTerrainLogic::getLayerHeight` returns it once
/// the height map has filled in the normal), raised by 2.5 as any layer but
/// the ground is. ShockWave's bunker buster effect object is created this way
/// where its missile bursts above a wall (sw21craft f3 at 10578).
#[test]
fn a_slope_sticking_object_over_a_wall_stands_on_the_wall() {
    with_game(Ground::Flat, 40.0, |list, ctx| {
        let wall = new_object(list, ctx, template(ctx, b"TestWall"), None, 0).unwrap();
        set_position(list, ctx, wall, [100.0, 100.0, 0.0]).unwrap();
        let wall_id = list.objects[wall].id;
        list.pathfinder.add_wall_piece(wall_id);
        pathfind::new_map(list, ctx);

        let mine = new_object(list, ctx, template(ctx, b"TestMine"), None, 0).unwrap();
        set_position(list, ctx, mine, [100.0, 100.0, 45.0]).unwrap();
        assert_eq!(list.objects[mine].position[2], 42.5);
        // Nearer the ground, it stays on the ground.
        set_position(list, ctx, mine, [100.0, 100.0, 5.0]).unwrap();
        assert_eq!(list.objects[mine].position[2], 0.0);
    });
}
