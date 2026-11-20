use oxide_hour_data::mouse::{ICoord2D, Mouse, CURSOR_NAMES, RM_W3D, RM_WINDOWS};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn mouse_follows_the_original() {
    assert_eq!(Mouse::new(false).current_redraw_mode, RM_W3D);
    let mut data = GameData::default();
    assert_eq!(data.mouse.current_redraw_mode, RM_WINDOWS);
    let text = "\
Mouse
  TooltipFontName = Arial
  TooltipWidth = 20%
  CursorMode = 2
  DragTolerance3D = 5
End
MouseCursor attackmove
  Texture = SCCAttMove
  HotSpot = X:3 Y:-4
  Directions = 8
End
MouseCursor NotACursor
";
    load(&mut data, text).unwrap();
    let mouse = &data.mouse;
    assert_eq!(mouse.tooltip_font_name, b"Arial");
    assert_eq!(
        (mouse.tooltip_width, mouse.current_redraw_mode),
        (20.0 * 0.01, 2)
    );
    assert_eq!(mouse.drag_tolerance_3d, 5);
    assert_eq!(mouse.tooltip_color_background.alpha, 127);
    let index = Mouse::cursor_index(b"AttackMove").unwrap();
    assert_eq!(CURSOR_NAMES[index], "AttackMove");
    let cursor = &mouse.cursor_info[index];
    assert_eq!(cursor.cursor_name, b"attackmove");
    assert_eq!(cursor.hot_spot_position, ICoord2D { x: 3, y: -4 });
    assert_eq!(
        (cursor.num_directions, cursor.num_frames, cursor.fps),
        (8, 1, 20.0)
    );
    // An unknown cursor reads nothing: its fields are read as blocks.
    let unknown = "MouseCursor NotACursor\n  Frames = 2\nEnd\n";
    assert_eq!(load(&mut data, unknown).map_err(|e| e.1), Err(2));
    let bad = "Mouse\n  Unknown = 1\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::UnknownToken, 2)));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads `Data\INI\Mouse.ini` as `Mouse::parseIni` does. Reads only.
#[test]
fn parses_the_stock_mouse() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut bytes = Vec::new();
    fs.copy(b"Data\\INI\\Mouse.ini", &mut bytes)
        .unwrap()
        .unwrap();
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    let mouse = &data.mouse;
    let named = mouse
        .cursor_info
        .iter()
        .filter(|c| !c.cursor_name.is_empty())
        .count();
    let unnamed: Vec<_> = CURSOR_NAMES
        .iter()
        .zip(&mouse.cursor_info)
        .filter(|(_, c)| c.cursor_name.is_empty())
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(named, 37);
    assert_eq!(unnamed, ["None", "Build", "InvalidBuild"]);
    assert_eq!(mouse.current_redraw_mode, RM_WINDOWS);
    assert_eq!(
        (&mouse.tooltip_font_name[..], mouse.tooltip_font_size),
        (&b"Arial"[..], 8)
    );
    assert_eq!(
        (
            mouse.drag_tolerance,
            mouse.drag_tolerance_3d,
            mouse.drag_tolerance_ms
        ),
        (25, 25, 250)
    );
    let normal = &mouse.cursor_info[Mouse::cursor_index(b"Normal").unwrap()];
    assert_eq!(normal.texture_name, b"SCCPointer");
}
