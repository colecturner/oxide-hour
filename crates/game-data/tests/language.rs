use oxide_hour_data::color::make_color;
use oxide_hour_data::draw_group::Offset;
use oxide_hour_data::language::{
    find_header_template, header_template_file_name, language_file_name, FontDesc,
};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn language_follows_the_original() {
    let text = "\
Language
  UnicodeFontName = Arial
  LocalFontFile = first.ttf
  LocalFontFile = \"second font.ttf\"
  ResolutionFontAdjustment = 0.5
  CopyrightFont = \"Generals Font\" 10 Yes
  MessageFont = Placard 8 No
  TooltipFontName = \"Arial\" 9 No
  DrawGroupInfoFont = \"Arial Bold Italic\" 11 No
End
";
    let mut data = GameData::default();
    load(&mut data, text).unwrap();
    let language = &data.language;
    assert_eq!(language.unicode_font_name, b"Arial");
    assert_eq!(
        language.local_fonts,
        [&b"second font.ttf"[..], b"first.ttf"]
    );
    let font = |name: &str, size, bold| FontDesc {
        name: name.as_bytes().to_vec(),
        size,
        bold,
    };
    assert_eq!(language.copyright_font, font("Generals Font", 10, true));
    assert_eq!(language.message_font, font("Placard", 8, false));
    assert_eq!(language.tooltip_font_name, font("Arial", 9, false));
    // The rest of a quoted name is one token up to the quote.
    assert_eq!(
        language.draw_group_info_font,
        font("Arial Bold Italic", 11, false)
    );
    assert_eq!(language.credits_normal_font, FontDesc::default());
    assert_eq!(language.military_caption_delay_ms, 750);
    // 1 + (1600 / 800 - 1) * 0.5 = 1.5.
    assert_eq!(language.adjust_font_size(13, 1600), 19);
    assert_eq!(language.adjust_font_size(13, 640), 13);

    let bad = "Language\n  MessageFont = \" 8 No\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 2)));
}

#[test]
fn videos_follow_the_original() {
    let text = "\
Video Intro
  Filename = intro
  Comment = first
End
Video Outro
  Filename = outro
End
Video Intro
  Filename = intro2
End
Video intro
End
";
    let mut data = GameData::default();
    load(&mut data, text).unwrap();
    let names: Vec<_> = data.videos.iter().map(|v| &v.internal_name[..]).collect();
    assert_eq!(names, [&b"Intro"[..], b"Outro", b"intro"]);
    // A video defined again is replaced whole.
    assert_eq!(data.videos[0].filename, b"intro2");
    assert!(data.videos[0].comment_for_wb.is_empty());
}

#[test]
fn draw_group_info_follows_the_original() {
    let mut data = GameData::default();
    assert_eq!(data.draw_group_info.offset_x, Offset::Percent(-0.05));
    assert_eq!(data.draw_group_info.offset_y, Offset::Pixel(-10));
    let text = "\
DrawGroupInfo
  FontName = \"Courier New\"
  ColorForText = R:255 G:0 B:0 A:128
  DrawPositionXPixel = 4
  DrawPositionYPercent = 25%
End
";
    load(&mut data, text).unwrap();
    let info = &data.draw_group_info;
    assert_eq!(info.font_name, b"Courier New");
    assert_eq!(info.color_for_text, make_color(255, 0, 0, 128));
    assert_eq!(
        (info.offset_x, info.offset_y),
        (Offset::Pixel(4), Offset::Percent(0.25))
    );
    assert_eq!((info.font_size, info.drop_shadow_offset_x), (10, -1));
}

#[test]
fn header_templates_follow_the_original() {
    let text = "\
HeaderTemplate First
  Font = \"Arial\"
  Point = 12
End
HeaderTemplate Second
  Bold = Yes
End
HeaderTemplate First
  Point = 14
End
HeaderTemplate first
End
";
    let mut data = GameData::default();
    load(&mut data, text).unwrap();
    let names: Vec<_> = data.header_templates.iter().map(|t| &t.name[..]).collect();
    assert_eq!(names, [&b"first"[..], b"Second", b"First"]);
    let first = find_header_template(&data.header_templates, b"First").unwrap();
    assert_eq!(
        (&first.font_name[..], first.point, first.bold),
        (&b"Arial"[..], 14, false)
    );
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the English `Language.ini` and the video files. Reads only.
#[test]
fn parses_the_stock_language_and_videos() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut data = GameData::default();
    let files = [
        language_file_name("english"),
        b"Data\\INI\\Default\\Video.ini".to_vec(),
        b"Data\\INI\\Video.ini".to_vec(),
        b"Data\\INI\\DrawGroupInfo.ini".to_vec(),
        header_template_file_name("english"),
    ];
    for name in files {
        let mut bytes = Vec::new();
        fs.copy(&name, &mut bytes).unwrap().unwrap();
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {result:?}",
            String::from_utf8_lossy(&name)
        );
    }
    let language = &data.language;
    assert_eq!(language.unicode_font_name, b"Arial Unicode MS");
    assert!(language.local_fonts.is_empty());
    assert_eq!(language.military_caption_speed, 1);
    assert_eq!(
        language.default_window_font,
        FontDesc {
            name: b"Times New Roman".to_vec(),
            size: 14,
            bold: false
        }
    );
    assert_eq!(language.credits_title_font.size, 22);
    assert_eq!(data.videos.len(), 41);
    // Fifteen templates, the last defined first.
    assert_eq!(data.header_templates.len(), 15);
    let first = &data.header_templates[0];
    assert_eq!(first.name, b"Arial14BoldTemplate");
    assert_eq!(
        (&first.font_name[..], first.point, first.bold),
        (&b"Arial"[..], 14, true)
    );
    let info = &data.draw_group_info;
    assert!(!info.use_player_color);
    assert_eq!(
        (info.drop_shadow_offset_x, info.drop_shadow_offset_y),
        (1, 1)
    );
    assert_eq!(
        (info.offset_x, info.offset_y),
        (Offset::Percent(-20.0 * 0.01), Offset::Pixel(-10))
    );
    // An unquoted comment keeps its first word.
    let first = &data.videos[0];
    assert_eq!(
        (
            &first.internal_name[..],
            &first.filename[..],
            &first.comment_for_wb[..]
        ),
        (&b"Sizzle"[..], &b"sizzle_review"[..], &b"This"[..])
    );
}
