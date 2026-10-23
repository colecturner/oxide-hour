use iron_dunes_core::dict::DictValue;
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::big::Archive;
use iron_dunes_formats::chunk::ChunkInput;
use iron_dunes_formats::compression::read_chunk_file;
use iron_dunes_formats::vfs::find_archives;
use iron_dunes_map::logical::{
    parse_objects_chunk, parse_polygon_triggers_chunk, parse_size_only_chunk,
    parse_waypoints_chunk, parse_world_dict_chunk, LogicalMap,
};
use iron_dunes_map::map_object::{normalize_angle, MO_LIGHT, MO_SCORCH, MO_WAYPOINT};
use iron_dunes_map::script::ScriptTemplateKeys;
use std::f32::consts::PI;
use std::io;
use std::path::Path;

const LABELS: &[(&str, u32)] = &[
    ("ObjectsList", 1),
    ("Object", 2),
    ("PolygonTriggers", 3),
    ("WaypointsList", 4),
    ("waypointID", 5),
    ("lightHeightAboveTerrain", 6),
    ("scorchType", 7),
    ("objectName", 8),
];

fn contents() -> Vec<u8> {
    let mut out = b"CkMp".to_vec();
    out.extend((LABELS.len() as i32).to_le_bytes());
    for (label, id) in LABELS {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
        out.extend(id.to_le_bytes());
    }
    out
}

fn chunk(id: u32, version: u16, data: &[u8]) -> Vec<u8> {
    let mut out = id.to_le_bytes().to_vec();
    out.extend(version.to_le_bytes());
    out.extend((data.len() as i32).to_le_bytes());
    out.extend(data);
    out
}

#[derive(Default)]
struct Body(Vec<u8>);

impl Body {
    fn int(&mut self, value: i32) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn real(&mut self, value: f32) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn byte(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }
    fn string(&mut self, value: &str) -> &mut Self {
        self.0.extend((value.len() as u16).to_le_bytes());
        self.0.extend(value.as_bytes());
        self
    }
}

/// An object chunk with one dictionary pair (label id, type, value).
fn object(
    version: u16,
    z: f32,
    angle: f32,
    name: &str,
    pair: Option<(i32, i32, &[u8])>,
) -> Vec<u8> {
    let mut body = Body::default();
    body.real(1.0)
        .real(2.0)
        .real(z)
        .real(angle)
        .int(0x10)
        .string(name);
    if version >= 2 {
        match pair {
            Some((label, kind, value)) => {
                body.0.extend(1u16.to_le_bytes());
                body.int((label << 8) | kind);
                body.0.extend(value);
            }
            None => body.0.extend(0u16.to_le_bytes()),
        }
    }
    chunk(2, version, &body.0)
}

fn logic_pass(data: &[u8]) -> io::Result<LogicalMap> {
    let mut file = ChunkInput::new(data)?;
    file.register_parser(b"HeightMapData", b"", parse_size_only_chunk);
    file.register_parser(b"WorldInfo", b"", parse_world_dict_chunk);
    file.register_parser(b"ObjectsList", b"", parse_objects_chunk);
    file.register_parser(b"PolygonTriggers", b"", parse_polygon_triggers_chunk);
    // No scripts are read, so the templates are keyed apart to leave the
    // map's keys to its own chunks.
    let templates = ScriptTemplateKeys::new(&mut NameKeyGenerator::default());
    let mut map = LogicalMap::new(NameKeyGenerator::default(), templates);
    assert!(file.parse(&mut map)?);
    Ok(map)
}

#[test]
fn objects_follow_the_original() {
    let objects = [
        object(3, 5.0, 3.0 * PI, "Tree", Some((5, 1, &7i32.to_le_bytes()))),
        object(3, 5.0, 0.5, "Light", Some((6, 2, &1.0f32.to_le_bytes()))),
        // A scorch type that is not an int is not a scorch.
        object(3, 5.0, 0.0, "Scorch", Some((7, 2, &1.0f32.to_le_bytes()))),
        object(3, 5.0, 0.0, "Mark", Some((7, 1, &2i32.to_le_bytes()))),
        // Out of the height range: dropped.
        object(3, 1594.0, 0.0, "High", None),
        object(3, -1000.5, 0.0, "Low", None),
        // Version 2 discards the height, version 1 also the dictionary.
        object(2, 5000.0, -PI, "Old", Some((8, 3, b"\x01\x00a"))),
        object(1, 1.0, 0.0, "Older", None),
        // An Object chunk outside ObjectsList is not read.
    ]
    .concat();
    let data = [
        contents(),
        chunk(1, 3, &objects),
        object(3, 0.0, 0.0, "Outside", None),
    ]
    .concat();
    let map = logic_pass(&data).unwrap();
    let names: Vec<_> = map
        .objects
        .iter()
        .map(|o| String::from_utf8_lossy(&o.name).into_owned())
        .collect();
    assert_eq!(names, ["Tree", "Light", "Scorch", "Mark", "Old", "Older"]);
    let tree = &map.objects[0];
    assert_eq!((tree.location, tree.flags), ([1.0, 2.0, 5.0], 0x10));
    assert!((tree.angle - PI).abs() < 1e-5 && tree.angle <= PI);
    assert_eq!(tree.runtime_flags, MO_WAYPOINT);
    assert!(tree.is_waypoint());
    assert_eq!(map.objects[1].runtime_flags, MO_LIGHT);
    assert_eq!(map.objects[2].runtime_flags, 0);
    assert_eq!(map.objects[3].runtime_flags, MO_SCORCH);
    let old = &map.objects[4];
    assert_eq!((old.location[2], old.angle), (0.0, PI));
    let object_name = map.name_keys.key_to_name(1).unwrap();
    assert_eq!(object_name, b"waypointID");
    assert!(
        matches!(old.properties.iter().next(), Some((_, DictValue::AsciiString(a))) if a == b"a")
    );
    assert!(map.objects[5].properties.is_empty());
    // The three static keys are keyed by the first object kept, after its
    // dictionary.
    let keys: Vec<_> = (1..map.name_keys.next_id())
        .map(|k| String::from_utf8_lossy(map.name_keys.key_to_name(k).unwrap()).into_owned())
        .collect();
    assert_eq!(
        keys,
        [
            "waypointID",
            "lightHeightAboveTerrain",
            "scorchType",
            "objectName"
        ]
    );
}

#[test]
fn angles_normalize_like_the_original() {
    assert_eq!(normalize_angle(f32::NAN).unwrap(), 0.0);
    assert_eq!(normalize_angle(-PI).unwrap(), -PI + 2.0 * PI);
    assert_eq!(normalize_angle(0.25).unwrap(), 0.25);
    // The original never finishes these.
    assert!(normalize_angle(f32::INFINITY).is_err());
    assert!(normalize_angle(1e30).is_err());
}

#[test]
fn polygon_triggers_follow_the_original() {
    let mut body = Body::default();
    body.int(3);
    // Version 4: name, layer, id, water, river, river start, points.
    body.string("Area")
        .string("Layer")
        .int(9)
        .byte(1)
        .byte(0)
        .int(0)
        .int(2);
    body.int(1).int(2).int(3).int(4).int(5).int(6);
    // One point: read, then dropped.
    body.string("Dot")
        .string("")
        .int(20)
        .byte(0)
        .byte(1)
        .int(3)
        .int(1)
        .int(0)
        .int(0)
        .int(0);
    body.string("River")
        .string("")
        .int(4)
        .byte(0)
        .byte(1)
        .int(1)
        .int(3);
    body.int(0)
        .int(0)
        .int(0)
        .int(1)
        .int(1)
        .int(1)
        .int(2)
        .int(2)
        .int(2);
    let data = [contents(), chunk(3, 4, &body.0)].concat();
    let map = logic_pass(&data).unwrap();
    let triggers = &map.polygon_triggers;
    assert_eq!(triggers.triggers.len(), 2);
    let area = &triggers.triggers[0];
    assert_eq!(
        (area.trigger_name.as_slice(), area.layer_name.as_slice()),
        (b"Area".as_slice(), b"Layer".as_slice())
    );
    assert_eq!(
        (area.trigger_id, area.is_water_area, area.is_river),
        (9, true, false)
    );
    assert_eq!(area.points, [[1, 2, 3], [4, 5, 6]]);
    let river = &triggers.triggers[1];
    assert_eq!(
        (river.is_river, river.river_start, river.points.len()),
        (true, 1, 3)
    );
    // The dropped trigger's id still counts.
    assert_eq!(triggers.next_id, 21);

    // Version 1 has no water flag and gets a water area with the largest
    // id, which then counts one more.
    let mut body = Body::default();
    body.int(1)
        .string("A")
        .int(5)
        .int(2)
        .int(0)
        .int(0)
        .int(0)
        .int(1)
        .int(1)
        .int(1);
    let data = [contents(), chunk(3, 1, &body.0)].concat();
    let map = logic_pass(&data).unwrap();
    let triggers = &map.polygon_triggers;
    assert_eq!(triggers.triggers.len(), 2);
    let water = &triggers.triggers[1];
    assert_eq!(
        (
            water.trigger_id,
            water.is_water_area,
            water.trigger_name.len()
        ),
        (5, true, 0)
    );
    assert_eq!(
        water.points,
        [
            [-300, -300, 7],
            [300, -300, 7],
            [300, 300, 7],
            [-300, 300, 7]
        ]
    );
    assert_eq!(triggers.next_id, 7);
}

#[test]
fn waypoint_links_are_read_in_order() {
    let mut body = Body::default();
    body.int(2).int(1).int(2).int(2).int(3);
    let data = [contents(), chunk(4, 1, &body.0)].concat();
    let mut file = ChunkInput::new(&data).unwrap();
    file.register_parser(b"WaypointsList", b"", parse_waypoints_chunk);
    let mut links = Vec::new();
    assert!(file.parse(&mut links).unwrap());
    assert_eq!(links, [(1, 2), (2, 3)]);
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Runs the logic pass (without sides) and the waypoint pass over every
/// stock map. Reads only.
#[test]
fn reads_the_objects_and_triggers_of_every_map_in_a_local_installation() -> io::Result<()> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let mut paths = find_archives(Path::new(&game))?;
    if let Some(base) = std::env::var_os("IRON_DUNES_BASE_INSTALL") {
        paths.extend(find_archives(Path::new(&base))?);
    }
    paths.sort();
    paths.dedup();
    let (mut maps, mut objects, mut waypoints, mut triggers, mut links) = (0, 0, 0, 0, 0);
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
            let map = logic_pass(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(map.height_map.width > 0, "{name}");
            assert!(map.world_info.is_some(), "{name}");
            objects += map.objects.len();
            waypoints += map.objects.iter().filter(|o| o.is_waypoint()).count();
            triggers += map.polygon_triggers.triggers.len();
            let mut file = ChunkInput::new(&data)?;
            file.register_parser(b"WaypointsList", b"", parse_waypoints_chunk);
            let mut found = Vec::new();
            assert!(file.parse(&mut found)?, "{name}");
            links += found.len();
            maps += 1;
        }
    }
    eprintln!(
        "{maps} maps: {objects} objects, {waypoints} waypoints, {triggers} triggers, {links} links"
    );
    assert_eq!(maps, 170);
    assert_eq!(
        (objects, waypoints, triggers, links),
        (301_786, 27_273, 2_480, 18_078)
    );
    Ok(())
}
