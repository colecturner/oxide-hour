use oxide_hour_data::anim2d::{ANIM_2D_LOOP, ANIM_2D_MODE_NAMES};
use oxide_hour_data::color::make_color;
use oxide_hour_data::mouse::ICoord2D;
use oxide_hour_data::shell_menu::GAME_COLOR_UNDEFINED;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{ini_directory_files, IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

const IMAGES: &str = "\
MappedImage Spin000
End
MappedImage Spin001
End
MappedImage Single
End
";

#[test]
fn animations_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, IMAGES).unwrap();
    let text = "\
Animation Spinner
  NumberImages = 3
  ImageSequence = Spin
End
";
    // The sequence needs an image per frame.
    assert_eq!(load(&mut data, text), Err((IniErrorKind::InvalidData, 3)));
    let text = "\
Animation Two
  NumberImages = 3
  Image = Missing
  Image = SINGLE
  AnimationMode = ping_pong
  AnimationDelay = 100
End
Animation Spinner2
  NumberImages = 2
  ImageSequence = spin
End
";
    load(&mut data, text).unwrap();
    // The failed template stays, so it is listed, latest first.
    let names: Vec<_> = data.animations.iter().map(|t| &t.name[..]).collect();
    assert_eq!(names, [&b"Spinner2"[..], b"Two", b"Spinner"]);
    let two = &data.animations[1];
    // A missing image is skipped, leaving its frame for the next.
    assert!(two.images[0].is_some() && two.images[1].is_none());
    assert_eq!(ANIM_2D_MODE_NAMES[two.anim_mode], "PING_PONG");
    assert_eq!(two.frames_between_updates, 3);
    assert!(data.animations[0].images.iter().all(Option::is_some));
    assert_eq!(data.animations[2].anim_mode, ANIM_2D_LOOP);

    // A frame beyond the count, or an image before it, is invalid.
    let over = "Animation Over\n  NumberImages = 1\n  Image = Single\n  Image = Single\nEnd\n";
    assert_eq!(load(&mut data, over), Err((IniErrorKind::InvalidData, 4)));
    let early = "Animation Early\n  Image = Single\nEnd\n";
    assert_eq!(load(&mut data, early), Err((IniErrorKind::InvalidData, 2)));
    let none = "Animation NoFrames\n  NumberImages = 0\nEnd\n";
    assert_eq!(load(&mut data, none), Err((IniErrorKind::InvalidData, 2)));
    // A template defined again reads nothing; its lines are read as blocks.
    let again = "Animation Two\n  NumberImages = 1\nEnd\n";
    assert_eq!(load(&mut data, again).map_err(|e| e.1), Err(2));
}

#[test]
fn shell_menu_schemes_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, IMAGES).unwrap();
    let text = "\
ShellMenuScheme Main
  ImagePart
    Position = X:5 Y:6
    ImageName = single
  End
  ImagePart
    ImageName = Missing
  End
  LinePart
    EndPosition = X:10 Y:0
  End
End
ShellMenuScheme Other
End
ShellMenuScheme MAIN
  LinePart
    Width = 3
    Color = R:1 G:2 B:3 A:4
  End
End
";
    load(&mut data, text).unwrap();
    let schemes = &data.shell_menu_schemes;
    // Defined again (without case), a scheme is replaced and goes last.
    let names: Vec<_> = schemes.iter().map(|s| &s.name[..]).collect();
    assert_eq!(names, [&b"other"[..], b"main"]);
    let main = &schemes[1];
    assert!(main.images.is_empty());
    assert_eq!(
        (main.lines[0].width, main.lines[0].color),
        (3, make_color(1, 2, 3, 4))
    );
    let mut data = GameData::default();
    load(&mut data, IMAGES).unwrap();
    load(
        &mut data,
        &text[..text.find("ShellMenuScheme Other").unwrap()],
    )
    .unwrap();
    let main = &data.shell_menu_schemes[0];
    assert_eq!(main.images[0].position, ICoord2D { x: 5, y: 6 });
    assert!(main.images[0].image.is_some() && main.images[1].image.is_none());
    assert_eq!(
        (main.lines[0].width, main.lines[0].color),
        (1, GAME_COLOR_UNDEFINED)
    );
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the mapped images, then `Data\INI\Animation2D.ini` as
/// `Anim2DCollection::init` does. Reads only.
#[test]
fn parses_the_stock_animations() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut files = ini_directory_files(&fs, b"Data\\INI\\MappedImages\\TextureSize_512").unwrap();
    files.extend(ini_directory_files(&fs, b"Data\\INI\\MappedImages\\HandCreated").unwrap());
    files.push(b"Data\\INI\\Animation2D.ini".to_vec());
    files.push(b"Data\\INI\\Default\\ShellMenuScheme.ini".to_vec());
    files.push(b"Data\\INI\\ShellMenuScheme.ini".to_vec());
    let mut data = GameData::default();
    for name in &files {
        let mut bytes = Vec::new();
        fs.copy(name, &mut bytes).unwrap().unwrap();
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {result:?}",
            String::from_utf8_lossy(name)
        );
    }
    let animations = &data.animations;
    let frames: usize = animations.iter().map(|t| t.images.len()).sum();
    let empty: usize = animations
        .iter()
        .map(|t| t.images.iter().filter(|i| i.is_none()).count())
        .sum();
    // Every frame finds its image.
    assert_eq!((animations.len(), frames, empty), (14, 170, 0));
    // One shell menu scheme, empty.
    let schemes = &data.shell_menu_schemes;
    assert_eq!(schemes.len(), 1);
    assert_eq!(schemes[0].name, b"mainmenu");
    assert!(schemes[0].images.is_empty() && schemes[0].lines.is_empty());
}
