use iron_dunes_data::game_text::{csf_file_name, strip_spaces, GameText, FAILED};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use std::path::Path;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn int(out: &mut Vec<u8>, value: i32) {
    out.extend(value.to_le_bytes());
}

/// A label record with its strings, each `(text, wave)`.
fn label(out: &mut Vec<u8>, name: &[u8], strings: &[(&str, Option<&[u8]>)]) {
    out.extend(b" LBL");
    int(out, strings.len() as i32);
    int(out, name.len() as i32);
    out.extend(name);
    for (text, wave) in strings {
        out.extend(if wave.is_some() { b"WRTS" } else { b" RTS" });
        let text = wide(text);
        int(out, text.len() as i32);
        for c in text {
            out.extend((!c).to_le_bytes());
        }
        if let Some(wave) = wave {
            int(out, wave.len() as i32);
            out.extend(*wave);
        }
    }
}

fn header(labels: i32) -> Vec<u8> {
    let mut out = b" FSC".to_vec();
    for value in [3, labels, labels, 0, 5] {
        int(&mut out, value);
    }
    out
}

#[test]
fn strip_spaces_follows_the_original() {
    let mut text = wide("  a   b \n  c\t d  ");
    strip_spaces(&mut text);
    assert_eq!(String::from_utf16(&text).unwrap(), "a b\nc\td");
}

#[test]
fn game_text_follows_the_original() {
    let mut csf = header(4);
    label(
        &mut csf,
        b"GUI:Hello",
        &[(" Hello  world ", Some(b"hello\0x")), ("Second", None)],
    );
    label(&mut csf, b"gui:hello", &[("Shadowed", None)]);
    label(
        &mut csf,
        b"GUI:Wave",
        &[("Two", None), ("parts", Some(b"ignored"))],
    );
    let text = GameText::load_csf(Some(&csf));
    assert_eq!(text.language, 5);
    assert_eq!(text.max_label_len, 9);
    // Matched without case; only the first string is used, spaces
    // stripped; speech is read to the first zero.
    assert_eq!(text.fetch(b"gui:HELLO"), (wide("Hello world"), true));
    assert_eq!(text.strings[0].speech, b"hello");
    assert!(text.strings[2].speech.is_empty());
    assert_eq!(
        text.fetch(b"GUI:Missing"),
        (wide("MISSING: 'GUI:Missing'"), false)
    );
    // The header counted four labels; the fourth is empty.
    assert_eq!(text.fetch(b""), (Vec::new(), true));

    // A record that is not a label drops all the text.
    let mut bad = csf.clone();
    bad.extend(b"XXXX");
    let text = GameText::load_csf(Some(&bad));
    assert_eq!(text.fetch(b"GUI:Wave"), (wide(FAILED), false));
    assert_eq!(GameText::load_csf(None).fetch(b"x").0, wide(FAILED));
    // More labels than the header counts.
    let mut over = header(1);
    over.extend(&csf[24..]);
    assert!(GameText::load_csf(Some(&over)).strings.is_empty());
    // A stored zero, or a character stored as 0xFFFF, ends the text.
    let mut cut = header(1);
    cut.extend(b" LBL");
    for value in [1, 1] {
        int(&mut cut, value);
    }
    cut.extend(b"A RTS");
    int(&mut cut, 3);
    for c in [!u16::from(b'x'), 0xFFFF, !u16::from(b'y')] {
        cut.extend(c.to_le_bytes());
    }
    assert_eq!(
        GameText::load_csf(Some(&cut)).fetch(b"a"),
        (wide("x"), true)
    );
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Loads the English compiled string file as `GameTextManager::init` does
/// in a retail build. Reads only.
#[test]
fn loads_the_stock_game_text() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    // The retail build tries a text string file first.
    assert!(fs
        .copy(b"data\\Generals.str", &mut Vec::new())
        .unwrap()
        .is_none());
    let mut bytes = Vec::new();
    fs.copy(&csf_file_name("english"), &mut bytes)
        .unwrap()
        .unwrap();
    let text = GameText::load_csf(Some(&bytes));
    let speech = text.strings.iter().filter(|s| !s.speech.is_empty()).count();
    let mut labels: Vec<_> = text
        .strings
        .iter()
        .map(|s| s.label.to_ascii_lowercase())
        .collect();
    labels.sort();
    labels.dedup();
    assert_eq!((text.strings.len(), labels.len(), speech), (6422, 6422, 2));
    assert_eq!((text.language, text.max_label_len), (0, 58));
    let fetch = |label: &[u8]| String::from_utf16(&text.fetch(label).0).unwrap();
    assert_eq!(
        fetch(b"GUI:Command&ConquerGenerals"),
        "Command & Conquer (TM) Generals Zero Hour"
    );

    // The stock maps' display names.
    let mut cache = Vec::new();
    fs.copy(b"Maps\\MapCache.ini", &mut cache).unwrap().unwrap();
    let mut data = GameData::default();
    data.load_ini(&cache, LoadType::Overwrite, None).unwrap();
    let names: Vec<_> = data
        .map_cache
        .values()
        .map(|m| String::from_utf16(&m.display_text(&text)).unwrap())
        .collect();
    let missing = names.iter().filter(|n| n.starts_with("MISSING")).count();
    // Three tags have no text.
    assert_eq!(missing, 3);
    assert_eq!(
        names[..4],
        [
            "_art review new units.map",
            "allbuildingsallsidesunittest_save.map",
            "Alpine Assault (2)",
            "Armored Fury (6)"
        ]
    );
}
