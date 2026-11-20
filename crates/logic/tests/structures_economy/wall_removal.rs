// `Pathfinder::removeWallPiece` and the `WALK_ON_TOP_OF_WALL` branch of
// `removeObjectFromPathfindMap`: removing a wall piece takes it off the
// wall list, drops whoever stood on the removed piece, and classifies the
// wall cells from the pieces that remain.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{health, BodyGlobals};
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::game_logic::{place_map_objects, PlacementOptions};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{NewObjectContext, ObjectList, LAYER_GROUND, LAYER_WALL};
use oxide_hour_logic::pathfind::{remove_object_from_pathfind_map, CellType};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::map_object::MapObject;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
AIData
  WallHeight = 40.0
End
PlayerTemplate FactionAmerica
  Side = America
End
Object WallPiece
  KindOf = WALK_ON_TOP_OF_WALL
  Geometry = BOX
  GeometryMajorRadius = 25.0
  GeometryMinorRadius = 25.0
End
Object WallWalker
  KindOf = INFANTRY
  Geometry = CYLINDER
  GeometryMajorRadius = 3.0
  GeometryHeight = 8.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = DestroyDie ModuleTag_Die
    DeathTypes = NONE +SPLATTED
  End
End
Object WallChute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = ParachuteContain ModuleTag_Contain
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6.0
  GeometryHeight = 4.0
End
Object WallSurvivor
  KindOf = INFANTRY
  Geometry = CYLINDER
  GeometryMajorRadius = 3.0
  GeometryHeight = 8.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
";

/// Build a small flat map with the given map objects, through the real INI
/// and map-object placement path, and hand the live list to `f`.
fn with_map<F>(objects: &[(&str, [f32; 3])], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    assert_eq!(data.ai_data.wall_height, 40.0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    dict.set(
        keys.name_to_key(b"playerName"),
        DictValue::AsciiString(Vec::new()),
    );
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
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
        width: 20,
        height: 20,
        data: vec![16; 400],
        boundaries: vec![(19, 19)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.roads = Some(&data.roads);
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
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
    let mut map_objects: Vec<MapObject> = objects
        .iter()
        .map(|&(name, location)| MapObject {
            location,
            name: name.into(),
            angle: 0.0,
            flags: 0,
            properties: Dict::default(),
            runtime_flags: 0,
        })
        .collect();
    let options = PlacementOptions {
        use_trees: false,
        force_fluff_to_prop: true,
    };
    place_map_objects(&mut map_objects, &mut list, &mut ctx, options).unwrap();
    f(&mut list, &mut ctx);
}

/// The index of the listed object of a template nearest `x` on the map.
fn object_at(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8], x: f32) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    list.registered
        .iter()
        .copied()
        .filter(|&o| list.objects[o].template == template)
        .min_by(|&a, &b| {
            (list.objects[a].position[0] - x)
                .abs()
                .total_cmp(&(list.objects[b].position[0] - x).abs())
        })
        .unwrap()
}

fn cell_kind(list: &ObjectList, x: i32, y: i32) -> CellType {
    let layer = &list.pathfinder.layers[LAYER_WALL as usize];
    let at = (x - layer.origin[0]) * layer.size[1] + (y - layer.origin[1]);
    layer.cells[at as usize].kind
}

fn health_of(list: &ObjectList, object: usize) -> f32 {
    health(&list.objects[object])
}

fn damage_name(index: usize) -> &'static str {
    DAMAGE_TYPE_NAMES[index]
}

#[test]
fn removing_a_wall_piece_clears_only_its_cells() {
    with_map(
        &[
            ("WallPiece", [50.0, 50.0, 0.0]),
            ("WallPiece", [100.0, 50.0, 0.0]),
            ("WallWalker", [50.0, 50.0, 40.0]),
            ("WallWalker", [100.0, 50.0, 40.0]),
        ],
        |list, ctx| {
            let first = object_at(list, ctx, b"WallPiece", 50.0);
            let second = object_at(list, ctx, b"WallPiece", 100.0);
            let (first_id, second_id) = (list.objects[first].id, list.objects[second].id);
            assert_eq!(list.pathfinder.wall_pieces, [first_id, second_id]);
            assert_eq!(list.objects[first].layer, LAYER_GROUND);
            assert_eq!(list.objects[second].layer, LAYER_GROUND);
            let walker = object_at(list, ctx, b"WallWalker", 50.0);
            let other_walker = object_at(list, ctx, b"WallWalker", 100.0);
            assert_eq!(list.objects[walker].layer, LAYER_WALL);
            assert_eq!(list.objects[other_walker].layer, LAYER_WALL);

            // The first piece's four-by-four block is clear but for its
            // pinched rim; the second piece's inner cells are away from
            // the edge the pieces share.
            for x in 4..=5 {
                for y in 4..=5 {
                    assert_eq!(
                        cell_kind(list, x, y),
                        CellType::Clear,
                        "before removal at {x}, {y}"
                    );
                }
            }
            assert_eq!(cell_kind(list, 3, 3), CellType::Cliff);
            for x in 9..=10 {
                for y in 4..=5 {
                    assert_eq!(
                        cell_kind(list, x, y),
                        CellType::Clear,
                        "before removal at {x}, {y}"
                    );
                }
            }
            assert!(list.pathfinder.is_point_on_wall(50.0, 50.0));
            assert!(list.pathfinder.is_point_on_wall(100.0, 50.0));

            // Removing the first piece through the removal dispatch leaves
            // the second in the wall list and only the first's cells
            // unclear.
            remove_object_from_pathfind_map(list, ctx, first).unwrap();
            assert_eq!(list.pathfinder.wall_pieces, [second_id]);
            assert!(!list.pathfinder.is_point_on_wall(50.0, 50.0));
            assert!(list.pathfinder.is_point_on_wall(100.0, 50.0));
            for x in 3..=6 {
                for y in 3..=6 {
                    assert_ne!(
                        cell_kind(list, x, y),
                        CellType::Clear,
                        "after removal at {x}, {y}"
                    );
                }
            }
            for x in 9..=10 {
                for y in 4..=5 {
                    assert_eq!(
                        cell_kind(list, x, y),
                        CellType::Clear,
                        "after removal at {x}, {y}"
                    );
                }
            }
        },
    );
}

#[test]
fn unit_on_the_removed_cell_dies_by_falling() {
    with_map(
        &[
            ("WallPiece", [50.0, 50.0, 0.0]),
            ("WallPiece", [100.0, 50.0, 0.0]),
            ("WallWalker", [50.0, 50.0, 40.0]),
            ("WallWalker", [100.0, 50.0, 40.0]),
        ],
        |list, ctx| {
            let first = object_at(list, ctx, b"WallPiece", 50.0);
            let walker = object_at(list, ctx, b"WallWalker", 50.0);
            let other_walker = object_at(list, ctx, b"WallWalker", 100.0);
            assert_eq!(list.objects[walker].layer, LAYER_WALL);

            remove_object_from_pathfind_map(list, ctx, first).unwrap();

            // The unit over the removed piece took HUGE_DAMAGE_AMOUNT of
            // DAMAGE_FALLING with DEATH_SPLATTED, sourced to itself, so its
            // SPLATTED-only DestroyDie queued it for destruction.
            assert_eq!(health_of(list, walker), 0.0);
            assert!(list.objects[walker].effectively_dead);
            assert_eq!(
                damage_name(
                    list.objects[walker]
                        .body
                        .map(|b| match &list.objects[walker].modules[b].state {
                            ModuleState::ActiveBody(body) => body.last_damage_type,
                            _ => unreachable!("an active body"),
                        })
                        .unwrap()
                ),
                "FALLING"
            );
            assert!(
                list.objects_to_destroy.contains(&walker),
                "DEATH_SPLATTED reached the die module"
            );

            // The one on the remaining piece is untouched.
            assert_eq!(health_of(list, other_walker), 100.0);
            assert!(!list.objects[other_walker].effectively_dead);
            assert!(!list.objects_to_destroy.contains(&other_walker));
        },
    );
}

#[test]
fn removing_a_wall_piece_is_not_an_error() {
    with_map(&[("WallPiece", [50.0, 50.0, 0.0])], |list, ctx| {
        let only = object_at(list, ctx, b"WallPiece", 50.0);
        let id = list.objects[only].id;
        assert_eq!(list.pathfinder.wall_pieces, [id]);
        assert!(list.pathfinder.is_point_on_wall(50.0, 50.0));

        // The last piece in the list goes without an error; its layer's
        // cells remain, all impassable now.
        remove_object_from_pathfind_map(list, ctx, only).unwrap();
        assert!(list.pathfinder.wall_pieces.is_empty());
        assert!(!list.pathfinder.is_point_on_wall(50.0, 50.0));
        let layer = &list.pathfinder.layers[LAYER_WALL as usize];
        assert!(layer.size[0] > 0);
        assert!(layer.cells.iter().all(|c| c.kind != CellType::Clear));
    });
}

#[test]
fn destroying_a_wall_piece_through_destroy_object_drops_its_walker() {
    // The real path: `GameLogic::destroyObject` takes the piece off the
    // wall list at once, and the object leaving the list at the end of the
    // frame runs the falling damage and reclassifies the cells.
    with_map(
        &[
            ("WallPiece", [50.0, 50.0, 0.0]),
            ("WallWalker", [50.0, 50.0, 40.0]),
            ("WallSurvivor", [50.0, 50.0, 40.0]),
        ],
        |list, ctx| {
            let piece = object_at(list, ctx, b"WallPiece", 50.0);
            let walker = object_at(list, ctx, b"WallWalker", 50.0);
            let survivor = object_at(list, ctx, b"WallSurvivor", 50.0);
            let piece_id = list.objects[piece].id;
            let walker_id = list.objects[walker].id;
            let survivor_id = list.objects[survivor].id;
            assert_eq!(list.pathfinder.wall_pieces, [piece_id]);
            assert_eq!(list.objects[walker].layer, LAYER_WALL);
            assert_eq!(list.objects[survivor].layer, LAYER_WALL);

            // No longer the `Unsupported` error; EA removes the piece from
            // the wall list here, before the object leaves the list.
            destroy_object(list, ctx, piece).unwrap();
            assert!(list.pathfinder.wall_pieces.is_empty());
            assert_eq!(list.objects_to_destroy, [piece]);
            assert_eq!(health_of(list, walker), 100.0);

            process_destroy_list(list, ctx).unwrap();

            // The piece itself is gone and its layer's cells stay, all
            // impassable with no pieces left.
            assert!(!list.is_live(piece));
            // Its empty slot holds no module buffer: a long game deletes
            // hundreds of thousands of objects.
            assert_eq!(list.objects[walker].modules.capacity(), 0);
            let layer = &list.pathfinder.layers[LAYER_WALL as usize];
            assert!(layer.size[0] > 0);
            assert!(layer.cells.iter().all(|c| c.kind != CellType::Clear));

            // SPLATTED-only DestroyDie: only DEATH_SPLATTED on top of the
            // lethal DAMAGE_FALLING takes the walker down.
            assert!(!list.is_live(walker));
            assert!(list.find(walker_id).is_none());

            // The unit with no die module still took HUGE_DAMAGE_AMOUNT of
            // DAMAGE_FALLING sourced to itself, so it is left at no health
            // with the falling hit recorded.
            assert!(list.is_live(survivor));
            assert_eq!(health_of(list, survivor), 0.0);
            assert!(list.objects[survivor].effectively_dead);
            let body = list.objects[survivor].body.unwrap();
            let ModuleState::ActiveBody(state) = &list.objects[survivor].modules[body].state else {
                unreachable!("an active body");
            };
            assert_eq!(damage_name(state.last_damage_type), "FALLING");
            assert_eq!(state.last_damage_source, survivor_id);
        },
    );
}

/// `ParachuteContain::positionRider` keeps its rider above
/// `getHeightAboveTerrain`, the height of the rider's own layer: a rider
/// on the wall layer under a chute below the wall's top is lifted onto the
/// wall, not just above the ground (MD_USA04_CINE's paradrop ranger over a
/// bridge at 1162).
#[test]
fn a_chute_keeps_its_rider_above_the_riders_own_layer() {
    with_map(
        &[
            ("WallPiece", [50.0, 50.0, 0.0]),
            ("WallWalker", [50.0, 50.0, 40.0]),
            ("WallChute", [50.0, 50.0, 30.0]),
        ],
        |list, ctx| {
            let walker = object_at(list, ctx, b"WallWalker", 50.0);
            let chute = object_at(list, ctx, b"WallChute", 50.0);
            assert_eq!(list.objects[walker].layer, LAYER_WALL);
            let module = list.objects[chute]
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
                .expect("a parachute module");
            oxide_hour_logic::parachute::add_to_contain(list, ctx, chute, module, walker).unwrap();
            assert_eq!(list.objects[walker].position, [50.0, 50.0, 40.0]);
        },
    );
}
