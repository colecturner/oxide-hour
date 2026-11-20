use oxide_hour_core::dict::DictValue;
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::chunk::{ChunkInfo, ChunkInput};
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::vfs::find_archives;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

/// A table of contents as `DataChunkTableOfContents::write` lays it out.
fn contents(labels: &[(&str, u32)]) -> Vec<u8> {
    let mut out = b"CkMp".to_vec();
    out.extend((labels.len() as i32).to_le_bytes());
    for (label, id) in labels {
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

const LABELS: &[(&str, u32)] = &[("Outer", 1), ("Inner", 2), ("Other", 3), ("Key", 4)];

/// What the parsers saw, in order.
type Log = Vec<(String, String, u16, i32, Vec<i32>)>;

fn record(file: &mut ChunkInput<'_, Log>, info: &ChunkInfo, log: &mut Log) -> io::Result<bool> {
    let mut values = Vec::new();
    while file.chunk_data_size_left() >= 4 && info.label != b"Outer" {
        values.push(file.read_int()?);
    }
    log.push((
        String::from_utf8_lossy(&info.label).into_owned(),
        String::from_utf8_lossy(&info.parent_label).into_owned(),
        info.version,
        info.data_size,
        values,
    ));
    if info.label == b"Outer" {
        return file.parse(log);
    }
    Ok(true)
}

fn stop(_: &mut ChunkInput<'_, Log>, _: &ChunkInfo, _: &mut Log) -> io::Result<bool> {
    Ok(false)
}

#[test]
fn parsers_match_label_and_parent_and_later_ones_win() {
    let inner = [chunk(2, 7, &5i32.to_le_bytes()), chunk(3, 1, &[1, 2, 3])].concat();
    let data = [
        contents(LABELS),
        chunk(1, 2, &inner),
        chunk(2, 9, &[6, 0, 0, 0, 7, 0, 0, 0]),
        chunk(3, 1, &[]),
        chunk(99, 1, &[0; 3]),
        chunk(3, 1, &[0]),
    ]
    .concat();
    let mut file = ChunkInput::new(&data).unwrap();
    assert!(file.is_valid_file_type());
    assert_eq!(file.contents().next_id, 5);
    file.register_parser(b"Outer", b"", record);
    file.register_parser(b"Inner", b"Outer", record);
    file.register_parser(b"Inner", b"", stop);
    file.register_parser(b"Inner", b"", record);
    let mut log = Log::new();
    assert!(file.parse(&mut log).unwrap());
    let entry = |label: &str, parent: &str, version, size, values: &[i32]| {
        (label.into(), parent.into(), version, size, values.to_vec())
    };
    // `Other` has no parser and is skipped, in and out of `Outer`; the
    // unknown id has an empty label.
    assert_eq!(
        log,
        [
            entry("Outer", "", 2, 27, &[]),
            entry("Inner", "Outer", 7, 4, &[5]),
            entry("Inner", "", 9, 8, &[6, 7]),
        ]
    );
    assert!(file.at_end_of_file());
    assert_eq!(file.depth(), 0);

    // A parser returning false stops the parse.
    let mut file = ChunkInput::new(&data).unwrap();
    file.register_parser(b"Outer", b"", stop);
    assert!(!file.parse(&mut Log::new()).unwrap());
    // `reset` returns to the first chunk.
    file.reset();
    assert_eq!(file.open_data_chunk(), (b"Outer".to_vec(), 2));
}

#[test]
fn the_table_of_contents_follows_the_original() {
    // Without the tag nothing parses, as with legacy files.
    let data = chunk(1, 1, &[]);
    let mut file = ChunkInput::<Log>::new(&data).unwrap();
    assert!(!file.is_valid_file_type());
    assert!(!file.parse(&mut Log::new()).unwrap());
    // An empty table, or one with no data after it, is not open either.
    let data = [contents(&[]), chunk(1, 1, &[])].concat();
    assert!(!ChunkInput::<Log>::new(&data).unwrap().is_valid_file_type());
    assert!(!ChunkInput::<Log>::new(&contents(LABELS))
        .unwrap()
        .is_valid_file_type());
    // Later entries win lookups; ids need not be dense.
    let data = [contents(&[("A", 7), ("B", 7), ("A", 2)]), chunk(7, 1, &[])].concat();
    let file = ChunkInput::<Log>::new(&data).unwrap();
    let toc = file.contents();
    assert_eq!(
        (toc.name(7), toc.id(b"A"), toc.next_id),
        (b"B".as_slice(), 2, 8)
    );
    assert_eq!((toc.name(3), toc.id(b"C")), (b"".as_slice(), 0));
    // A truncated table is an error (the original reads uninitialized
    // memory).
    let data = contents(LABELS);
    assert_eq!(
        ChunkInput::<Log>::new(&data[..data.len() - 2])
            .err()
            .map(|e| e.kind()),
        Some(io::ErrorKind::UnexpectedEof)
    );
}

#[test]
fn end_of_file_quirks_follow_the_cached_stream() {
    // A chunk whose header ends exactly at the end of the file is opened
    // but not parsed or closed.
    let data = [contents(LABELS), chunk(2, 1, &[0; 4]), chunk(2, 3, &[])].concat();
    let mut file = ChunkInput::new(&data).unwrap();
    file.register_parser(b"Inner", b"", record);
    let mut log = Log::new();
    assert!(file.parse(&mut log).unwrap());
    assert_eq!(log.len(), 1);
    assert_eq!(
        (file.depth(), file.chunk_label(), file.chunk_version()),
        (1, b"Inner".as_slice(), 3)
    );
    // A truncated header reads zeros past the end of the file, and its
    // label is empty there.
    let mut data = [contents(LABELS), chunk(2, 1, &[])].concat();
    data.truncate(data.len() - 5);
    *data.last_mut().unwrap() = 0x34;
    let mut file = ChunkInput::<Log>::new(&data).unwrap();
    assert_eq!(file.open_data_chunk(), (Vec::new(), 0x34));
    // Closing skips the rest of a chunk, clamped to the end of the file.
    let data = [contents(LABELS), chunk(4, 1, &[1, 2]), vec![9; 3]].concat();
    let mut file = ChunkInput::<Log>::new(&data).unwrap();
    let start = file.position();
    file.open_data_chunk();
    assert_eq!(file.chunk_data_size_left(), 2);
    // Reads may run past the chunk into what follows.
    assert_eq!(file.read_int().unwrap(), i32::from_le_bytes([1, 2, 9, 9]));
    assert_eq!(file.chunk_data_size_left(), -2i32 as u32);
    assert!(file.at_end_of_chunk());
    file.close_data_chunk();
    assert_eq!(file.position(), start + 14);
    assert_eq!(
        file.read_int().map_err(|e| e.kind()),
        Err(io::ErrorKind::UnexpectedEof)
    );
}

#[test]
fn values_and_dictionaries_read_like_the_original() {
    let mut body = Vec::new();
    body.extend(1.5f32.to_le_bytes());
    body.push(0xFF);
    body.extend(3u16.to_le_bytes());
    body.extend(b"a\0b");
    body.extend(2u16.to_le_bytes());
    body.extend([0x41, 0, 0x3A9u16 as u8, 0x03]);
    // readNameKey: label 3 with a type byte.
    body.extend(((3 << 8) | 3i32).to_le_bytes());
    // A dictionary of four pairs, keys out of order, one set twice.
    body.extend(4u16.to_le_bytes());
    body.extend(((4 << 8) | 1i32).to_le_bytes());
    body.extend(10i32.to_le_bytes());
    body.extend((1i32 << 8).to_le_bytes());
    body.push(2);
    body.extend(((4 << 8) | 3i32).to_le_bytes());
    body.extend(2u16.to_le_bytes());
    body.extend(b"hi");
    body.extend(((2 << 8) | 2i32).to_le_bytes());
    body.extend(0.25f32.to_le_bytes());
    let data = [contents(LABELS), chunk(1, 1, &body)].concat();
    let mut file = ChunkInput::<Log>::new(&data).unwrap();
    file.open_data_chunk();
    assert_eq!(file.read_real().unwrap(), 1.5);
    assert_eq!(file.read_byte().unwrap(), -1);
    assert_eq!(file.read_ascii_string().unwrap(), b"a");
    assert_eq!(file.read_unicode_string().unwrap(), [0x41, 0x3A9]);
    let mut keys = NameKeyGenerator::default();
    let other = file.read_name_key(&mut keys).unwrap();
    assert_eq!(keys.key_to_name(other), Some(b"Other".as_slice()));
    let dict = file.read_dict(&mut keys).unwrap();
    // Labels are keyed in the order read.
    let key = |name: &[u8]| {
        (1..keys.next_id())
            .find(|&k| keys.key_to_name(k) == Some(name))
            .unwrap()
    };
    assert_eq!(
        (key(b"Other"), key(b"Key"), key(b"Outer"), key(b"Inner")),
        (1, 2, 3, 4)
    );
    let pairs: Vec<_> = dict.iter().map(|(k, v)| (k, v.clone())).collect();
    assert_eq!(
        pairs,
        [
            (2, DictValue::AsciiString(b"hi".to_vec())),
            (3, DictValue::Bool(true)),
            (4, DictValue::Real(0.25)),
        ]
    );
    assert!(file.at_end_of_chunk());

    // An unknown type is an error once its key is read.
    let body = [
        1u16.to_le_bytes().as_slice(),
        &((1 << 8) | 5i32).to_le_bytes(),
    ]
    .concat();
    let data = [contents(LABELS), chunk(1, 1, &body)].concat();
    let mut file = ChunkInput::<Log>::new(&data).unwrap();
    file.open_data_chunk();
    let mut keys = NameKeyGenerator::default();
    assert_eq!(
        file.read_dict(&mut keys).map_err(|e| e.kind()),
        Err(io::ErrorKind::InvalidData)
    );
    assert_eq!(keys.next_id(), 2);
    // So is a dictionary larger than the original allocates.
    let data = [contents(LABELS), chunk(1, 1, &0x8000u16.to_le_bytes())].concat();
    let mut file = ChunkInput::<Log>::new(&data).unwrap();
    file.open_data_chunk();
    assert_eq!(
        file.read_dict(&mut keys).map_err(|e| e.kind()),
        Err(io::ErrorKind::InvalidData)
    );
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Every `.map` in the installed archives has a table of contents and
/// top-level chunks that end exactly at the end of the file. Reads only.
#[test]
fn walks_every_map_in_a_local_installation() -> io::Result<()> {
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
    let (mut maps, mut unported) = (0, 0);
    let mut labels = BTreeMap::<(String, u16), usize>::new();
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map") {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let data = match read_chunk_file(stored) {
                Ok(data) => data,
                Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                    unported += 1;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let mut file = ChunkInput::<()>::new(&data)?;
            assert!(file.is_valid_file_type(), "{name}");
            while !file.at_end_of_file() {
                let (label, version) = file.open_data_chunk();
                assert!(!label.is_empty(), "{name}: unlabelled chunk");
                let size = file.chunk_data_size() as usize;
                let end = file.position() + size;
                assert!(end <= data.len(), "{name}: chunk runs past the end");
                file.close_data_chunk();
                *labels
                    .entry((String::from_utf8_lossy(&label).into_owned(), version))
                    .or_default() += 1;
            }
            assert_eq!(file.depth(), 0);
            maps += 1;
        }
    }
    eprintln!("walked {maps} maps; {unported} in unported compression");
    for ((label, version), count) in &labels {
        eprintln!("{count}\t{label}\tv{version}");
    }
    assert!(maps > 0);
    Ok(())
}
