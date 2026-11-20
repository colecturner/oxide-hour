use oxide_hour_data::eva::{name_to_message, EVA_MESSAGE_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn eva_events_follow_the_original() {
    let text = "\
EvaEvent lowpower
  Priority = 5
  TimeBetweenChecksMS = 1000
  SideSounds
    Side = America
    Sounds = A, B
  End
  SideSounds
    Side = China
  End
End
EvaEvent NotAMessage
  ExpirationTimeMS = 100
End
";
    let mut data = GameData::default();
    load(&mut data, text).unwrap();
    let eva = &data.eva;
    let low = eva.check_info(b"LOWPOWER").unwrap();
    assert_eq!(low.message, Some(0));
    assert_eq!(
        (
            low.priority,
            low.frames_between_checks,
            low.frames_to_expire
        ),
        (5, 30, 150)
    );
    assert_eq!(low.side_sounds.len(), 2);
    assert_eq!(low.side_sounds[0].sound_names, [b"A", b"B"]);
    // An unknown name is the invalid message, which any unknown name finds.
    let invalid = eva.check_info(b"Other").unwrap();
    assert_eq!((invalid.message, invalid.frames_to_expire), (None, 3));
    assert_eq!(invalid.frames_between_checks, 900);

    // A message defined again reads nothing, so its lines are read as
    // blocks.
    let again = "EvaEvent LowPower\n  Priority = 9\nEnd\n";
    assert_eq!(load(&mut data, again).map_err(|e| e.1), Err(2));
    assert_eq!(data.eva.check_info(b"LowPower").unwrap().priority, 5);
    let bad = "EvaEvent UnitLost\n  Sounds = x\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::UnknownToken, 2)));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads `Data\INI\Eva.ini` as `Eva::init` does. Reads only.
#[test]
fn parses_the_stock_eva_events() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut bytes = Vec::new();
    fs.copy(b"Data\\INI\\Eva.ini", &mut bytes).unwrap().unwrap();
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    let infos = &data.eva.check_infos;
    let sides: usize = infos.iter().map(|i| i.side_sounds.len()).sum();
    let undefined: Vec<_> = EVA_MESSAGE_NAMES
        .iter()
        .filter(|n| data.eva.check_info(n.as_bytes()).is_none())
        .collect();
    assert_eq!((infos.len(), sides), (49, 559));
    assert!(infos.iter().all(|i| i.message.is_some()));
    // The own and allied GPS scrambler and sneak attack launches have no
    // event.
    assert_eq!(
        undefined,
        [
            &"SUPERWEAPONLAUNCHED_OWN_GPS_SCRAMBLER",
            &"SUPERWEAPONLAUNCHED_ALLY_GPS_SCRAMBLER",
            &"SUPERWEAPONLAUNCHED_OWN_SNEAK_ATTACK",
            &"SUPERWEAPONLAUNCHED_ALLY_SNEAK_ATTACK"
        ]
    );
    assert_eq!(name_to_message(b"EVA_INVALID"), None);
    assert_eq!(name_to_message(b"unitlost"), Some(39));
}
