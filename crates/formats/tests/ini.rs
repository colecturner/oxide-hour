use iron_dunes_formats::ini::{
    crc_file, engine_ini_crc, ini_directory_files, LineReader, XferCrc, MAX_CHARS_PER_LINE,
};
use iron_dunes_formats::vfs::FileSystem;
use std::fs;
use std::path::{Path, PathBuf};

fn hex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn lines_and_crc_match_both_upstream_cpp_readers() {
    let mut count = 0;
    for row in include_str!("fixtures/ini_crc.txt").lines() {
        let mut fields = row.split(' ');
        let name = fields.next().unwrap();
        let data = hex(fields.next().unwrap());
        let mut reader = LineReader::new(&data);
        let mut crc = XferCrc::new();
        for expected in fields {
            let parts: Vec<_> = expected.split(':').collect();
            let line = reader.read_line();
            let length = line.len();
            crc.xfer(line);
            let actual = format!("{}:{}:{:08x}", reader.line_number(), length, crc.crc());
            assert_eq!(actual, expected, "{name}: {parts:?}");
        }
        assert!(reader.is_end_of_file(), "{name} has more lines");
        let mut whole = XferCrc::new();
        crc_file(&mut whole, &data);
        assert_eq!(whole.crc(), crc.crc(), "{name}");
        count += 1;
    }
    assert_eq!(count, 13);
}

#[test]
fn reader_applies_original_line_rules() {
    let long = vec![b'x'; MAX_CHARS_PER_LINE + 5];
    let data = [b"A\tB\r\nC;D\nE\0F\n".as_slice(), &long, b"\nend"].concat();
    let mut reader = LineReader::new(&data);
    assert_eq!(reader.read_line(), b"A B ");
    assert_eq!(reader.read_line(), b"C");
    assert_eq!(reader.read_line(), b"E");
    assert_eq!(reader.read_line().len(), MAX_CHARS_PER_LINE);
    assert_eq!(reader.read_line(), b"xxxxx");
    assert!(!reader.is_end_of_file());
    assert_eq!(reader.read_line(), b"end");
    assert!(reader.is_end_of_file());
    assert_eq!(reader.line_number(), 6);
    assert_eq!(reader.read_line(), b"");
    assert_eq!(reader.line_number(), 6);
}

#[test]
fn crc_adds_words_big_endian_and_remainders_little_endian() {
    let mut crc = XferCrc::new();
    crc.xfer(b"");
    assert_eq!(crc.crc(), 0);
    crc.xfer(b"\x01\x02\x03\x04");
    assert_eq!(crc.crc(), 0x0102_0304u32.swap_bytes());
    let mut crc = XferCrc::new();
    crc.xfer(b"\x01\x02\x03");
    assert_eq!(crc.crc(), 0x0003_0201u32.swap_bytes());
    // The high bit rotates back in as the value doubles.
    let mut crc = XferCrc::new();
    crc.xfer(&[0x80, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(crc.crc(), 1u32.swap_bytes());
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ini-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn archive(files: &[(&[u8], &[u8])]) -> Vec<u8> {
    let index_end = 16 + files.iter().map(|(name, _)| 9 + name.len()).sum::<usize>();
    let size = index_end + files.iter().map(|(_, data)| data.len()).sum::<usize>();
    let mut bytes = b"BIGF".to_vec();
    bytes.extend_from_slice(&(size as u32).to_le_bytes());
    bytes.extend_from_slice(&(files.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&(index_end as u32).to_be_bytes());
    let mut offset = index_end;
    for (name, data) in files {
        bytes.extend_from_slice(&(offset as u32).to_be_bytes());
        bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(name);
        bytes.push(0);
        offset += data.len();
    }
    for (_, data) in files {
        bytes.extend_from_slice(data);
    }
    bytes
}

#[test]
fn directories_load_top_level_files_first_in_case_insensitive_order() {
    let game = scratch("directory");
    fs::write(
        game.join("INIZH.big"),
        archive(&[
            (b"Data\\INI\\Object\\Zeta.ini", b""),
            (b"Data\\INI\\Object\\Sub\\Alpha.ini", b""),
            (b"Data\\INI\\Object\\_under.ini", b""),
            (b"Data\\INI\\Object\\notes.txt", b""),
            (b"Data\\INI\\ObjectOther.ini", b""),
        ]),
    )
    .unwrap();
    fs::create_dir_all(game.join("data/ini/object")).unwrap();
    fs::write(game.join("data/ini/object/Beta.INI"), b"").unwrap();
    fs::write(game.join("data/ini/object/ZETA.ini"), b"").unwrap();
    let system = FileSystem::open(&game, None).unwrap();
    let names: Vec<String> = ini_directory_files(&system, b"Data\\INI\\Object")
        .unwrap()
        .iter()
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    // Loose files are listed first, so their spelling of zeta.ini is kept.
    assert_eq!(
        names,
        [
            "Data\\INI\\Object\\_under.ini",
            "Data\\INI\\Object\\Beta.INI",
            "Data\\INI\\Object\\ZETA.ini",
            "Data\\INI\\Object\\sub\\alpha.ini",
        ]
    );
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// The two checkpoint values are hard-coded retail Zero Hour CRCs in the
/// community tree's GameEngine.cpp (RETAIL_COMPATIBLE_CRC). Reads only.
#[test]
fn matches_retail_crc_checkpoints_on_a_local_installation() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut system = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let report = engine_ini_crc(&mut system).unwrap();
    eprintln!(
        "{} files; checkpoints {:08X} {:08X}; INI CRC {:08X}",
        report.files.len(),
        report.after_weather,
        report.after_objects,
        report.total
    );
    assert_eq!(report.after_weather, 0xA1E7_F8E6);
    assert_eq!(report.after_objects, 0x6209_AF6E);
}
