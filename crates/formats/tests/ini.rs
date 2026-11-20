use oxide_hour_formats::ini::{
    crc_file, engine_ini_crc, ini_directory_files, scan_bool, scan_index_list, scan_int,
    scan_percent_to_real, scan_real, scan_unsigned_int, Ini, IniErrorKind, IniResult, LineReader,
    LoadType, XferCrc, MAX_CHARS_PER_LINE, SEPS, SEPS_COLON, SEPS_PERCENT, SEPS_QUOTE,
};
use oxide_hour_formats::vfs::FileSystem;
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

#[test]
fn tokens_follow_strtok_with_changing_separators() {
    let mut ini = Ini::new(
        b"Key = \"two words\" 50%:x  =a\n",
        LoadType::Overwrite,
        None,
    );
    ini.read_line();
    assert_eq!(ini.token(SEPS).unwrap(), b"Key");
    // strtok consumed the space after "Key"; '=' is a separator either way.
    assert_eq!(ini.token(SEPS_QUOTE).unwrap(), b" ");
    assert_eq!(ini.token(SEPS_QUOTE).unwrap(), b"two words");
    assert_eq!(ini.token(SEPS_PERCENT).unwrap(), b"50");
    assert_eq!(ini.token(SEPS_COLON).unwrap(), b"x");
    assert_eq!(ini.token(SEPS).unwrap(), b"a");
    assert_eq!(ini.token_or_none(SEPS), None);
    let error = ini.token(SEPS).unwrap_err();
    assert_eq!((error.kind, error.line), (IniErrorKind::InvalidData, 1));
}

fn show(token: Option<&[u8]>) -> String {
    match token {
        None => "-".into(),
        Some([]) => ".".into(),
        Some(token) => token.iter().map(|b| format!("{b:02x}")).collect(),
    }
}

/// One fixture operation; `None` where the original throws.
fn token_op(ini: &mut Ini<'_>, op: &str) -> Option<String> {
    let value = match op.as_bytes()[0] {
        b't' => show(Some(ini.token(SEPS).ok()?)),
        b'o' => show(ini.token_or_none(SEPS)),
        b'c' => show(Some(ini.token(SEPS_COLON).ok()?)),
        b'p' => show(Some(ini.token(SEPS_PERCENT).ok()?)),
        b'q' => show(Some(ini.token(SEPS_QUOTE).ok()?)),
        b's' => show(Some(ini.sub_token(&op.as_bytes()[2..]).ok()?)),
        b'a' => show(Some(&ini.ascii_string())),
        b'i' => ini.scan_token(scan_int, SEPS).ok()?.to_string(),
        b'u' => ini.scan_token(scan_unsigned_int, SEPS).ok()?.to_string(),
        b'r' => format!("{:08x}", ini.scan_token(scan_real, SEPS).ok()?.to_bits()),
        b'P' => format!(
            "{:08x}",
            ini.scan_token(scan_percent_to_real, SEPS).ok()?.to_bits()
        ),
        b'b' => u8::from(ini.scan_token(scan_bool, SEPS).ok()?).to_string(),
        other => panic!("unknown operation {other}"),
    };
    Some(value)
}

#[test]
fn tokens_and_scanners_match_both_upstream_cpp_tokenizers() {
    // `tools/generate_ini_fixtures.py` compiles both upstream tokenizers.
    // Its percent scanner follows the retail binary, which emits
    // `scanPercentToReal`'s `value / 100.0f` as `value * 0.01f`: the oracle
    // logs `HealthBonus_Veteran = 120%` as 0x3F999999, where a true division
    // gives 0x3F99999A (target/retail-traces/366648-team/DebugLogFile_Instance0*.txt).
    let mut count = 0;
    for row in include_str!("fixtures/ini_tokens.txt").lines() {
        let mut fields = row.split('|');
        let line = hex(fields.next().unwrap());
        let ops = fields.next().unwrap();
        let expected = fields.next().unwrap();
        let mut ini = Ini::new(&line, LoadType::Overwrite, None);
        ini.read_line();
        let mut actual = vec![show(ini.token_or_none(SEPS))];
        for op in ops.split(' ') {
            match token_op(&mut ini, op) {
                Some(value) => actual.push(value),
                None => {
                    actual.push("!".into());
                    break;
                }
            }
        }
        assert_eq!(actual.join(" "), expected, "{row}");
        count += 1;
    }
    assert_eq!(count, 40);
}

#[test]
fn sub_tokens_and_index_lists() {
    let mut ini = Ini::new(b"x:1 Y=2 z 3 W:", LoadType::Overwrite, None);
    ini.read_line();
    assert_eq!(ini.sub_token(b"X").unwrap(), b"1");
    assert_eq!(ini.sub_token(b"y").unwrap(), b"2");
    assert_eq!(ini.sub_token(b"Z").unwrap(), b"3");
    assert_eq!(
        ini.sub_token(b"W").unwrap_err().kind,
        IniErrorKind::InvalidData
    );
    let mut ini = Ini::new(b"A:1", LoadType::Overwrite, None);
    ini.read_line();
    assert_eq!(
        ini.sub_token(b"B").unwrap_err().kind,
        IniErrorKind::InvalidData
    );

    assert_eq!(scan_index_list(b"second", &["FIRST", "SECOND"]), Some(1));
    assert_eq!(scan_index_list(b"third", &["FIRST", "SECOND"]), None);
    let mut ini = Ini::new(b"Second Third", LoadType::Overwrite, None);
    ini.read_line();
    assert_eq!(ini.parse_index_list(&["FIRST", "SECOND"]).unwrap(), 1);
    assert_eq!(
        ini.parse_index_list(&["FIRST", "SECOND"]).unwrap_err().kind,
        IniErrorKind::InvalidData
    );
}

#[test]
fn scanners_match_sscanf_and_ini_rules() {
    assert_eq!(scan_int(b"-12abc"), Some(-12));
    assert_eq!(scan_int(b"+7"), Some(7));
    assert_eq!(scan_int(b"4294967295"), Some(-1));
    assert_eq!(scan_int(b"x1"), None);
    assert_eq!(scan_int(b"-"), None);
    assert_eq!(scan_unsigned_int(b"-1"), Some(u32::MAX));
    assert_eq!(scan_real(b"1.5e2x"), Some(150.0));
    assert_eq!(scan_real(b".25"), Some(0.25));
    assert_eq!(scan_real(b"3."), Some(3.0));
    assert_eq!(scan_real(b"2e"), Some(2.0));
    assert_eq!(scan_real(b"-.e1"), None);
    assert_eq!(scan_percent_to_real(b"12.5%"), Some(0.125));
    // Retail emits the source division as a multiply by the f32 0.01; see
    // the oracle evidence on `scan_percent_to_real`.
    assert_eq!(scan_percent_to_real(b"10"), Some(10.0 * 0.01));
    assert_eq!(scan_bool(b"YeS"), Some(true));
    assert_eq!(scan_bool(b"no"), Some(false));
    assert_eq!(scan_bool(b"1"), None);
}

fn field(ini: &mut Ini<'_>, seen: &mut Vec<i32>) -> IniResult<()> {
    seen.push(ini.parse_int()?);
    Ok(())
}

#[test]
fn blocks_read_fields_until_end() {
    let text = b"\n Block one\n  Value = 1\n\n  Value 2 ; three\n END extra\nBlock two\n  Other = 1\nEnd\n";
    let mut ini = Ini::new(text, LoadType::Overwrite, None);
    let mut seen = Vec::new();
    let mut names = Vec::new();
    let result = ini.parse_blocks(|block, ini| {
        assert_eq!(block, b"Block");
        names.push(ini.token(SEPS)?.to_vec());
        ini.init_from_ini(&mut seen, &[(b"Value", field)])
    });
    assert_eq!(seen, [1, 2]);
    assert_eq!(names, [b"one".to_vec(), b"two".to_vec()]);
    let error = result.unwrap_err();
    assert_eq!((error.kind, error.line), (IniErrorKind::UnknownToken, 8));

    let mut ini = Ini::new(b"Block\n  Value = x\nEnd", LoadType::Overwrite, None);
    let result =
        ini.parse_blocks(|_, ini| ini.init_from_ini(&mut Vec::new(), &[(b"Value", field)]));
    assert_eq!(result.unwrap_err().kind, IniErrorKind::InvalidData);
    let mut ini = Ini::new(b"Block\n  Value = 3", LoadType::Overwrite, None);
    let result =
        ini.parse_blocks(|_, ini| ini.init_from_ini(&mut Vec::new(), &[(b"Value", field)]));
    assert_eq!(result.unwrap_err().kind, IniErrorKind::MissingEndToken);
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

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// The two checkpoint values are hard-coded retail Zero Hour CRCs in the
/// community tree's GameEngine.cpp (RETAIL_COMPATIBLE_CRC). Reads only.
#[test]
fn matches_retail_crc_checkpoints_on_a_local_installation() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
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
