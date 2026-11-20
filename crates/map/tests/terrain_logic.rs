use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::vfs::find_archives;
use oxide_hour_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::map_object::{MapObject, MO_WAYPOINT};
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::terrain_logic::{ground_height, ground_normal, TerrainLogic};
use std::io;
use std::path::Path;

/// A 6 by 6 map whose height at (x, y) is x + 10y, around a border.
fn plane(border_size: i32) -> WorldHeightMap {
    let size = 6 + 2 * border_size;
    let data = (0..size)
        .flat_map(|y| (0..size).map(move |x| (x - border_size + 10 * (y - border_size) + 20) as u8))
        .collect();
    WorldHeightMap {
        width: size,
        height: size,
        border_size,
        data,
        ..WorldHeightMap::default()
    }
}

#[test]
fn ground_height_follows_the_original() {
    let map = plane(0);
    let at = |x, y| ground_height(Some(&map), x, y) / MAP_HEIGHT_SCALE;
    assert_eq!(ground_height(None, 25.0, 21.0), 0.0);
    // Inside, on the plane through the cell's triangles.
    assert_eq!(at(25.0, 21.0), 20.0 + 2.5 + 21.0);
    assert!((at(21.0, 25.0) - (20.0 + 2.1 + 25.0)).abs() < 1e-4);
    // Within a cell of the edge: the clamped sample of the cell's corner.
    assert_eq!(at(5.0, 25.0), 20.0 + 0.0 + 20.0);
    assert_eq!(at(1000.0, 25.0), 20.0 + 5.0 + 20.0);
    assert_eq!(at(25.0, -1e9), 20.0 + 2.0);
    // World (0, 0) is the first sample inside the border, which also moves
    // the edge.
    let bordered = plane(2);
    let at = |x, y| ground_height(Some(&bordered), x, y) / MAP_HEIGHT_SCALE;
    assert_eq!(at(25.0, 21.0), 20.0 + 2.5 + 21.0);
    assert!((at(-5.0, 25.0) - (20.0 - 0.5 + 25.0)).abs() < 1e-4);
}

#[test]
fn ground_normal_follows_the_original() {
    // `plane`'s heights rise 1 per sample in x and 10 in y: two samples
    // apart they differ by 2 and 20.
    let map = plane(0);
    assert_eq!(ground_normal(None, 25.0, 21.0), [0.0, 0.0, 1.0]);
    // Off the height map, up.
    assert_eq!(ground_normal(Some(&map), 5.0, 25.0), [0.0, 0.0, 1.0]);
    let [x, y, z] = ground_normal(Some(&map), 25.0, 21.0);
    // A plane's slopes smooth to themselves: the cross of (run, 0, dx)
    // and (0, run, dy), normalized.
    let run = 2.0 * 10.0 / MAP_HEIGHT_SCALE;
    let (dx, dy) = (2.0f32, 20.0f32);
    let len = ((dx * run).powi(2) + (dy * run).powi(2) + (run * run).powi(2)).sqrt();
    assert!((x - -dx * run / len).abs() < 1e-5, "{x}");
    assert!((y - -dy * run / len).abs() < 1e-5, "{y}");
    assert!((z - run * run / len).abs() < 1e-5, "{z}");
}

fn chunk_file(links: &[(i32, i32)]) -> Vec<u8> {
    let mut out = b"CkMp".to_vec();
    out.extend(2i32.to_le_bytes());
    for (label, id) in [("WaypointsList", 1u32), ("Other", 2)] {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
        out.extend(id.to_le_bytes());
    }
    let mut body = (links.len() as i32).to_le_bytes().to_vec();
    for (a, b) in links {
        body.extend(a.to_le_bytes());
        body.extend(b.to_le_bytes());
    }
    for (id, data) in [(1u32, body), (2, vec![0; 4])] {
        out.extend(id.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend((data.len() as i32).to_le_bytes());
        out.extend(data);
    }
    out
}

fn new_logical() -> LogicalMap {
    let mut name_keys = NameKeyGenerator::default();
    let templates = ScriptTemplateKeys::new(&mut name_keys);
    LogicalMap::new(name_keys, templates)
}

fn waypoint(map: &mut LogicalMap, id: i32, name: &str, label: &str, bi: bool, x: f32) -> MapObject {
    let mut key = |name: &str| map.name_keys.name_to_key(name.as_bytes());
    let mut properties = Dict::default();
    properties.set(key("waypointID"), DictValue::Int(id));
    properties.set(key("waypointName"), DictValue::AsciiString(name.into()));
    properties.set(
        key("waypointPathLabel2"),
        DictValue::AsciiString(label.into()),
    );
    properties.set(key("waypointPathBiDirectional"), DictValue::Bool(bi));
    MapObject {
        location: [x, 25.0, 999.0],
        name: b"*Waypoints/Waypoint".to_vec(),
        angle: 0.0,
        flags: 0,
        properties,
        runtime_flags: MO_WAYPOINT,
    }
}

#[test]
fn waypoints_and_links_follow_the_original() {
    let mut map = new_logical();
    map.height_map = plane(0);
    map.height_map.height = 5;
    let mut objects = vec![
        waypoint(&mut map, 1, "A", "Path", true, 21.0),
        waypoint(&mut map, 2, "B", "", false, 31.0),
        waypoint(&mut map, 3, "WaveGuide1", "path", false, 41.0),
    ];
    let mut not_waypoint = waypoint(&mut map, 4, "D", "", false, 0.0);
    not_waypoint.runtime_flags = 0;
    objects.push(not_waypoint);
    for id in 10..20 {
        objects.push(waypoint(&mut map, id, "Hub", "", false, 0.0));
    }
    map.objects = objects;
    let mut links = vec![(1, 2), (1, 2), (2, 3), (3, 3), (1, 99), (3, 1)];
    links.extend((11..20).map(|id| (10, id)));
    let previous = plane(1);
    let mut logic = TerrainLogic::load_map(&mut map, &chunk_file(&links), Some(&previous)).unwrap();
    assert_eq!((logic.map_dx, logic.map_dy), (6, 5));
    assert_eq!(
        (logic.map_min_z, logic.map_max_z),
        (20.0 * MAP_HEIGHT_SCALE, 65.0 * MAP_HEIGHT_SCALE)
    );
    // Each waypoint is put first.
    let names: Vec<_> = logic.waypoints.iter().map(|w| w.name.clone()).collect();
    assert_eq!(&names[10..], [&b"WaveGuide1"[..], b"B", b"A"]);
    let (a, b, c) = (12, 11, 10);
    assert_eq!(logic.waypoints[a].path_labels[1], b"Path");
    // Snapped to the terrain at hand, here the previous map's.
    let first_z = ground_height(Some(&previous), 21.0, 25.0);
    assert_eq!(logic.waypoints[a].location, [21.0, 25.0, first_z]);
    // A is bidirectional, so linked both ways; the second (1, 2) and the
    // link back for (3, 1) already exist.
    assert_eq!(logic.waypoints[a].links, [b]);
    assert_eq!(logic.waypoints[b].links, [a, c]);
    assert_eq!(logic.waypoints[c].links, [a]);
    // At most eight links.
    let hub = logic.waypoint_by_id(10).unwrap();
    assert_eq!(logic.waypoints[hub].links.len(), 8);
    assert_eq!(
        logic.waypoints[hub].links[0],
        logic.waypoint_by_id(11).unwrap()
    );

    let terrain = plane(0);
    logic.new_map(&terrain);
    let z = ground_height(Some(&terrain), 21.0, 25.0);
    assert_eq!(logic.waypoints[a].location[2], z);
    assert!(logic.water_grid_enabled);
    assert_eq!(logic.waypoint_by_name(b"B"), Some(b));
    assert_eq!(logic.waypoint_by_name(b"b"), None);
    assert_eq!(
        logic.closest_waypoint_on_path([45.0, 0.0, 0.0], b"PATH"),
        Some(c)
    );
    assert_eq!(
        logic.closest_waypoint_on_path([0.0, 0.0, 0.0], b"path"),
        Some(a)
    );
    assert_eq!(logic.closest_waypoint_on_path([0.0, 0.0, 0.0], b""), None);
    assert!(logic.is_purpose_of_path(a, b"Path") && !logic.is_purpose_of_path(a, b"path"));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads every stock map's terrain logic, as the first map loaded (so the
/// waypoints are first snapped to no terrain), then runs `newMap`. Reads
/// only.
#[test]
fn loads_the_terrain_logic_of_every_map_in_a_local_installation() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let mut paths = find_archives(Path::new(&game))?;
    if let Some(base) = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL") {
        paths.extend(find_archives(Path::new(&base))?);
    }
    paths.sort();
    paths.dedup();
    let (mut maps, mut waypoints, mut links, mut full, mut water) = (0, 0, 0, 0, 0);
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map") {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let Ok(data) = read_chunk_file(stored) else {
                continue;
            };
            let mut map = new_logical();
            map.load(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut logic = TerrainLogic::load_map(&mut map, &data, None)?;
            assert!(
                logic.waypoints.iter().all(|w| w.location[2] == 0.0),
                "{name}"
            );
            let terrain = WorldHeightMap::load(&data, 1)?;
            logic.new_map(&terrain);
            assert!(logic.map_min_z <= logic.map_max_z, "{name}");
            maps += 1;
            waypoints += logic.waypoints.len();
            links += logic.waypoints.iter().map(|w| w.links.len()).sum::<usize>();
            full += logic
                .waypoints
                .iter()
                .filter(|w| w.links.len() == 8)
                .count();
            water += usize::from(logic.water_grid_enabled);
        }
    }
    eprintln!("{maps} maps: {waypoints} waypoints, {links} links, {full} with 8 links, {water} with a water grid");
    assert_eq!(maps, 171);
    assert_eq!((waypoints, links, full, water), (27_285, 18_195, 4, 3));
    Ok(())
}
