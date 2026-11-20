use oxide_hour_formats::big::Archive;
use oxide_hour_formats::vfs::find_archives;
use oxide_hour_formats::w3d::{self, Pivot, SubObject};
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

/// A chunk: its id, its size (top bit set if `sub`), its data.
fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
    let mut out = id.to_le_bytes().to_vec();
    out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
    out.extend(data);
    out
}

fn name(s: &str, len: usize) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.resize(len, 0);
    out
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn pivot(n: &str, parent: u32, t: [f32; 3], q: [f32; 4]) -> Vec<u8> {
    let mut out = name(n, 16);
    out.extend(parent.to_le_bytes());
    out.extend(floats(&t));
    out.extend(floats(&[0.0; 3]));
    out.extend(floats(&q));
    out
}

fn hierarchy(version: u32, pivots: &[Vec<u8>]) -> Vec<u8> {
    let mut header = version.to_le_bytes().to_vec();
    header.extend(name("TREE", 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut body = chunk(0x101, false, &header);
    body.extend(chunk(0x102, false, &pivots.concat()));
    chunk(0x100, true, &body)
}

#[test]
fn reads_a_hierarchy_and_an_hlod_skipping_other_chunks() {
    let q = [0.0, 0.0, 0.5f32.sqrt(), 0.5f32.sqrt()];
    let mut file = chunk(0x0, true, &chunk(0x1f, false, &[1, 2, 3]));
    file.extend(hierarchy(
        4 << 16 | 1,
        &[
            pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3], [0.0, 0.0, 0.0, 1.0]),
            pivot("SPAWNPOINT01", 0, [1.0, 2.0, 3.0], q),
        ],
    ));
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(1u32.to_le_bytes());
    header.extend(name("MODEL", 16));
    header.extend(name("TREE", 16));
    let mut array = chunk(0x703, false, &[1, 0, 0, 0, 0, 0, 0x80, 0x7f]);
    let mut sub = 1u32.to_le_bytes().to_vec();
    sub.extend(name("MODEL.MESH", 32));
    array.extend(chunk(0x704, false, &sub));
    let mut hlod = chunk(0x701, false, &header);
    hlod.extend(chunk(0x702, true, &array));
    file.extend(chunk(0x700, true, &hlod));

    let read = w3d::read(&file).unwrap();
    let hierarchies: Vec<_> = read.hierarchies().collect();
    let hlods: Vec<_> = read.hlods().collect();
    assert_eq!(hierarchies.len(), 1);
    assert_eq!(hierarchies[0].name, b"TREE");
    assert_eq!(
        hierarchies[0].pivots[1],
        Pivot {
            name: b"SPAWNPOINT01".to_vec(),
            parent: Some(0),
            translation: [1.0, 2.0, 3.0],
            rotation: q,
        }
    );
    assert_eq!(hlods[0].name, b"MODEL");
    assert_eq!(hlods[0].hierarchy_name, b"TREE");
    assert_eq!(
        hlods[0].lods,
        vec![vec![SubObject {
            bone_index: 1,
            name: b"MODEL.MESH".to_vec()
        }]]
    );
}

#[test]
fn adds_a_root_pivot_to_an_old_hierarchy() {
    // Before 3.0 the file has no root; its first pivot's parent, -1,
    // becomes the added root.
    let file = hierarchy(
        2 << 16,
        &[pivot("A", u32::MAX, [1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])],
    );
    let read = w3d::read(&file).unwrap();
    let pivots = &read.hierarchies().next().unwrap().pivots;
    assert_eq!(pivots.len(), 2);
    assert_eq!(pivots[0].name, b"RootTransform");
    assert_eq!((pivots[0].parent, pivots[1].parent), (None, Some(0)));
}

/// A `W3dAnimChannelStruct` and its values.
fn channel(first: u16, last: u16, len: u16, kind: u16, pivot: u16, values: &[f32]) -> Vec<u8> {
    let mut data = Vec::new();
    for v in [first, last, len, kind, pivot, 0] {
        data.extend(v.to_le_bytes());
    }
    for v in values {
        data.extend(v.to_le_bytes());
    }
    chunk(0x202, false, &data)
}

#[test]
fn reads_a_raw_animation_as_the_chunk_reader_does() {
    let mut header = 0x0004_0001u32.to_le_bytes().to_vec();
    header.extend(name("WAVE", 16));
    header.extend(name("TREE", 16));
    header.extend(3u32.to_le_bytes());
    header.extend(15u32.to_le_bytes());
    let mut anim = chunk(0x201, false, &header);
    // Extra data an exporter left is ignored.
    anim.extend(channel(1, 2, 1, 0, 1, &[5.0, 6.0, 7.0]));
    let mut bits = Vec::new();
    for v in [0u16, 2, 0, 1] {
        bits.extend(v.to_le_bytes());
    }
    bits.extend([1, 0b101]);
    anim.extend(chunk(0x203, false, &bits));
    // Four stray bytes make a junk header whose size runs past the file:
    // the reads end there, the channels so far kept.
    anim.extend([0xa8, 0x71, 0xbe, 0x02, 0x02, 0x00, 0x00, 0x30]);
    anim.extend(channel(0, 0, 4, 6, 1, &[0.0, 0.0, 0.0, 1.0]));
    let mut file = chunk(0x200, true, &anim);
    file.extend(chunk(0x100, true, &[]));
    let read = w3d::read(&file).unwrap();
    assert_eq!(read.items.len(), 1);
    let w3d::Item::RawAnimation(anim) = &read.items[0] else {
        panic!("not an animation");
    };
    assert_eq!(anim.full_name(), b"TREE.WAVE");
    assert_eq!((anim.num_frames, anim.frame_rate), (3, 15));
    assert_eq!(
        anim.channels,
        [w3d::MotionChannel {
            first_frame: 1,
            last_frame: 2,
            vector_len: 1,
            kind: 0,
            pivot: 1,
            data: vec![5.0, 6.0],
        }]
    );
    // One short of its frames fails.
    let mut bad = chunk(0x201, false, &header);
    bad.extend(channel(0, 3, 4, 6, 1, &[0.0; 12]));
    assert!(w3d::read(&chunk(0x200, true, &bad)).is_err());
}

#[test]
fn ends_at_a_truncated_chunk() {
    let mut file = hierarchy(4 << 16, &[pivot("A", u32::MAX, [0.0; 3], [0.0; 4])]);
    file.pop();
    // At the top level the file just ends; inside a hierarchy it is an
    // error.
    assert_eq!(w3d::read(&file).unwrap(), w3d::W3dFile::default());
    assert_eq!(w3d::read(&[1, 2, 3]).unwrap(), w3d::W3dFile::default());
    let body = &file[8..];
    assert!(w3d::read_hierarchy(body).is_err());
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Every `.w3d` in the installed archives reads, and every HLod's
/// hierarchy is one of theirs. Reads only.
#[test]
fn reads_every_w3d_file_in_a_local_installation() -> io::Result<()> {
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
    let (mut files, mut hlods, mut pivots, mut raw, mut other) = (0, 0, 0, 0, 0);
    let (mut raw_chunks, mut meshes, mut vertices) = (0, 0, 0);
    let mut trees = BTreeSet::new();
    let mut wanted = BTreeSet::new();
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".w3d") {
                continue;
            }
            let mut data = Vec::new();
            archive.copy_stored(index, &mut data)?;
            let file =
                w3d::read(&data).map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
            files += 1;
            raw_chunks += w3d::chunks(&data)
                .map_while(Result::ok)
                .filter(|c| c.id == w3d::W3D_CHUNK_ANIMATION)
                .count();
            for item in &file.items {
                match item {
                    w3d::Item::Hierarchy(tree) => {
                        pivots += tree.pivots.len();
                        trees.insert(tree.name.to_ascii_uppercase());
                    }
                    w3d::Item::HLod(hlod) => {
                        hlods += 1;
                        if !hlod.hierarchy_name.is_empty() {
                            wanted.insert(hlod.hierarchy_name.to_ascii_uppercase());
                        }
                    }
                    w3d::Item::RawAnimation(_) => raw += 1,
                    w3d::Item::OtherAnimation(_) => other += 1,
                    w3d::Item::Mesh(mesh) => {
                        meshes += 1;
                        vertices += mesh.vertices.len();
                    }
                }
            }
        }
    }
    let missing: Vec<_> = wanted
        .difference(&trees)
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .collect();
    println!(
        "{files} W3D files: {} hierarchies, {pivots} pivots, {hlods} HLods, {raw} raw and \
         {other} other animations ({raw_chunks} raw read), {meshes} meshes with {vertices} \
         vertices; missing trees {missing:?}",
        trees.len()
    );
    assert_eq!((raw_chunks, raw, other), (4117, 4117, 21));
    assert_eq!(
        (files, trees.len(), pivots, hlods),
        (9000, 6461, 136_318, 6597)
    );
    assert_eq!((meshes, vertices), (71_487, 3_653_899));
    assert!(missing.is_empty());
    Ok(())
}

#[test]
fn reads_meshes_names_and_vertices() {
    let header = |mesh: &str, container: &str, vertices: u32| {
        let mut out = vec![0; 8];
        out.extend(name(mesh, 16));
        out.extend(name(container, 16));
        out.extend(2u32.to_le_bytes());
        out.extend(vertices.to_le_bytes());
        out.resize(116, 0);
        out
    };
    let mut file = Vec::new();
    let mut mesh = chunk(0x1f, false, &header("BRIDGE_LEFT", "MODEL", 2));
    mesh.extend(chunk(0x2, false, &floats(&[1.0, 2.0, 3.0, -4.0, 5.0, 6.5])));
    file.extend(chunk(0x0, true, &mesh));
    // No container: the mesh's own name. No vertices: none.
    file.extend(chunk(
        0x0,
        true,
        &chunk(0x1f, false, &header("SOLO", "", 0)),
    ));
    // Short vertices, or no header, fail to load.
    let mut short = chunk(0x1f, false, &header("SHORT", "", 2));
    short.extend(chunk(0x2, false, &floats(&[1.0, 2.0, 3.0])));
    file.extend(chunk(0x0, true, &short));
    file.extend(chunk(
        0x0,
        true,
        &chunk(0x2, false, &floats(&[1.0, 2.0, 3.0])),
    ));

    let read = w3d::read(&file).unwrap();
    assert_eq!(
        read.items,
        [
            w3d::Item::Mesh(w3d::Mesh {
                name: b"MODEL.BRIDGE_LEFT".to_vec(),
                vertices: vec![[1.0, 2.0, 3.0], [-4.0, 5.0, 6.5]],
            }),
            w3d::Item::Mesh(w3d::Mesh {
                name: b"SOLO".to_vec(),
                vertices: vec![],
            }),
        ]
    );
}
