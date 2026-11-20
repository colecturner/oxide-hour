use oxide_hour_data::credits::{
    credit_text, CREDIT_STYLE_BLANK, CREDIT_STYLE_COLUMN, CREDIT_STYLE_NORMAL, CREDIT_STYLE_TITLE,
};
use oxide_hour_data::game_text::{csf_file_name, GameText};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn credits_follow_the_original() {
    let text = "\
Credits
  ScrollRate = 0
  Style = TITLE
  Text = \"CREDITS:Title\"
  Blank
  Style = COLUMN
  Text = \"Left\"
  Text = \"Right\"
  Text = \"Alone\"
  Style = minortitle
  Text = Single
  Style = COLUMN
  Text = \"Next\"
  Style = NORMAL
  Text = \"<BLANK>\"
End
";
    let mut data = GameData::default();
    load(&mut data, text).unwrap();
    let credits = &mut data.credits;
    let styles: Vec<_> = credits.lines.iter().map(|l| l.style).collect();
    assert_eq!(
        styles,
        [
            CREDIT_STYLE_TITLE,
            CREDIT_STYLE_BLANK,
            CREDIT_STYLE_COLUMN,
            CREDIT_STYLE_COLUMN,
            1,
            CREDIT_STYLE_COLUMN,
            CREDIT_STYLE_NORMAL
        ]
    );
    // Two column texts share a line; a third starts the next.
    let pair = &credits.lines[2];
    assert_eq!(
        (&pair.text[..], &pair.second_text[..], pair.done),
        (&b"Left"[..], &b"Right"[..], true)
    );
    assert!(pair.use_second);
    assert!(!credits.lines[3].done);
    // A column after another style starts a line.
    assert_eq!(credits.lines[5].text, b"Next");
    assert_eq!(credits.scroll_rate, 0);
    credits.finish_load();
    assert_eq!(credits.scroll_rate, 1);

    let none = GameText::default();
    assert!(credit_text(b"<BLANK>", &none).is_empty());
    assert_eq!(
        credit_text(b"Plain", &none),
        "Plain".encode_utf16().collect::<Vec<_>>()
    );
    assert_ne!(
        credit_text(b"A:B", &none),
        "A:B".encode_utf16().collect::<Vec<_>>()
    );

    let mut data = GameData::default();
    let bad = "Credits\n  Style = COLUMN\n  Text = \"First\"\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 3)));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads `Data\INI\Credits.ini` as `CreditsManager::load` does, with the
/// English game text for its labels. Reads only.
#[test]
fn parses_the_stock_credits() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut bytes = Vec::new();
    fs.copy(b"Data\\INI\\Credits.ini", &mut bytes)
        .unwrap()
        .unwrap();
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    data.credits.finish_load();
    let mut csf = Vec::new();
    fs.copy(&csf_file_name("english"), &mut csf)
        .unwrap()
        .unwrap();
    let game_text = GameText::load_csf(Some(&csf));
    let credits = &data.credits;
    let count = |style| credits.lines.iter().filter(|l| l.style == style).count();
    let missing = credits
        .lines
        .iter()
        .filter(|l| {
            String::from_utf16_lossy(&credit_text(&l.text, &game_text)).starts_with("MISSING")
        })
        .count();
    assert_eq!(credits.lines.len(), 515);
    assert_eq!(
        [count(0), count(1), count(2), count(3), count(4)],
        [3, 83, 259, 0, 170]
    );
    // Every label finds its text.
    assert_eq!(missing, 0);
    assert_eq!(
        (
            credits.scroll_rate,
            credits.scroll_rate_per_frames,
            credits.scroll_down
        ),
        (2, 1, false)
    );
    assert_eq!(
        String::from_utf16(&credit_text(&credits.lines[0].text, &game_text)).unwrap(),
        "Command & Conquer (TM) Generals Zero Hour was developed"
    );
}
