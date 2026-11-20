use oxide_hour_data::game_text::{csf_file_name, strip_spaces, GameText, FAILED};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;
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

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the English compiled string file as `GameTextManager::init` does
/// in a retail build. Reads only.
#[test]
fn loads_the_stock_game_text() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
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

/// `GameTextManager::init` reads the text string file when there is one:
/// blocks of a label, a quoted string and `END`, `//` comments skipped,
/// the first string of a label kept.
#[test]
fn loads_a_text_string_file() {
    let file = b"// a comment\r\nOBJECT:Tank\r\n\"Battle Tank\"\r\nEND\r\n\r\nGUI:Two\r\n\"First\"\r\n\"Second\"\r\nEND\r\n";
    let text = GameText::load_str(file);
    assert_eq!(text.fetch(b"object:tank"), (wide("Battle Tank"), true));
    assert_eq!(text.fetch(b"GUI:Two"), (wide("First"), true));
    assert!(!text.fetch(b"GUI:Missing").1);
    // `getStringCount`'s END lines and 500 spare entries.
    assert_eq!(text.strings.len(), 502);
    // The string file wins over the compiled one.
    assert_eq!(
        GameText::load(Some(file), None).fetch(b"OBJECT:Tank"),
        (wide("Battle Tank"), true)
    );
    // A block cut off before its END loads nothing (`deinit`).
    let cut = GameText::load_str(b"A\n\"x\"\nEND\nB\n\"y\"\n");
    assert_eq!(cut.fetch(b"A").0, wide(FAILED));
}

/// Opt-in: OXIDE_HOUR_INSTALL and OXIDE_HOUR_MOD_DIR=<ShockWave dir>.
/// The mod's `data\Generals.str` names its own units.
#[test]
fn loads_a_mods_text_string_file() {
    let (Some(game), Some(mod_dir)) = (
        oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL"),
        oxide_hour_core::env::var_os("OXIDE_HOUR_MOD_DIR"),
    ) else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL and OXIDE_HOUR_MOD_DIR");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mods = [oxide_hour_formats::vfs::ModDir::new(Path::new(&mod_dir))];
    let mut fs =
        FileSystem::open_with_mods(Path::new(&game), &mods, base.as_deref().map(Path::new))
            .unwrap();
    let mut file = Vec::new();
    if fs
        .copy(oxide_hour_data::game_text::STR_FILE, &mut file)
        .unwrap()
        .is_none()
    {
        eprintln!("skipped: the mod has no data\\Generals.str");
        return;
    }
    let text = GameText::load_str(&file);
    assert!(text.strings.len() > 500);
    assert!(text.fetch(b"OBJECT:Ranger").1);
    assert!(text.fetch(b"GUI:AddCash").1);
}
