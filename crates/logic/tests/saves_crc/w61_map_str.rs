// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameTextManager::initMapStringFile` / `parseMapStringFile`
//! (`reference/ea-GameText.cpp:1129-1260`) and `GameLogic::loadMapINI`'s
//! call to it (`reference/ea-GameLogic.cpp:2443-2449`).
use iron_dunes_data::game_text::{GameText, MapStringTable};
use iron_dunes_data::GameData;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::map_ini::load_map_ini;
use std::path::PathBuf;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn text(table: &MapStringTable, label: &[u8]) -> Option<Vec<u16>> {
    table.fetch(label).map(<[u16]>::to_vec)
}

#[test]
fn map_string_table_parses_the_retail_format() {
    // The corpus file plus a leading comment and CRLF endings, which the
    // original's text-mode file turns into LF.
    let file = b"// leading comment\r\n\r\nIntro - TKLyo & Domi\r\n\
                 \"Arctic Arena, by DoMiNaToR & TKLyo\"\r\nEnd\r\n";
    let table = MapStringTable::parse(file);
    assert!(table.complete);
    assert_eq!(table.max_label_len, 20);
    // One END plus the 500 spare entries getStringCount allocates.
    assert_eq!(table.strings.len(), 501);
    assert_eq!(table.strings[0].label, b"Intro - TKLyo & Domi");
    assert_eq!(
        table.strings[0].text,
        wide("Arctic Arena, by DoMiNaToR & TKLyo")
    );
    assert!(table.strings[0].speech.is_empty());
    assert_eq!(
        text(&table, b"intro - tklyo & domi"),
        Some(wide("Arctic Arena, by DoMiNaToR & TKLyo"))
    );
    assert_eq!(text(&table, b"missing"), None);
    // Retail's LUT covers the spare entries, so the empty label finds an
    // empty string.
    assert_eq!(text(&table, b""), Some(Vec::new()));
}

#[test]
fn map_string_escapes_speech_and_multiline_follow_retail() {
    let file = br#"Escapes
"a\nb\tc\\d\"e\'f\?g\q" Wave1
eNd
Multi
"first
 second
third"
End
"#;
    let table = MapStringTable::parse(file);
    assert!(table.complete);
    assert_eq!(table.strings[0].text, wide("a\nb\tc\\d\"e'f?gq"));
    // The token after the closing quote loses everything from the first
    // non-word character and gains an `e` when it ends in a digit.
    assert_eq!(table.strings[0].speech, b"Wave1e");
    // Newlines inside the quote become spaces; stripSpaces collapses the
    // spaces around them.
    assert_eq!(table.strings[1].text, wide("first second third"));
}

#[test]
fn map_string_parser_keeps_what_it_read_when_end_is_missing() {
    // The quote never closes; retail consumes to the end of the file, keeps
    // the block's text, then fails the next readLine and stops parsing.
    let file = b"Broken\n\"unterminated\nSecond line\n";
    let table = MapStringTable::parse(file);
    assert!(!table.complete);
    assert_eq!(table.strings[0].label, b"Broken");
    assert_eq!(table.strings[0].text, wide("unterminated Second line"));
    assert_eq!(
        text(&table, b"Broken"),
        Some(wide("unterminated Second line"))
    );
    // getStringCount saw no END line: only the 500 spare entries.
    assert_eq!(table.strings.len(), 500);
}

#[test]
fn load_map_ini_parses_map_str_beside_the_map() {
    let root = temp_root("parse");
    std::fs::create_dir_all(root.join("Maps").join("tiny")).unwrap();
    std::fs::write(
        root.join("Maps").join("tiny").join("map.str"),
        b"Intro\n\"Hello map\"\nEnd\n",
    )
    .unwrap();
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let mut data = GameData::default();
    let loaded = load_map_ini(&mut fs, &mut data, b"userdata\\maps\\tiny\\tiny.map").unwrap();
    assert!(!loaded.map_ini);
    assert!(!loaded.solo_ini);
    let table = loaded.map_strings.expect("map.str was not parsed");
    assert_eq!(text(&table, b"intro"), Some(wide("Hello map")));
}

#[test]
fn missing_map_str_leaves_no_table() {
    let root = temp_root("missing");
    std::fs::create_dir_all(root.join("Maps").join("tiny")).unwrap();
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let mut data = GameData::default();
    let loaded = load_map_ini(&mut fs, &mut data, b"userdata\\maps\\tiny\\tiny.map").unwrap();
    assert_eq!(loaded.map_strings, None);
}

#[test]
fn game_text_fetch_consults_the_map_table_after_the_csf() {
    let mut csf = header(2);
    label(&mut csf, b"GUI:Hello", &[("CSF hello", None)]);
    label(&mut csf, b"GUI:Other", &[("Other", None)]);
    let mut text = GameText::load_csf(Some(&csf));
    text.init_map_string_file(
        b"GUI:Hello\n\"Map hello\"\nEnd\nLongerMapLabel\n\"Map text\"\nEnd\n",
    );
    // The CSF table still wins for a label both define.
    assert_eq!(text.fetch(b"GUI:HELLO"), (wide("CSF hello"), true));
    assert_eq!(text.fetch(b"longermaplabel"), (wide("Map text"), true));
    assert_eq!(text.max_label_len, 14);
    assert_eq!(text.fetch(b"Nowhere"), (wide("MISSING: 'Nowhere'"), false));
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("w61-map-str-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn int(out: &mut Vec<u8>, value: i32) {
    out.extend(value.to_le_bytes());
}

/// A CSF label record, each string `(text, wave)`.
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
