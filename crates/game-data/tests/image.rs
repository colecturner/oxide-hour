use oxide_hour_data::mouse::ICoord2D;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{ini_directory_files, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn mapped_images_follow_the_original() {
    let text = "\
MappedImage Button
  Texture = buttons.tga
  TextureWidth = 512
  TextureHeight = 256
  Coords = Left:128 Top:64 Right:192 Bottom:96
  Status = ROTATED_90_CLOCKWISE
End
MappedImage Early
  Coords = Left:1 Top:2 Right:5 Bottom:4
  TextureWidth = 100
End
MappedImage BUTTON
  Status = NONE
End
";
    let mut data = GameData::default();
    load(&mut data, text).unwrap();
    let images = &data.images;
    assert_eq!(images.images.len(), 2);
    // Found again without case, keeping the first name.
    let button = images.find(&mut data.name_keys, b"button").unwrap();
    assert_eq!(button.name, b"Button");
    assert_eq!(button.uv_coords, ([0.25, 0.25], [0.375, 0.375]));
    // Rotated: the size is swapped, and stays so.
    assert_eq!(button.image_size, ICoord2D { x: 32, y: 64 });
    assert_eq!(button.status, 0);
    // The texture size only applies to coordinates read after it.
    let early = images.find(&mut data.name_keys, b"Early").unwrap();
    assert_eq!(early.uv_coords, ([1.0, 2.0], [5.0, 4.0]));
    assert_eq!(early.image_size, ICoord2D { x: 4, y: 2 });
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the mapped images as `ImageCollection::load(512)` does, without a
/// user data directory. Reads only.
#[test]
fn parses_the_stock_mapped_images() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut files = ini_directory_files(&fs, b"Data\\INI\\MappedImages\\TextureSize_512").unwrap();
    files.extend(ini_directory_files(&fs, b"Data\\INI\\MappedImages\\HandCreated").unwrap());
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
    let images = &data.images.images;
    let rotated = images.values().filter(|i| i.status & 1 != 0).count();
    assert_eq!((files.len(), images.len(), rotated), (18, 1324, 5));
    let mut names: Vec<_> = images.values().map(|i| i.name.clone()).collect();
    names.sort();
    let first = data.images.find(&mut data.name_keys, &names[0]).unwrap();
    assert_eq!(first.name, b"Active-Checked");
    assert_eq!(first.filename, b"SCSmShellUserInterface512_001.tga");
    assert_eq!(first.image_size, ICoord2D { x: 22, y: 22 });
    assert_eq!(first.uv_coords.0, [279.0 / 512.0, 427.0 / 512.0]);
}
