use oxide_hour_data::command::{COMMAND_OPTION_NAMES, GUI_COMMAND_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{engine_ini_crc, IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

const BUTTONS: &str = "\
Object Tank
End
Upgrade Upgrade_Armor
End
CommandButton Command_BuildTank
  Command = unit_build
  Object = Tank
  Options = OK_FOR_MULTI_SELECT NOT_QUEUEABLE
  Upgrade = Upgrade_Armor
  WeaponSlot = SECONDARY
  RadiusCursorType = GUARD_AREA
  ButtonBorderType = BUILD
  TextLabel = CONTROLBAR:Tank
  UnitSpecificSound = NoSound
End
CommandButton Command_Stop
  Command = STOP
  Object = Missing
End
CommandSet TankFactory
  1 = Command_BuildTank
  18 = Command_Stop
End
";

#[test]
fn command_buttons_and_sets_follow_the_original() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    assert_eq!(load(&mut data, BUTTONS), Ok(()));
    let commands = &data.commands;
    let build = &commands.buttons[0];
    assert_eq!(GUI_COMMAND_NAMES[build.command], "UNIT_BUILD");
    assert_eq!(build.thing_template, data.things.find_index(b"Tank"));
    let bit = |name| {
        1 << COMMAND_OPTION_NAMES
            .iter()
            .position(|&n| n == name)
            .unwrap()
    };
    assert_eq!(
        build.options,
        bit("OK_FOR_MULTI_SELECT") | bit("NOT_QUEUEABLE")
    );
    assert!(build.upgrade_template.is_some());
    assert_eq!(
        (build.weapon_slot, build.border, build.radius_cursor),
        (1, 1, 4)
    );
    assert_eq!(build.text_label, b"CONTROLBAR:Tank");
    assert_eq!(build.max_shots_to_fire, 0x7fff_ffff);
    // An unknown object is no template.
    assert_eq!(commands.buttons[1].thing_template, None);
    let set = &commands.sets[0];
    assert_eq!(set.buttons[0], Some(0));
    assert_eq!(set.buttons[17], Some(1));
    assert_eq!(set.buttons[1..17], [None; 16]);

    // A button read again keeps what it had; a set defined twice, or
    // naming an unknown button, is invalid.
    assert_eq!(
        load(
            &mut data,
            "CommandButton Command_Stop\n  TextLabel = X\nEnd\n"
        ),
        Ok(())
    );
    assert_eq!(data.commands.buttons.len(), 2);
    assert_eq!(GUI_COMMAND_NAMES[data.commands.buttons[1].command], "STOP");
    assert_eq!(
        load(&mut data, "CommandSet TankFactory\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        load(&mut data, "CommandSet Other\n  2 = Command_Nope\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    assert_eq!(
        load(&mut data, "CommandButton B\n  Command = FLY\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    assert_eq!(
        load(&mut data, "CommandSet Big\n  19 = Command_Stop\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 2))
    );

    // A map's override reads over a copy of the set, which takes its
    // place: unnamed positions keep the set's buttons.
    let sets = data.commands.sets.len();
    assert_eq!(
        data.load_ini(
            b"CommandSet TankFactory\n  1 = Command_Stop\nEnd\n",
            LoadType::CreateOverrides,
            None
        )
        .map_err(|e| e.kind),
        Ok(())
    );
    assert_eq!(data.commands.sets.len(), sets);
    let set = &data.commands.sets[0];
    assert_eq!((set.buttons[0], set.buttons[17]), (Some(1), Some(1)));
    // What an override read before a failure stands.
    assert_eq!(
        data.load_ini(
            b"CommandSet TankFactory\n  2 = Command_BuildTank\n  3 = Command_Nope\nEnd\n",
            LoadType::CreateOverrides,
            None
        )
        .map_err(|e| e.kind),
        Err(IniErrorKind::InvalidData)
    );
    assert_eq!(data.commands.sets[0].buttons[1], Some(0));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Every startup INI file, then `ControlBar::init`'s. Reads only.
#[test]
fn parses_the_stock_command_buttons_and_sets() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut files = engine_ini_crc(&mut fs).unwrap().files;
    files.extend([
        b"Data\\INI\\Default\\CommandButton.ini".to_vec(),
        b"Data\\INI\\CommandButton.ini".to_vec(),
        b"Data\\INI\\CommandSet.ini".to_vec(),
    ]);
    let mut data = GameData::default();
    for name in files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        let mut bytes = Vec::new();
        let found = fs.copy(&name, &mut bytes).unwrap();
        assert!(
            found.is_some(),
            "missing {}",
            String::from_utf8_lossy(&name)
        );
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {:?}",
            String::from_utf8_lossy(&name),
            result
        );
    }
    let commands = &data.commands;
    let missing_objects = commands
        .buttons
        .iter()
        .filter(|b| GUI_COMMAND_NAMES[b.command] == "UNIT_BUILD" && b.thing_template.is_none())
        .count();
    assert_eq!((commands.buttons.len(), commands.sets.len()), (820, 472));
    // Every unit build button finds its object.
    assert_eq!(missing_objects, 0);
}
