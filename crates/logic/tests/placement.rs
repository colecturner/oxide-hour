use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::fast_math::inv_sqrt;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::big::Archive;
use iron_dunes_formats::compression::read_chunk_file;
use iron_dunes_formats::ini::{engine_ini_crc, LoadType};
use iron_dunes_formats::vfs::{find_archives, FileSystem};
use iron_dunes_logic::art::{time_and_weather, ArtLibrary};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::game_logic::{
    add_replay_observer, place_map_objects, Placement, PlacementOptions,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind::CellType;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{BridgeInfo, Terrain};
use iron_dunes_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use iron_dunes_map::logical::LogicalMap;
use iron_dunes_map::map_object::{
    MapObject, FLAG_BRIDGE_POINT1, FLAG_BRIDGE_POINT2, FLAG_DRAWS_IN_MIRROR,
};
use iron_dunes_map::script::ScriptTemplateKeys;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::TerrainLogic;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
Object Bridge
  IsBridge = Yes
End
Object Wall
  KindOf = WALK_ON_TOP_OF_WALL
End
Object Tree
  KindOf = OPTIMIZED_TREE
End
Object Shrub
  KindOf = SHRUBBERY
End
Object Rock
  KindOf = PROP
End
Object Grass
  KindOf = CLEARED_BY_BUILD
End
Object Fence
  KindOf = CLEARED_BY_BUILD
  FenceWidth = 10
End
Object Tank
End
Object AmericaTankCrusader
  KindOf = CAN_CAST_REFLECTIONS
End
";

fn object(name: &str, flags: i32, owner: Option<&str>, data: &mut GameData) -> MapObject {
    let mut properties = Dict::default();
    if let Some(owner) = owner {
        let key = data.name_keys.name_to_key(b"originalOwner");
        properties.set(key, DictValue::AsciiString(owner.into()));
    }
    MapObject {
        location: [20.0, 20.0, 1.0],
        name: name.into(),
        angle: 7.0,
        flags,
        properties,
        runtime_flags: 0,
    }
}

#[test]
fn placement_follows_the_original() {
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut objects = vec![
        object("Tank", 0, Some("teamPlayer_1"), &mut data),
        object("Bridge", 0, None, &mut data),
        object("Bridge", FLAG_BRIDGE_POINT1, None, &mut data),
        object("Unknown", 0, None, &mut data),
        object("Tree", 0, None, &mut data),
        object("Shrub", 0, None, &mut data),
        object("Rock", 0, None, &mut data),
        object("Grass", 0, None, &mut data),
        object("Fence", 0, Some("Nobody"), &mut data),
        object("AmericaTankLeopard", FLAG_DRAWS_IN_MIRROR, None, &mut data),
        object("Wall", 0, None, &mut data),
    ];
    let mut sides = SidesList::default();
    let mut keys = std::mem::take(&mut data.name_keys);
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"playerName"),
            DictValue::AsciiString(name.into()),
        );
        dict.set(
            keys.name_to_key(b"playerFaction"),
            DictValue::AsciiString(b"FactionAmerica".to_vec()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    teams.teams[0].active = false;
    let terrain = WorldHeightMap {
        width: 6,
        height: 6,
        data: vec![16; 36],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&terrain, &[], false);
    let options = PlacementOptions {
        use_trees: false,
        force_fluff_to_prop: true,
    };
    let things = &data.things;
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut ctx = NewObjectContext {
        things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        upgrades: &data.upgrades,
        commands: &data.commands,
        weapons: &data.weapons,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    let placements = place_map_objects(&mut objects, &mut list, &mut ctx, options).unwrap();
    let z = 1.0 + 16.0 * MAP_HEIGHT_SCALE;
    let angle = 7.0 - 2.0 * std::f32::consts::PI;
    let at = [20.0, 20.0, z];
    let template = |name: &[u8]| things.find_index(name).unwrap();
    let neutral = players.players[0].default_team;
    let player = players.players[1].default_team;
    assert_eq!(
        placements,
        [
            Placement::Bridge {
                object: 1,
                template: template(b"Bridge"),
                created: 0,
                position: at,
                angle
            },
            Placement::Bridge {
                object: 10,
                template: template(b"Wall"),
                created: 1,
                position: at,
                angle
            },
            Placement::Object {
                object: 0,
                template: template(b"Tank"),
                created: 2,
                draws_in_mirror: false,
                position: at,
                angle
            },
            Placement::Tree {
                object: 4,
                template: template(b"Tree"),
                position: at,
                angle
            },
            Placement::Prop {
                object: 6,
                template: template(b"Rock"),
                position: at,
                angle
            },
            Placement::Prop {
                object: 7,
                template: template(b"Grass"),
                position: at,
                angle
            },
            Placement::Object {
                object: 8,
                template: template(b"Fence"),
                created: 3,
                draws_in_mirror: false,
                position: at,
                angle
            },
            Placement::Object {
                object: 9,
                template: template(b"AmericaTankCrusader"),
                created: 4,
                draws_in_mirror: true,
                position: at,
                angle
            },
        ]
    );
    assert_eq!(objects[9].name, b"AmericaTankCrusader");
    // IDs from 1 in creation order, on the teams placement found, each
    // team listing its newest member first.
    let ids: Vec<_> = list.objects.iter().map(|o| o.id).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5]);
    let on: Vec<_> = list.objects.iter().map(|o| Some(o.team)).collect();
    assert_eq!(on, [neutral, neutral, player, neutral, neutral]);
    assert_eq!(teams.teams[neutral.unwrap()].members, [4, 3, 1, 0]);
    assert_eq!(teams.teams[player.unwrap()].members, [2]);
    for object in &list.objects {
        assert_eq!((object.position, object.orientation), (at, angle));
    }
    // The neutral team was activated again by its objects.
    assert!(teams.teams[0].active);
}

fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
    let mut out = id.to_le_bytes().to_vec();
    out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
    out.extend(data);
    out
}

fn w3d_name(s: &str, len: usize) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.resize(len, 0);
    out
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A bridge model: a hierarchy whose bones 1 and 2 lie 2 and 100 up y,
/// an HLod with its left pieces on them, and the pieces' meshes.
fn bridge_model() -> Vec<u8> {
    let pivot = |n: &str, parent: u32, t: [f32; 3]| {
        let mut out = w3d_name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        out
    };
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(w3d_name("BRG", 16));
    header.extend(3u32.to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    let pivots = [
        pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3]),
        pivot("LEFT", 0, [0.0, 2.0, 0.0]),
        pivot("OTHER", 0, [0.0, 100.0, 0.0]),
    ];
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mesh = |name: &str, vertices: &[f32]| {
        let mut header = vec![0; 8];
        header.extend(w3d_name(name, 16));
        header.extend(w3d_name("BRG", 16));
        header.extend(0u32.to_le_bytes());
        header.extend((vertices.len() as u32 / 3).to_le_bytes());
        header.resize(116, 0);
        let mut mesh = chunk(0x1f, false, &header);
        mesh.extend(chunk(0x2, false, &floats(vertices)));
        chunk(0x0, true, &mesh)
    };
    file.extend(mesh("BRIDGE_LEFT01", &[0.0, -3.0, 0.0, 9.0, 5.0, 1.0]));
    file.extend(mesh("BRIDGE_LEFT02", &[0.0, 50.0, 0.0]));
    // The second piece's name does not begin with the first's, which
    // the search then looks for, so the first is kept.
    let mut array = chunk(0x703, false, &[2, 0, 0, 0, 0, 0, 0x80, 0x7f]);
    for (bone, name) in [(1u32, "BRG.BRIDGE_LEFT01"), (2, "BRG.BRIDGE_LEFT02")] {
        let mut sub = bone.to_le_bytes().to_vec();
        sub.extend(w3d_name(name, 32));
        array.extend(chunk(0x704, false, &sub));
    }
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(1u32.to_le_bytes());
    header.extend(w3d_name("BRG", 16));
    header.extend(w3d_name("BRG", 16));
    let mut hlod = chunk(0x701, false, &header);
    hlod.extend(chunk(0x702, true, &array));
    file.extend(chunk(0x700, true, &hlod));
    file
}

#[test]
fn terrain_bridges_take_their_models_width_and_an_object() {
    let mut data = GameData::default();
    let ini = "\
PlayerTemplate FactionAmerica
  Side = America
End
Object GenericBridge
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
End
Bridge TestBridge
  BridgeScale = 2.0
  BridgeModelName = BRG
End
Bridge NoModel
  BridgeModelName = Missing
End
";
    data.load_ini(ini.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let point = |name: &str, flags: i32, x: f32| MapObject {
        location: [x, 20.0, 0.0],
        name: name.into(),
        angle: 0.0,
        flags,
        properties: Dict::default(),
        runtime_flags: 0,
    };
    let mut objects = vec![
        point("NoModel", FLAG_BRIDGE_POINT1, 0.0),
        point("NoModel", FLAG_BRIDGE_POINT2, 10.0),
        point("TestBridge", FLAG_BRIDGE_POINT1, 20.0),
        point("TestBridge", FLAG_BRIDGE_POINT2, 140.0),
        // A first point without its second makes nothing.
        point("TestBridge", FLAG_BRIDGE_POINT1, 0.0),
    ];
    let mut sides = SidesList::default();
    let mut keys = std::mem::take(&mut data.name_keys);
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    let height_map = WorldHeightMap {
        width: 20,
        height: 20,
        data: vec![16; 400],
        boundaries: vec![(19, 19)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    let model = bridge_model();
    let art = std::cell::RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\BRG.w3d")
            .then(|| model.clone()))
    }));
    terrain
        .load_bridges(&objects, &data.roads, &mut art.borrow_mut())
        .unwrap();
    // The ends float a quarter above the ground; the left piece's y runs
    // from -1 to 7 on its bone, twice that at the bridge's scale, along
    // the left normal.
    let z = 16.0 * MAP_HEIGHT_SCALE + 0.25;
    let n = 120.0 * inv_sqrt(14_400.0);
    let (left, right) = (20.0 + n * 7.0 * 2.0, 20.0 - n * 2.0);
    assert_eq!(terrain.bridges.len(), 1);
    assert_eq!(terrain.bridges[0].map_object, 2);
    assert_eq!(
        terrain.bridges[0].info,
        BridgeInfo {
            from: [20.0, 20.0, z],
            to: [140.0, 20.0, z],
            bridge_width: 16.0,
            from_left: [20.0, left, z],
            from_right: [20.0, right, z],
            to_left: [140.0, left, z],
            to_right: [140.0, right, z],
        }
    );

    let things = &data.things;
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut ctx = NewObjectContext {
        things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        upgrades: &data.upgrades,
        commands: &data.commands,
        weapons: &data.weapons,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: Some(&art),
    };
    let options = PlacementOptions {
        use_trees: false,
        force_fluff_to_prop: true,
    };
    let placements = place_map_objects(&mut objects, &mut list, &mut ctx, options).unwrap();
    assert!(placements.is_empty());
    // The terrain logic's bridge, on the first layer above the ground,
    // and its object, with no team (so the neutral player's default), at
    // the middle of its corners, facing from the from side to the to side.
    assert_eq!(list.bridges.len(), 1);
    let bridge = &list.bridges[0];
    assert_eq!((bridge.object, bridge.layer), (Some(1), 2));
    assert_eq!(bridge.bounds, [[20.0, right], [140.0, left]]);
    let object = &list.objects[0];
    assert_eq!(
        object.template,
        things.find_index(b"GenericBridge").unwrap()
    );
    assert_eq!(Some(object.team), ctx.players.players[0].default_team);
    assert_eq!(
        (object.position, object.orientation),
        ([80.0, (left + right) / 2.0, z], 0.0)
    );
    // The bridge's layer: a cell more than its bounds each way (the
    // high edge's whole number rounding up once more), a clear deck with
    // an entry cell at each end leading to and from the ground, its sides
    // and the cells its pushed-out sides cross blocking it, and the cells
    // past it off it. The ground under the low deck is blocked.
    let pf = &list.pathfinder;
    let layer = &pf.layers[2];
    assert_eq!((layer.bridge, layer.layer), (Some(0), 2));
    assert_eq!((layer.origin, layer.size), ([1, 0], [15, 5]));
    assert_eq!((layer.start_cell, layer.end_cell), ([1, 2], [14, 2]));
    let mut kinds = BTreeMap::new();
    for i in 0..15 {
        for j in 0..5 {
            let cell = &layer.cells[(i * 5 + j) as usize];
            let ground = pf.cell(i + 1, j).unwrap();
            let entry = j == 2 && (i == 0 || i == 13);
            let expected = match (i, j) {
                (14, _) => CellType::Impassable,
                (_, 2) => CellType::Clear,
                _ => CellType::BridgeImpassable,
            };
            assert_eq!(cell.kind, expected, "{i}, {j}");
            assert_eq!(cell.zone, layer.zone);
            assert_eq!(cell.connect_layer, if entry { 1 } else { 0 });
            assert_eq!(ground.connect_layer, if entry { 2 } else { 0 });
            *kinds.entry(ground.kind).or_insert(0) += 1;
            if entry {
                assert_eq!(ground.kind, CellType::Clear);
                // The ground's zone joins the bridge's.
                let h = &pf.zones.hierarchical;
                assert_eq!(h[ground.zone as usize], h[layer.zone as usize]);
            }
        }
    }
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        [(CellType::Clear, 7), (CellType::BridgeImpassable, 68)]
    );
    // The blocks of the end cells interact with bridges, but the bridge
    // object's footprint, marked after, clears the first block's flag
    // until the zones are calculated again.
    let [_, by] = pf.zones.block_extent;
    let interacts: Vec<_> = (0..pf.zones.blocks.len() as i32)
        .filter(|&b| pf.zones.blocks[b as usize].interacts_with_bridge)
        .map(|b| [b / by, b % by])
        .collect();
    assert_eq!(interacts, [[1, 0]]);
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Loads every INI file the engine loads at startup, then starts a new
/// game on every stock map and plans its objects. Reads only.
#[test]
fn places_the_objects_of_every_map_in_a_local_installation() -> io::Result<()> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let mut data = GameData::default();
    for name in engine_ini_crc(&mut fs)?.files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        let mut bytes = Vec::new();
        fs.copy(&name, &mut bytes)?;
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(&name)));
    }
    // The control bar's command buttons and sets (`ControlBar::init`),
    // which the logic asks what a producer can build.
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

    // The asset manager's art, shared by every map.
    let art = std::cell::RefCell::new(ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    }));
    art.borrow_mut().standard_public_bones = data.global_data.standard_public_bones.clone();
    let (mut time_of_day, mut weather) = (data.global_data.time_of_day, data.global_data.weather);
    let mut paths = find_archives(Path::new(&game))?;
    if let Some(base) = &base {
        paths.extend(find_archives(Path::new(base))?);
    }
    paths.sort();
    paths.dedup();
    let mut counts = [0usize; 5];
    let (mut updated, mut blocked) = (0, BTreeMap::new());
    let (mut maps, mut created, mut variations) = (0, 0, 0);
    let (mut heap, mut ported, mut scheduled, mut unported) = (0, 0, 0, 0);
    let (mut locomotors, mut turrets, mut idle) = (0, 0, 0);
    let (mut upgraded, mut veterans) = (0, [0usize; 4]);
    let (mut named, mut disabled, mut dead, mut contained) = (0, 0, 0, 0);
    let (mut bridge_points, mut terrain_bridges, mut bridge_objects) = (0, 0, 0);
    let (mut cells, mut unknown_cells, mut max_infos) = (BTreeMap::new(), BTreeMap::new(), 0);
    let (mut layer_cells, mut connected) = (BTreeMap::new(), 0);
    let (mut zoned, mut zones, mut max_zones, mut unknown_zones) = (0, 0, 0, BTreeMap::new());
    let mut current_locomotors = [0usize; 3];
    let (mut off_map, mut hordes) = (0, 0);
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map") {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let Ok(bytes) = read_chunk_file(stored) else {
                continue;
            };
            let mut keys = std::mem::take(&mut data.name_keys);
            let templates = ScriptTemplateKeys::new(&mut keys);
            let mut map = LogicalMap::new(keys, templates);
            map.load(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;
            add_replay_observer(
                &mut map.sides,
                &mut map.name_keys,
                &mut data.player_templates,
                &data.multiplayer,
            )?;
            map.sides.validate_sides(&mut map.name_keys)?;
            let mut players = PlayerList::new(&mut map.name_keys);
            let mut teams = TeamFactory::default();
            let mut ctx = NewGameContext {
                name_keys: &mut map.name_keys,
                player_templates: &mut data.player_templates,
                default_starting_cash: data.global_data.default_starting_cash,
                game_info_starting_cash: None,
                force_skirmish_ai: data.ai_data.force_skirmish_ai,
                ranks: &data.ranks,
                network: false,
                waypoints: &logic.waypoints,
            };
            players.new_game(&mut teams, &mut map.sides, &mut ctx)?;
            let terrain = WorldHeightMap::load(&bytes, 1)?;
            // The logical load sets GlobalData's weather from the world
            // dictionary, the client's its time of day from the lighting;
            // both stay for the next map otherwise.
            if let Some(w) = map.world_info.as_ref().and_then(|w| w.weather) {
                weather = w as usize;
            }
            if let Some(lighting) = &terrain.lighting {
                time_of_day = lighting.time_of_day as usize;
            }
            art.borrow_mut().time_and_weather = time_and_weather(
                time_of_day,
                weather,
                data.global_data.force_models_to_follow_time_of_day,
                data.global_data.force_models_to_follow_weather,
            );
            logic.new_map(&terrain);
            let mut terrain = Terrain::new(
                &terrain,
                &map.polygon_triggers.triggers,
                logic.water_grid_enabled,
            );
            terrain.load_bridges(&map.objects, &data.roads, &mut art.borrow_mut())?;
            bridge_points += map
                .objects
                .windows(2)
                .filter(|w| {
                    w[0].flags & FLAG_BRIDGE_POINT1 != 0 && w[1].flags & FLAG_BRIDGE_POINT2 != 0
                })
                .count();
            terrain_bridges += terrain.bridges.len();
            let options = PlacementOptions {
                use_trees: data.global_data.use_trees,
                force_fluff_to_prop: false,
            };
            // startNewGame: the partition manager is made for the map, and
            // the replay observer sees all of it.
            let mut list = ObjectList::default();
            list.partition.init(&data.global_data, Some(&terrain));
            let observer = map.name_keys.name_to_key(b"ReplayObserver");
            let observer = players.find_player_with_name_key(observer).unwrap();
            list.partition.reveal_map_for_player_permanently(observer);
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
                base_regen_health_percent_per_second: data
                    .global_data
                    .base_regen_health_percent_per_second,
                force_idle_frames: data.ai_data.force_idle_frames_count,
                upgrades: &data.upgrades,
                commands: &data.commands,
                weapons: &data.weapons,
                player_templates: &data.player_templates,
                body: BodyGlobals::new(&data.global_data),
                minefield: MinefieldGlobals::new(&data.global_data),
                terrain: Some(&terrain),
                art: Some(&art),
            };
            let placements = place_map_objects(&mut map.objects, &mut list, &mut ctx, options)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            bridge_objects += list.bridges.iter().filter(|b| b.object.is_some()).count();
            variations += placements
                .iter()
                .filter(|p| match p {
                    Placement::Bridge {
                        template, created, ..
                    }
                    | Placement::Object {
                        template, created, ..
                    } => list.objects[*created].template != *template,
                    _ => false,
                })
                .count();
            let pathfinder = &list.pathfinder;
            for cell in &pathfinder.cells {
                *cells.entry(cell.kind).or_insert(0usize) += 1;
                connected += usize::from(cell.connect_layer != 0);
            }
            for cell in pathfinder.layers.iter().flat_map(|l| &l.cells) {
                *layer_cells.entry(cell.kind).or_insert(0usize) += 1;
            }
            if let Some(reason) = &pathfinder.unknown {
                *unknown_cells.entry(reason.clone()).or_insert(0usize) += 1;
            }
            max_infos = max_infos.max(pathfinder.infos_in_use);
            match &pathfinder.zones.unknown {
                Some(reason) => *unknown_zones.entry(reason.clone()).or_insert(0usize) += 1,
                None if pathfinder.unknown.is_none() => {
                    zoned += 1;
                    zones += pathfinder.zones.max_zone;
                    max_zones = max_zones.max(pathfinder.zones.max_zone);
                }
                None => {}
            }
            created += list.objects.len();
            heap += list.sleepy_updates.heap.len();
            for object in &list.objects {
                veterans[object.veterancy_level] += 1;
                named += usize::from(!object.name.is_empty());
                disabled += usize::from(object.disabled_mask != 0);
                dead += usize::from(object.effectively_dead);
                contained += usize::from(object.contained_by.is_some());
                for module in &object.modules {
                    upgraded += usize::from(module.upgrade.as_ref().is_some_and(|u| u.executed));
                    match &module.state {
                        ModuleState::Helper => {}
                        ModuleState::Unported => unported += 1,
                        ModuleState::Scheduled => scheduled += 1,
                        ModuleState::Ai(ai) => {
                            ported += 1;
                            locomotors += ai.locomotor_set.locomotors.len();
                            turrets += ai.turrets.iter().flatten().count();
                            idle += usize::from(ai.machine.is_some());
                            let current = match (ai.current_locomotor_known, ai.current_locomotor) {
                                (false, _) => 2,
                                (true, None) => 1,
                                (true, Some(_)) => 0,
                            };
                            current_locomotors[current] += 1;
                        }
                        _ => ported += 1,
                    }
                }
            }
            // The partition update that ends startNewGame, then frames 0
            // and 1 of the objects' updates, as far as they are ported: the
            // first part that is not stops the map.
            let frames = partition::update(&mut list, &ctx)
                .and_then(|()| update_objects(&mut list, &mut ctx))
                .and_then(|()| update_objects(&mut list, &mut ctx));
            match frames {
                Ok(()) => updated += 1,
                Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                    // IRON_DUNES_BLOCKERS=1 names each map's blocker.
                    if std::env::var_os("IRON_DUNES_BLOCKERS").is_some() {
                        eprintln!("blocked {name}: {e}");
                    }
                    *blocked.entry(e.to_string()).or_insert(0usize) += 1;
                }
                Err(e) => panic!("{name}: {e}"),
            }
            off_map += list.objects.iter().filter(|o| o.off_map).count();
            // WEAPONBONUSCONDITION_HORDE.
            hordes += list
                .objects
                .iter()
                .filter(|o| o.weapon_bonus_condition & 1 << 1 != 0)
                .count();
            data.name_keys = std::mem::take(&mut map.name_keys);
            for placement in &placements {
                let kind = match placement {
                    Placement::Bridge { .. } => 0,
                    Placement::Tree { .. } => 1,
                    Placement::Prop { .. } => 2,
                    Placement::Object { created, .. }
                        if list.objects[*created].team
                            == players.players[0].default_team.unwrap() =>
                    {
                        4
                    }
                    Placement::Object { .. } => 3,
                };
                counts[kind] += 1;
            }
            maps += 1;
        }
    }
    eprintln!(
        "{maps} maps: {} bridges, {} trees, {} props, {} objects (and {} neutral); \
         {created} made, {variations} as a build variation; {heap} sleepy updates, \
         {ported} behavior modules made, {scheduled} only scheduled, {unported} not ported; \
         {locomotors} locomotors, {idle} AI machines idle, {upgraded} upgrades executed, \
         {turrets} turrets, veterancy levels {veterans:?}; \
         {named} named, {disabled} disabled, {dead} effectively dead, {contained} contained",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    eprintln!(
        "{bridge_points} pairs of bridge points: {terrain_bridges} terrain bridges, \
         {bridge_objects} with an object"
    );
    eprintln!(
        "pathfinder cells {cells:?}, at most {max_infos} cell infos; unknown on {unknown_cells:?}; \
         current locomotors (some, none, unknown) {current_locomotors:?}"
    );
    eprintln!("bridge layer cells {layer_cells:?}; {connected} ground cells lead onto bridges");
    eprintln!(
        "{zoned} maps zoned, {zones} zones, at most {max_zones}; zones unknown on {unknown_zones:?}"
    );
    eprintln!("{off_map} objects off the map, {hordes} in a horde");
    eprintln!("{updated} maps run frames 0 and 1; the others stop at {blocked:?}");
    assert_eq!(maps, 170);
    assert_eq!(counts, [229, 92_594, 73, 82_028, 9_323]);
    // The terrain's bridges, each with its object for the damage system.
    assert_eq!(
        (bridge_points, terrain_bridges, bridge_objects),
        (219, 219, 219)
    );
    assert_eq!((created, variations), (91_887, 139));
    assert_eq!(
        (heap, ported, scheduled, unported),
        (637_684, 205_593, 171_122, 179_507)
    );
    assert_eq!((locomotors, turrets, idle), (11_420, 3_810, 11_762));
    assert_eq!(upgraded, 564);
    assert_eq!(veterans, [91_733, 66, 36, 52]);
    assert_eq!((named, disabled, dead, contained), (6_182, 239, 20_601, 42));
    // The pathfinder's ground cells, and the locomotors they pick for
    // the AI modules (unknown on the maps whose cells are).
    // The zones of the maps without bridges or walls.
    assert_eq!((zoned, zones, max_zones), (151, 229_135, 3_894));
    assert_eq!(unknown_zones.values().sum::<usize>(), 16);
    use iron_dunes_logic::pathfind::CellType;
    assert_eq!(
        cells.into_iter().collect::<Vec<_>>(),
        [
            (CellType::Clear, 11_859_132),
            (CellType::Water, 2_027_262),
            (CellType::Cliff, 3_409_041),
            (CellType::Rubble, 1_877),
            (CellType::Obstacle, 709_495),
            (CellType::BridgeImpassable, 31_494),
            (CellType::Impassable, 18_360),
        ]
    );
    // The bridges' layers, and the ground cells leading onto them.
    assert_eq!(
        layer_cells.into_iter().collect::<Vec<_>>(),
        [
            (CellType::Clear, 80_798),
            (CellType::BridgeImpassable, 30_947),
            (CellType::Impassable, 107_534),
        ]
    );
    assert_eq!(connected, 6_045);
    assert_eq!(max_infos, 29_515);
    assert_eq!(
        unknown_cells.into_iter().collect::<Vec<_>>(),
        [("the water grid's height is not ported".to_owned(), 3)]
    );
    assert_eq!(current_locomotors, [10_302, 966, 494]);
    // After the frames: the objects off the map, and the units in a
    // horde (with its weapon bonus).
    assert_eq!((off_map, hordes), (7_510, 3));
    // Progress of the frame loop: the module update each map first needs.
    let blocked: Vec<_> = blocked
        .iter()
        .map(|(e, n)| (e.trim_end_matches("'s update is not ported"), *n))
        .collect();
    assert_eq!(updated, 104);
    assert_eq!(
        blocked,
        [
            ("AnimationSteeringUpdate", 1),
            ("BattlePlanUpdate", 1),
            ("FireWeaponUpdate", 3),
            ("FlightDeckBehavior", 4),
            ("HelixContain", 3),
            ("MinefieldBehavior's onCollide is not ported", 1),
            ("MoneyCrateCollide's onCollide is not ported", 2),
            ("ParticleUplinkCannonUpdate", 2),
            ("PilotFindVehicleUpdate", 1),
            ("RailedTransportAIUpdate", 4),
            ("RailroadBehavior's onCollide is not ported", 5),
            ("RailroadBehavior", 8),
            ("a hurt unit's search for a heal pad is not ported", 2),
            (
                "a locomotor's lift toward its height over the highest layer is not ported",
                1
            ),
            ("a move reaching the end of its path is not ported", 1),
            (
                "a spawn that an AI player's work order may be for is not ported",
                9
            ),
            ("a spawner's aggregate health is not ported", 2),
            (
                "a unit with ChinookAIUpdate following a path is not ported",
                1
            ),
            (
                "a unit with WorkerAIUpdate following a path is not ported",
                2
            ),
            ("clipping a path to the map is not ported", 1),
            ("crushing by a moving object is not ported", 1),
            (
                "firing a damaged object's continuous weapon is not ported",
                1
            ),
            ("healing a transport's riders is not ported", 1),
            ("killing an object resting on the ground is not ported", 1),
            ("regenerating a damaged base structure is not ported", 1),
            (
                "the current locomotor, which the pathfinder's cells pick, is not known",
                2
            ),
            (
                "the pathfinder's cells, which a destination is adjusted on, are not known",
                1
            ),
            (
                "the zones of landmark bridges' and walls' pathfinding layers are not ported",
                1
            ),
            ("toppling an object is not ported", 3),
        ]
    );
    Ok(())
}
