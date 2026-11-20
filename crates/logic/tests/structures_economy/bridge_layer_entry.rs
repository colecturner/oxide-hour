// `PathfindLayer::classifyCells`/`classifyLayerMapCell` on the stock Winding
// River bridges (`reference/ea-AIPathfind.cpp:3499-3530`, `:3671-3760`): each
// bridge's ground-connected entry cells must let a ground path cross, in both
// directions, including from the skirmish AI's start to the human side.
//
// The second test makes one bridge the only crossing between two ground
// zones, takes its layer to rubble through the bridge object's real
// `BridgeBehavior`/`ActiveBody` lifecycle, and repairs it: the destroyed
// layer disconnects the ground cells, and the repair reconnects them.
use oxide_hour_core::random::Random;
use oxide_hour_data::roads::{TerrainRoadType, TerrainRoads};
use oxide_hour_data::GameData;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::{find_archives, FileSystem};
use oxide_hour_logic::art::{time_and_weather, ArtLibrary};
use oxide_hour_logic::body::{
    attempt_damage, attempt_healing, BodyGlobals, DamageInfo, BODY_RUBBLE,
};
use oxide_hour_logic::game_logic::{place_map_objects, PlacementOptions};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::pathfind::path::Path as SearchPath;
use oxide_hour_logic::pathfind::search::find_ground_path;
use oxide_hour_logic::pathfind::zone::ZONE_UPDATE_FREQUENCY;
use oxide_hour_logic::pathfind::{
    self, valid_surfaces_for_cell_type, CellFlags, CellInfo, CellType, PATHFIND_CELL_SIZE_F,
};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::sides::SidesList;
use oxide_hour_map::terrain_logic::TerrainLogic;
use std::io;
use std::path::Path;

/// `PATH_DIAMETER_IN_CELLS`, the diameter `AIGroup` gives a shared ground
/// path (`crates/logic/src/ai/group.rs`).
const PATH_DIAMETER_IN_CELLS: i32 = 6;

/// The ground point in the middle of a pathfinder cell.
fn cell_point(terrain: &Terrain<'_>, cell: [i32; 2]) -> [f32; 3] {
    let x = (cell[0] as f32 + 0.5) * PATHFIND_CELL_SIZE_F;
    let y = (cell[1] as f32 + 0.5) * PATHFIND_CELL_SIZE_F;
    [x, y, terrain.ground_height(x, y)]
}

/// The layers a path's nodes stand on, first to last.
fn path_layers(path: &SearchPath) -> Vec<u8> {
    let mut layers = Vec::new();
    let mut at = path.first();
    while let Some(node) = at {
        if !layers.contains(&path.nodes[node].layer) {
            layers.push(path.nodes[node].layer);
        }
        at = path.nodes[node].next;
    }
    layers
}

/// The kind of the cell a path node stands on, on its own layer.
fn node_cell_kind(
    list: &ObjectList,
    node: &oxide_hour_logic::pathfind::path::PathNode,
) -> CellType {
    let x = (node.position[0] / PATHFIND_CELL_SIZE_F).floor() as i32;
    let y = (node.position[1] / PATHFIND_CELL_SIZE_F).floor() as i32;
    if node.layer == LAYER_GROUND {
        return list
            .pathfinder
            .cell(x, y)
            .map_or(CellType::Impassable, |cell| cell.kind);
    }
    let layer = &list.pathfinder.layers[node.layer as usize];
    let (i, j) = (x - layer.origin[0], y - layer.origin[1]);
    if i < 0 || i >= layer.size[0] || j < 0 || j >= layer.size[1] {
        return CellType::Impassable;
    }
    layer.cells[(i * layer.size[1] + j) as usize].kind
}

/// Every node of a path is passable for each unit's locomotor surfaces, as
/// the dozer and Humvee groups' own surface sets would require.
fn assert_path_supports(
    list: &ObjectList,
    path: &SearchPath,
    surfaces: &[(u32, &str)],
    label: &str,
) {
    let mut at = path.first();
    while let Some(node) = at {
        let path_node = &path.nodes[node];
        let kind = node_cell_kind(list, path_node);
        for &(bits, name) in surfaces {
            assert_ne!(
                valid_surfaces_for_cell_type(kind) & bits,
                0,
                "{name} cannot stand on {kind:?} at {:?} on {label}",
                path_node.position
            );
        }
        at = path_node.next;
    }
}

/// The archive entry of the stock Winding River map.
fn find_map(game: &Path, base: Option<&Path>) -> io::Result<(String, Vec<u8>)> {
    let wanted = "winding river";
    let mut paths = find_archives(game)?;
    if let Some(base) = base {
        paths.extend(find_archives(base)?);
    }
    paths.sort();
    paths.dedup();
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map")
                || !name.to_ascii_lowercase().contains(wanted)
            {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let Ok(bytes) = read_chunk_file(stored) else {
                continue;
            };
            return Ok((name, bytes));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("no stock map matching {wanted:?}"),
    ))
}

/// The engine's startup INIs, exactly as `placement.rs` loads them.
fn load_game(fs: &mut FileSystem) -> io::Result<GameData> {
    let mut data = GameData::default();
    for name in engine_ini_crc(fs)?.files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        let mut bytes = Vec::new();
        fs.copy(&name, &mut bytes)?;
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(&name)));
    }
    for name in [
        &b"Data\\INI\\Default\\CommandButton.ini"[..],
        b"Data\\INI\\CommandButton.ini",
        b"Data\\INI\\CommandSet.ini",
    ] {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_some() {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(name)));
        }
    }
    Ok(data)
}

#[test]
fn a_ground_path_crosses_every_winding_river_bridge() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let base = base.as_deref().map(Path::new);
    let mut fs = FileSystem::open(Path::new(&game), base)?;
    let mut data = load_game(&mut fs)?;

    let (archive_name, bytes) = find_map(Path::new(&game), base)?;
    let map_name = archive_name.replace("\\\\", "\\");
    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&bytes)
        .unwrap_or_else(|e| panic!("{map_name}: {e}"));
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;

    // The map's own sides are enough for placement; the path query only
    // needs the stock map's player starts and bridges.
    let mut players = PlayerList::new(&mut map.name_keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        players.new_game(&mut teams, &mut map.sides, &mut ctx)?;
    }

    let height_map = WorldHeightMap::load(&bytes, 1)?;
    let mut weather = data.global_data.weather;
    if let Some(w) = map.world_info.as_ref().and_then(|w| w.weather) {
        weather = w as usize;
    }
    let mut time_of_day = data.global_data.time_of_day;
    if let Some(lighting) = &height_map.lighting {
        time_of_day = lighting.time_of_day as usize;
    }
    logic.new_map(&height_map);
    let art = std::cell::RefCell::new(ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    }));
    art.borrow_mut().standard_public_bones = data.global_data.standard_public_bones.clone();
    art.borrow_mut().time_and_weather = time_and_weather(
        time_of_day,
        weather,
        data.global_data.force_models_to_follow_time_of_day,
        data.global_data.force_models_to_follow_weather,
    );
    let mut terrain = Terrain::new(
        &height_map,
        &map.polygon_triggers.triggers,
        logic.water_grid_enabled,
    );
    terrain.enable_water_grid(&data.global_data, map_name.as_bytes());
    terrain.load_bridges(&map.objects, &data.roads, &mut art.borrow_mut())?;
    terrain.terrain_types = Some(&data.terrain);
    terrain.waypoints = &logic.waypoints;

    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(0);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut map.name_keys,
        random: &mut random,
        enable_repulsors: data.ai_data.enable_repulsors,
        frame: 0,
        base_regen_health_percent_per_second: data.global_data.base_regen_health_percent_per_second,
        force_idle_frames: data.ai_data.force_idle_frames_count,
        base_value_per_supply_box: data.global_data.base_value_per_supply_box,
        max_tunnel_capacity: data.global_data.max_tunnel_capacity,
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
        art: Some(&art),
    };
    let options = PlacementOptions {
        use_trees: data.global_data.use_trees,
        force_fluff_to_prop: false,
    };
    place_map_objects(&mut map.objects, &mut list, &mut ctx, options)?;
    assert_eq!(
        list.bridges.len(),
        4,
        "Winding River must load its four bridges"
    );

    let waypoint = |name: &[u8]| {
        logic
            .waypoint_by_name(name)
            .map(|i| logic.waypoints[i].location)
            .unwrap_or_else(|| panic!("no {}", String::from_utf8_lossy(name)))
    };
    // The skirmish gate's occupied slots: player0 is the human at
    // `Player_1_Start`, the computer at `Player_2_Start`.
    let human_start = waypoint(b"Player_1_Start");
    let ai_start = waypoint(b"Player_2_Start");

    // The AI's ground groups use the dozer and Humvee locomotor sets; both
    // must include the ground surface the path query searches, and every
    // path node they cross must accept those surfaces.
    let ground_surface = 1
        << oxide_hour_data::locomotor::SURFACE_TYPE_NAMES
            .iter()
            .position(|&name| name == "GROUND")
            .expect("the ground surface type");
    let mut unit_surfaces = Vec::new();
    for (name, label) in [
        (&b"AmericaVehicleDozer"[..], "AmericaVehicleDozer"),
        (&b"AmericaVehicleHumvee"[..], "AmericaVehicleHumvee"),
    ] {
        let template = ctx
            .things
            .find_index(name)
            .unwrap_or_else(|| panic!("no {label}"));
        let object = new_object(&mut list, &mut ctx, template, None, 0)?;
        let surfaces = list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai.locomotor_set.valid_surfaces),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} has no AI locomotor set"));
        assert_ne!(
            surfaces & ground_surface,
            0,
            "{label} cannot move on the ground"
        );
        unit_surfaces.push((surfaces, label));
    }

    let bridges: Vec<(u8, [i32; 2], [i32; 2])> = list
        .bridges
        .iter()
        .map(|bridge| {
            let layer = &list.pathfinder.layers[bridge.layer as usize];
            (bridge.layer, layer.start_cell, layer.end_cell)
        })
        .collect();
    for (bridge_layer, start_cell, end_cell) in bridges {
        let from_point = cell_point(&terrain, start_cell);
        let to_point = cell_point(&terrain, end_cell);
        // Both ends' entry cells connect the layer and the ground to each
        // other (`PathfindLayer::classifyLayerMapCell`).
        for cell in [start_cell, end_cell] {
            let ground = list
                .pathfinder
                .cell(cell[0], cell[1])
                .expect("a ground entry cell");
            assert_eq!(
                ground.connect_layer, bridge_layer,
                "ground cell {cell:?} does not connect to bridge layer {bridge_layer}"
            );
            let on_layer = &list.pathfinder.layers[bridge_layer as usize];
            let i = cell[0] - on_layer.origin[0];
            let j = cell[1] - on_layer.origin[1];
            let on_layer = &on_layer.cells[(i * on_layer.size[1] + j) as usize];
            assert_eq!(on_layer.connect_layer, LAYER_GROUND);
            assert_eq!(
                on_layer.kind,
                CellType::Clear,
                "the entry point {cell:?} must be clear on bridge layer {bridge_layer}"
            );
        }
        // Across this bridge's deck, both ways. On Winding River the AI
        // start reaches some bridges' `to` ends over another bridge, so a
        // single AI-start query cannot be required to use every layer; the
        // AI's approach to this layer's `from` end below joins this local
        // crossing into a route from the AI start across the layer.
        for (from, to) in [(from_point, to_point), (to_point, from_point)] {
            let path = find_ground_path(&mut list, &ctx, from, to, PATH_DIAMETER_IN_CELLS, false)?
                .unwrap_or_else(|| panic!("no ground path across bridge layer {bridge_layer}"));
            assert!(
                path_layers(&path).contains(&bridge_layer),
                "the path across bridge layer {bridge_layer} did not use it"
            );
            assert_path_supports(
                &list,
                &path,
                &unit_surfaces,
                &format!("the crossing of bridge layer {bridge_layer}"),
            );
        }
        // The reported failure was a query from the AI start to each bridge
        // end (`Ok(false)` while the reverse succeeded), so both ends and
        // both directions must work from the skirmish starts. The approach
        // paths may use another bridge, as the group pathfinder may; the
        // direct crossing above is what proves this layer's entries join.
        for (label, from, to) in [
            ("AI start to bridge from end", ai_start, from_point),
            ("bridge from end to AI start", from_point, ai_start),
            ("AI start to bridge to end", ai_start, to_point),
            ("bridge to end to AI start", to_point, ai_start),
            ("bridge from end to human start", from_point, human_start),
            ("human start to bridge from end", human_start, from_point),
            ("bridge to end to human start", to_point, human_start),
            ("human start to bridge to end", human_start, to_point),
        ] {
            let path = find_ground_path(&mut list, &ctx, from, to, PATH_DIAMETER_IN_CELLS, false)?
                .unwrap_or_else(|| panic!("no ground path: {label} (bridge layer {bridge_layer})"));
            assert_path_supports(
                &list,
                &path,
                &unit_surfaces,
                &format!("{label} (bridge layer {bridge_layer})"),
            );
        }
    }
    // The two skirmish starts are on opposite sides of the river, so their
    // paths must use a bridge layer, not the ground alone.
    for (label, from, to) in [
        ("AI start to human start", ai_start, human_start),
        ("human start to AI start", human_start, ai_start),
    ] {
        let path = find_ground_path(&mut list, &ctx, from, to, PATH_DIAMETER_IN_CELLS, false)?
            .unwrap_or_else(|| panic!("no ground path: {label}"));
        assert!(
            path_layers(&path)
                .iter()
                .any(|&layer| layer != LAYER_GROUND),
            "the path {label} did not use a bridge layer"
        );
        assert_path_supports(&list, &path, &unit_surfaces, label);
    }
    Ok(())
}

/// A 600 by 400 map whose water strip from x 250 to 350 leaves two ground
/// zones, joined only by one bridge at `span` along y 205.
fn with_single_bridge<F>(span: [f32; 2], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
; The stock `GenericBridge` damage object is `ImmortalBody`, so this test's
; deck takes an `ActiveBody`; the rubble/repaired layer classification is the
; same code either way. Its geometry is the stock one-unit box: an `ActiveBody`
; structure turned to rubble is classified again as a rubble footprint
; (`ActiveBody::setCorrectDamageState`), which a wide box would lay over the
; ground at both ends.
Object BridgeDeck
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = BridgeBehavior ModuleTag_Bridge
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
End
";
    let mut data = GameData::default();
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
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let triggers = [PolygonTrigger {
        is_water_area: true,
        points: vec![
            [250, -10, 50],
            [350, -10, 50],
            [350, 410, 50],
            [250, 410, 50],
        ],
        ..PolygonTrigger::default()
    }];
    let roads = TerrainRoads {
        bridges: vec![TerrainRoadType {
            name: b"BridgeDeck".to_vec(),
            is_bridge: true,
            ..TerrainRoadType::default()
        }],
        ..TerrainRoads::default()
    };
    let mut terrain = Terrain::new(&height_map, &triggers, false);
    terrain.roads = Some(&roads);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.bridges.push(Bridge::new(
        b"BridgeDeck".to_vec(),
        BridgeInfo {
            from: [span[0], 205.0, 1.0],
            to: [span[1], 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [span[0], 225.0, 1.0],
            from_right: [span[0], 185.0, 1.0],
            to_left: [span[1], 225.0, 1.0],
            to_right: [span[1], 185.0, 1.0],
        },
    ));
    let layer = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = layer;
    assert_ne!(layer, LAYER_GROUND);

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

    // The bridge's damage-system object, as `TerrainLogic::addBridgeToLogic`
    // makes it, with a destructible body for this test.
    let template = ctx.things.find_index(b"BridgeDeck").expect("a deck");
    let bridge = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    let middle = (span[0] + span[1]) / 2.0;
    set_position(&mut list, &ctx, bridge, [middle, 205.0, 1.0]).unwrap();
    list.bridges[0].object = Some(list.objects[bridge].id);
    f(&mut list, &mut ctx, bridge);
}

/// `PathfindCell::reset` releases the old cell's info before
/// `classifyLayerMapCell` classifies it again (`reference/ea-AIPathfind.cpp`
/// `:1214-1229`, called at `:3671-3700`), even when the cell's flags or an
/// obstacle would keep `releaseInfo` from giving it back.
#[test]
fn reclassifying_a_bridge_layer_releases_its_cells_infos() {
    with_single_bridge([200.0, 400.0], |list, ctx, bridge| {
        let layer_id = list.bridges[0].layer;
        let id = list.objects[bridge].id;
        let before = list.pathfinder.infos_in_use;
        let seed = |list: &mut ObjectList| {
            let pathfinder = &mut list.pathfinder;
            // The layer's first cell follows the ground's and the layers
            // before it in the search's indexes.
            let at = pathfinder.cells.len()
                + pathfinder.layers[..layer_id as usize]
                    .iter()
                    .map(|l| l.cells.len())
                    .sum::<usize>();
            let info = pathfinder.pool.take(at).expect("a free info");
            let layer = &mut pathfinder.layers[layer_id as usize];
            layer.cells[0].info = Some(CellInfo {
                goal_unit: id,
                ..info
            });
            layer.cells[0].flags = CellFlags::UnitGoal;
            pathfinder.infos_in_use += 1;
        };
        seed(list);
        assert_eq!(list.pathfinder.infos_in_use, before + 1);

        // Rubble reclassifies the layer, which resets every cell.
        attempt_damage(
            list,
            ctx,
            bridge,
            &DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 1000.0,
                kill: true,
                status_type: 0,
            },
        )
        .unwrap();
        assert_eq!(list.bridges[0].cur_damage_state, BODY_RUBBLE);
        assert_eq!(
            list.pathfinder.infos_in_use, before,
            "destroying the bridge leaked a layer cell's info"
        );
        assert!(list.pathfinder.layers[layer_id as usize].cells[0]
            .info
            .is_none());

        // The repair classifies the layer again, releasing what it holds.
        seed(list);
        assert_eq!(list.pathfinder.infos_in_use, before + 1);
        attempt_healing(list, ctx, bridge, 100.0, None).unwrap();
        assert_ne!(list.bridges[0].cur_damage_state, BODY_RUBBLE);
        assert_eq!(
            list.pathfinder.infos_in_use, before,
            "repairing the bridge leaked a layer cell's info"
        );
        assert!(list.pathfinder.layers[layer_id as usize].cells[0]
            .info
            .is_none());
    });
}

#[test]
fn a_destroyed_bridge_layer_disconnects_and_repair_reconnects() {
    with_single_bridge([200.0, 400.0], |list, ctx, bridge| {
        let layer_id = list.bridges[0].layer;
        let layer = &list.pathfinder.layers[layer_id as usize];
        let (start_cell, end_cell) = (layer.start_cell, layer.end_cell);
        let from = cell_point(ctx.terrain.expect("terrain"), start_cell);
        let to = cell_point(ctx.terrain.expect("terrain"), end_cell);
        let connected = |list: &ObjectList| {
            [start_cell, end_cell].into_iter().all(|[x, y]| {
                list.pathfinder
                    .cell(x, y)
                    .is_some_and(|cell| cell.connect_layer == layer_id)
            })
        };
        let path = find_ground_path(list, ctx, from, to, 2, false)
            .unwrap()
            .expect("the intact bridge joins the two ground zones");
        assert!(path_layers(&path).contains(&layer_id));
        assert!(connected(list));
        assert_eq!(
            pathfind::find_broken_bridge(list, ctx, 1, from, to).unwrap(),
            None,
            "an intact bridge leaves the terrain connected"
        );

        // Rubble clears both ends' ground connections and blocks the deck.
        attempt_damage(
            list,
            ctx,
            bridge,
            &DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 1000.0,
                kill: true,
                status_type: 0,
            },
        )
        .unwrap();
        assert_eq!(list.bridges[0].cur_damage_state, BODY_RUBBLE);
        assert!(list.pathfinder.layers[layer_id as usize].destroyed);
        assert!(list.pathfinder.layers[layer_id as usize]
            .cells
            .iter()
            .all(|cell| cell.kind == CellType::BridgeImpassable));
        assert!(!connected(list));
        // `markZonesDirty` before frame 2 schedules frame 2
        // (`reference/ea-AIPathfind.cpp:2279`); let the pathfinder's queue
        // recalculate before asking the zones.
        ctx.frame = 2;
        pathfind::process_pathfind_queue(list, ctx, 2).unwrap();
        assert_eq!(
            find_ground_path(list, ctx, from, to, 2, false).unwrap(),
            None,
            "a destroyed bridge still connects the two sides"
        );
        assert_eq!(
            pathfind::find_broken_bridge(list, ctx, 1, from, to).unwrap(),
            Some(list.objects[bridge].id),
            "the destroyed bridge must be the one repair would fix"
        );

        // A repair brings the layer and both ground connections back.
        attempt_healing(list, ctx, bridge, 100.0, None).unwrap();
        assert_ne!(list.bridges[0].cur_damage_state, BODY_RUBBLE);
        assert!(!list.pathfinder.layers[layer_id as usize].destroyed);
        assert!(connected(list));
        ctx.frame = 2 + ZONE_UPDATE_FREQUENCY;
        let frame = ctx.frame;
        pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
        let path = find_ground_path(list, ctx, from, to, 2, false)
            .unwrap()
            .expect("the repaired bridge joins the two ground zones again");
        assert!(path_layers(&path).contains(&layer_id));
        assert_eq!(
            pathfind::find_broken_bridge(list, ctx, 1, from, to).unwrap(),
            None,
            "a repaired bridge leaves the terrain connected"
        );
    });
}
