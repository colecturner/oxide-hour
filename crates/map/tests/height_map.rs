use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::chunk::{ChunkInfo, ChunkInput};
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::vfs::find_archives;
use oxide_hour_map::height_map::{
    parse_size_only, parse_world_info, WorldHeightMap, FLAG_VAL, FLIPPED_MASK,
};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

const LABELS: &[(&str, u32)] = &[
    ("HeightMapData", 1),
    ("BlendTileData", 2),
    ("GlobalLighting", 3),
    ("WorldInfo", 4),
    ("weather", 5),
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
    fn bytes(&mut self, values: &[u8]) -> &mut Self {
        self.0.extend(values);
        self
    }
    fn shorts(&mut self, values: &[i16]) -> &mut Self {
        for value in values {
            self.0.extend(value.to_le_bytes());
        }
        self
    }
    fn string(&mut self, value: &str) -> &mut Self {
        self.0.extend((value.len() as u16).to_le_bytes());
        self.0.extend(value.as_bytes());
        self
    }
}

/// A 3x2 height map: border 0 and one boundary.
fn heights(version: u16, values: &[u8]) -> Vec<u8> {
    let mut body = Body::default();
    body.int(3).int(2);
    if version >= 3 {
        body.int(0);
    }
    if version >= 4 {
        body.int(1).int(3).int(2);
    }
    body.int(values.len() as i32).bytes(values);
    chunk(1, version, &body.0)
}

/// Blend tiles for the 3x2 map: two blend tiles and two cliff infos.
fn blend(version: u16) -> Vec<u8> {
    let mut body = Body::default();
    body.int(6)
        .shorts(&[1, 2, 3, 4, 5, 6])
        .shorts(&[0, 1, 2, -1, 1, 0]);
    if version >= 6 {
        body.shorts(&[1, 1, 1, 1, 1, 1]);
    }
    if version >= 5 {
        body.shorts(&[1, 0, 2, 1, 0, 0]);
    }
    if version == 7 {
        // (3 + 1) / 8 = 0 bytes a row.
    } else if version >= 8 {
        body.bytes(&[0b101, 0b010]);
    }
    body.int(16).int(2);
    if version >= 5 {
        body.int(2);
    }
    body.int(1).int(0).int(16).int(4).int(0).string("TEDesert1");
    if version >= 4 {
        body.int(4).int(1).int(0).int(4).int(2).string("Edge");
    }
    body.int(7).bytes(&[1, 0, 1, 0, 0b11]);
    if version >= 3 {
        body.bytes(&[1]);
    }
    if version >= 4 {
        body.int(-1);
    }
    body.int(FLAG_VAL);
    if version >= 5 {
        body.int(0x10005);
        for i in 0..8 {
            body.real(i as f32);
        }
        body.bytes(&[1, 0]);
    }
    chunk(2, version, &body.0)
}

fn lighting(version: u16, shadow: bool) -> Vec<u8> {
    let mut body = Body::default();
    body.int(2);
    let mut next = 0.0;
    let mut light = |body: &mut Body| {
        for _ in 0..9 {
            next += 1.0;
            body.real(next);
        }
    };
    for _ in 0..4 {
        light(&mut body);
        light(&mut body);
        if version >= 2 {
            light(&mut body);
            light(&mut body);
        }
        if version >= 3 {
            light(&mut body);
            light(&mut body);
        }
    }
    if shadow {
        body.int(0x7f00_0000);
    }
    chunk(3, version, &body.0)
}

#[test]
fn terrain_chunks_follow_the_original() {
    let data = [
        contents(),
        heights(4, &[0, 16, 32, 0, 16, 32]),
        blend(8),
        lighting(3, true),
    ]
    .concat();
    let map = WorldHeightMap::load(&data, 1).unwrap();
    assert_eq!((map.width, map.height, map.border_size), (3, 2, 0));
    assert_eq!(map.boundaries, [(3, 2)]);
    assert_eq!(map.data, [0, 16, 32, 0, 16, 32]);
    assert_eq!(map.tile_ndxes, [1, 2, 3, 4, 5, 6]);
    // Indexes outside the counts read are replaced with 0.
    assert_eq!(map.blend_tile_ndxes, [0, 1, 0, 0, 1, 0]);
    assert_eq!(map.extra_blend_tile_ndxes, [1; 6]);
    assert_eq!(map.cliff_info_ndxes, [1, 0, 0, 1, 0, 0]);
    assert_eq!(
        (map.flip_state_width, map.cell_cliff_state.clone()),
        (1, vec![0b101, 0b010])
    );
    assert!(map.get_cliff_state(0, 0) && !map.get_cliff_state(1, 0) && map.get_cliff_state(1, 1));
    assert!(!map.get_cliff_state(3, 0));
    assert_eq!(
        (
            map.num_bitmap_tiles,
            map.num_blended_tiles,
            map.num_cliff_info
        ),
        (16, 2, 2)
    );
    assert_eq!(map.texture_classes.len(), 1);
    let class = &map.texture_classes[0];
    assert_eq!(
        (
            class.global_texture_class,
            class.first_tile,
            class.num_tiles,
            class.width
        ),
        (-1, 0, 16, 4)
    );
    assert_eq!(class.name, b"TEDesert1");
    assert_eq!(
        (
            map.num_edge_tiles,
            map.edge_texture_classes[0].name.as_slice()
        ),
        (4, b"Edge".as_slice())
    );
    assert_eq!(map.blended_tiles.len(), 2);
    let tile = &map.blended_tiles[1];
    assert_eq!(
        (
            tile.blend_ndx,
            tile.horiz,
            tile.inverted,
            tile.long_diagonal,
            tile.custom_blend_edge_class
        ),
        (7, 1, 0b11, 1, -1)
    );
    let cliff = &map.cliff_info[1];
    assert_eq!(
        (cliff.tile_index, cliff.uv[7], cliff.flip, cliff.mutant),
        (5, 7.0, true, false)
    );
    let lighting = map.lighting.as_ref().unwrap();
    assert_eq!(lighting.time_of_day, 2);
    // Morning: terrain light 0, object light 0, object lights 1-2, then
    // terrain lights 1-2.
    assert_eq!(lighting.terrain_lighting[0][0].ambient, [1.0, 2.0, 3.0]);
    assert_eq!(
        lighting.terrain_objects_lighting[0][0].light_pos,
        [16.0, 17.0, 18.0]
    );
    assert_eq!(lighting.terrain_objects_lighting[0][2].ambient[0], 28.0);
    assert_eq!(lighting.terrain_lighting[0][1].ambient[0], 37.0);
    assert_eq!(lighting.terrain_lighting[1][0].ambient[0], 55.0);
    assert_eq!(lighting.shadow_color, Some(0x7f00_0000));

    // Without 3-way blends the extra layer and forced flips are cleared.
    let map = WorldHeightMap::load(&data, 0).unwrap();
    assert_eq!(map.extra_blend_tile_ndxes, [0; 6]);
    assert_eq!(map.blended_tiles[1].inverted, 0b11 & !FLIPPED_MASK);
}

#[test]
fn older_versions_follow_the_original() {
    // Version 7 saved its cliff rows (width + 1) / 8 bytes wide; before
    // that, cliff flags come from the heights: a cell is a cliff when its
    // corners span more than 9.8 (16 height units is 10).
    let data = [contents(), heights(4, &[0, 16, 15, 0, 15, 15]), blend(7)].concat();
    let map = WorldHeightMap::load(&data, 1).unwrap();
    assert_eq!(map.cell_cliff_state, [0, 0]);
    let data = [contents(), heights(4, &[0, 16, 15, 0, 15, 15]), blend(6)].concat();
    let map = WorldHeightMap::load(&data, 1).unwrap();
    assert_eq!(map.cell_cliff_state, [0b01, 0]);
    // Version 4 blend tiles: no cliff infos, so their indexes are 0, and
    // no extra layer.
    let data = [
        contents(),
        heights(3, &[0; 6]),
        blend(4),
        lighting(1, false),
    ]
    .concat();
    let map = WorldHeightMap::load(&data, 1).unwrap();
    assert_eq!(map.boundaries, [(3, 2)]);
    assert_eq!((map.num_cliff_info, map.cliff_info.len()), (1, 1));
    assert_eq!(map.cliff_info_ndxes, [0; 6]);
    assert_eq!(map.extra_blend_tile_ndxes, [0; 6]);
    let lighting = map.lighting.unwrap();
    assert_eq!(lighting.shadow_color, None);
    // Lights not in the file keep the placeholder.
    assert_eq!(lighting.terrain_lighting[0][1].light_pos, [0.0, 0.0, -1.0]);
    assert_eq!(
        lighting.terrain_objects_lighting[3][0].light_pos,
        [70.0, 71.0, 72.0]
    );
    // Version 3 has no custom edge class: it reads as -1.
    let data = [contents(), heights(3, &[0; 6]), blend(3)].concat();
    let map = WorldHeightMap::load(&data, 1).unwrap();
    assert_eq!(map.blended_tiles[1].custom_blend_edge_class, -1);
    assert!(map.edge_texture_classes.is_empty());

    // Version 1 heights are resampled in place; only the logical pass
    // halves the size.
    let values = [1, 2, 3, 4, 5, 6];
    let data = [contents(), heights(1, &values), blend(2)].concat();
    let map = WorldHeightMap::load(&data, 1).unwrap();
    assert_eq!(
        (map.width, map.height, map.data.clone()),
        (3, 2, vec![1, 3, 3, 4, 5, 6])
    );
    let mut file = ChunkInput::new(&data).unwrap();
    file.register_parser(b"HeightMapData", b"", parse_size_only);
    let mut map = WorldHeightMap::default();
    assert!(file.parse(&mut map).unwrap());
    assert_eq!((map.width, map.height, map.border_size), (2, 1, 0));
}

#[test]
fn terrain_errors_follow_the_original() {
    let error = |data: &[u8]| WorldHeightMap::load(data, 1).err().map(|e| e.kind());
    // Heights must fill the map.
    assert_eq!(
        error(&[contents(), heights(4, &[0; 5])].concat()),
        Some(io::ErrorKind::InvalidData)
    );
    // Blend tiles must match the heights.
    assert_eq!(
        error(&[contents(), blend(8), heights(4, &[0; 6])].concat()),
        Some(io::ErrorKind::InvalidData)
    );
    // Each blend tile ends with FLAG_VAL.
    let mut bad = blend(8);
    let at = bad
        .windows(4)
        .position(|w| w == FLAG_VAL.to_le_bytes())
        .unwrap();
    bad[at] = 1;
    assert_eq!(
        error(&[contents(), heights(4, &[0; 6]), bad].concat()),
        Some(io::ErrorKind::InvalidData)
    );
    // Heights without blend tiles crash the original.
    assert_eq!(
        error(&[contents(), heights(4, &[0; 6])].concat()),
        Some(io::ErrorKind::InvalidData)
    );
    // A file without a table of contents does not parse.
    assert_eq!(
        error(&heights(4, &[0; 6])),
        Some(io::ErrorKind::InvalidData)
    );
}

fn world_info(
    file: &mut ChunkInput<'_, (NameKeyGenerator, Vec<Option<i32>>)>,
    _: &ChunkInfo,
    state: &mut (NameKeyGenerator, Vec<Option<i32>>),
) -> io::Result<bool> {
    let info = parse_world_info(file, &mut state.0)?;
    state.1.push(info.weather);
    Ok(true)
}

#[test]
fn world_info_reads_the_dictionary_and_weather() {
    let mut body = Body::default();
    body.bytes(&1u16.to_le_bytes()).int((5 << 8) | 1).int(1);
    let data = [contents(), chunk(4, 1, &body.0)].concat();
    let mut file = ChunkInput::new(&data).unwrap();
    file.register_parser(b"WorldInfo", b"", world_info);
    let mut state = (NameKeyGenerator::default(), Vec::new());
    assert!(file.parse(&mut state).unwrap());
    assert_eq!(state.1, [Some(1)]);
    // A weather that is not an int is ignored.
    let mut body = Body::default();
    body.bytes(&1u16.to_le_bytes()).int((5 << 8) | 2).real(1.0);
    let data = [contents(), chunk(4, 1, &body.0)].concat();
    let mut file = ChunkInput::new(&data).unwrap();
    file.register_parser(b"WorldInfo", b"", world_info);
    assert!(file.parse(&mut state).unwrap());
    assert_eq!(state.1[1], None);
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the terrain of every stock map, and its world info. Reads only.
#[test]
fn loads_the_terrain_of_every_map_in_a_local_installation() -> io::Result<()> {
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
    let (mut maps, mut sizes, mut weather) = (0, BTreeMap::new(), BTreeMap::new());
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
            let map = WorldHeightMap::load(&data, 1).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(map.width > 0 && map.height > 0, "{name}");
            assert_eq!(map.data.len(), (map.width * map.height) as usize, "{name}");
            assert!(!map.boundaries.is_empty(), "{name}");
            assert!(!map.texture_classes.is_empty(), "{name}");
            assert!(map.lighting.is_some(), "{name}");
            *sizes.entry((map.width, map.height)).or_insert(0) += 1;

            let mut file = ChunkInput::new(&data)?;
            file.register_parser(b"WorldInfo", b"", world_info);
            let mut state = (NameKeyGenerator::default(), Vec::new());
            assert!(file.parse(&mut state)?, "{name}");
            assert_eq!(state.1.len(), 1, "{name}");
            *weather.entry(state.1[0]).or_insert(0) += 1;
            maps += 1;
        }
    }
    eprintln!(
        "loaded {maps} maps; weather {weather:?}; {} sizes",
        sizes.len()
    );
    assert_eq!(maps, 171);
    Ok(())
}
