use oxide_hour_data::window_transition::TRANSITION_STYLE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn window_transitions_follow_the_original() {
    let mut data = GameData::default();
    let text = "\
WindowTransition MainMenuFade
  FireOnce = Yes
  Window
    WinName = MainMenu.wnd:ButtonSinglePlayer
    Style = winfade
    FrameDelay = 3
  End
  Window
  End
End
";
    load(&mut data, text).unwrap();
    let group = &data.window_transitions[0];
    assert_eq!(group.name, b"MainMenuFade");
    assert!(group.fire_once);
    assert_eq!(group.windows.len(), 2);
    let window = &group.windows[0];
    assert_eq!(window.win_name, b"MainMenu.wnd:ButtonSinglePlayer");
    assert_eq!(TRANSITION_STYLE_NAMES[window.style], "WINFADE");
    assert_eq!(window.frame_delay, 3);
    // The constructor's defaults.
    assert_eq!(group.windows[1], Default::default());

    // A name already used, in any case, gets no group.
    let text = "WindowTransition MAINMENUFADE\nEnd\n";
    assert_eq!(load(&mut data, text), Err((IniErrorKind::InvalidData, 1)));
    let text = "WindowTransition Other\n  Window\n    Style = Spin\n  End\nEnd\n";
    assert_eq!(load(&mut data, text), Err((IniErrorKind::InvalidData, 3)));
}

#[test]
fn parses_the_stock_window_transitions() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut bytes = Vec::new();
    fs.copy(b"Data\\INI\\WindowTransitions.ini", &mut bytes)
        .unwrap()
        .unwrap();
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    let groups = &data.window_transitions;
    let windows: usize = groups.iter().map(|g| g.windows.len()).sum();
    assert_eq!((groups.len(), windows), (56, 381));
}
