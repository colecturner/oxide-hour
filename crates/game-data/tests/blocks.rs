use iron_dunes_data::armor::{damage_type_from_name, DAMAGE_TYPE_NAMES};
use iron_dunes_data::science::SCIENCE_INVALID;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::{IniErrorKind, LoadType, XferCrc};
use iron_dunes_formats::vfs::FileSystem;
use std::path::Path;

fn load(data: &mut GameData, text: &str) -> Result<(), (IniErrorKind, u32)> {
    data.load_ini(text.as_bytes(), LoadType::Overwrite, None)
        .map_err(|error| (error.kind, error.line))
}

const SCIENCES: &str = "\
; comment
Science SCIENCE_A
  SciencePurchasePointCost = 0
  IsGrantable = No
  DisplayName = SCIENCE:A
END

Science SCIENCE_B
  PrerequisiteSciences = SCIENCE_A
  SciencePurchasePointCost = 1
  DisplayName = SCIENCE:B
  Description = CONTROLBAR:B
End
Science SCIENCE_C
  PrerequisiteSciences = None
end
Science SCIENCE_D
  PrerequisiteSciences = SCIENCE_B SCIENCE_C SCIENCE_A
End
";

#[test]
fn sciences_key_names_in_order_and_compute_roots() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let sciences = &data.sciences.sciences;
    assert_eq!(sciences.len(), 4);
    let a = &sciences[0];
    assert_eq!(a.science, 1);
    assert!(!a.grantable);
    assert_eq!(a.name.as_deref(), Some(b"SCIENCE:A".as_slice()));
    assert_eq!(a.root_sciences, [1]);
    let b = &sciences[1];
    assert_eq!(
        (b.science, b.purchase_point_cost, b.grantable),
        (2, 1, true)
    );
    assert_eq!(b.prerequisite_sciences, [1]);
    assert_eq!(b.root_sciences, [1]);
    assert_eq!(b.description.as_deref(), Some(b"CONTROLBAR:B".as_slice()));
    assert!(sciences[2].prerequisite_sciences.is_empty());
    assert_eq!(sciences[2].root_sciences, [3]);
    assert_eq!(sciences[3].prerequisite_sciences, [2, 3, 1]);
    assert_eq!(sciences[3].root_sciences, [1, 3]);
    assert_eq!(data.name_keys.key_to_name(4), Some(b"SCIENCE_D".as_slice()));
    assert_ne!(sciences[0].science, SCIENCE_INVALID);
}

#[test]
fn science_errors_follow_the_original() {
    let mut data = GameData::default();
    let duplicate = "Science S\nEnd\nScience S\nEnd\n";
    assert_eq!(
        load(&mut data, duplicate),
        Err((IniErrorKind::InvalidData, 3))
    );

    // An unknown prerequisite still allocates its name key first.
    let mut data = GameData::default();
    let unknown = "Science S\n  PrerequisiteSciences = MISSING\nEnd\n";
    assert_eq!(
        load(&mut data, unknown),
        Err((IniErrorKind::InvalidData, 2))
    );
    assert_eq!(data.name_keys.next_id(), 3);

    // A science cannot require itself: it is not yet known while parsing.
    let mut data = GameData::default();
    let own = "Science S\n  PrerequisiteSciences = S\nEnd\n";
    assert_eq!(load(&mut data, own), Err((IniErrorKind::InvalidData, 2)));

    let mut data = GameData::default();
    let field = "Science S\n  Prerequisitesciences = None\nEnd\n";
    assert_eq!(load(&mut data, field), Err((IniErrorKind::UnknownToken, 2)));
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "Science S\n  IsGrantable = 1\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "Science S\n  IsGrantable = YES\n"),
        Err((IniErrorKind::MissingEndToken, 3))
    );

    let mut data = GameData::default();
    let overrides = data.load_ini(b"Science S\nEnd\n", LoadType::CreateOverrides, None);
    assert_eq!(overrides.unwrap_err().kind, IniErrorKind::NotPorted);
}

#[test]
fn ranks_must_be_defined_in_order() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let ranks = "\
Rank 1
  RankName = RANK:1
  SkillPointsNeeded = 0
  SciencesGranted = SCIENCE_A SCIENCE_B
  SciencePurchasePointsGranted = 1
End
Rank 2
  SkillPointsNeeded = 200
  SciencesGranted = SCIENCE_C None SCIENCE_D
  SciencePurchasePointsGranted = -1
End
";
    load(&mut data, ranks).unwrap();
    let ranks = &data.ranks.ranks;
    assert_eq!(ranks.len(), 2);
    assert_eq!(ranks[0].name.as_deref(), Some(b"RANK:1".as_slice()));
    assert_eq!(ranks[0].sciences_granted, [1, 2]);
    assert_eq!(ranks[0].science_purchase_points_granted, 1);
    assert_eq!(ranks[1].skill_points_needed, 200);
    assert!(ranks[1].sciences_granted.is_empty());
    // %u wraps "-1"; the field is a signed Int.
    assert_eq!(ranks[1].science_purchase_points_granted, -1);

    assert_eq!(
        load(&mut data, "Rank 4\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        load(&mut data, "Rank x\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(load(&mut data, "Rank 3\nEnd\n"), Ok(()));
}

#[test]
fn armor_coefficients_are_percentages_and_redefinition_starts_over() {
    assert_eq!(DAMAGE_TYPE_NAMES.len(), 38);
    assert_eq!(damage_type_from_name(b"armor_piercing"), Some(2));
    assert_eq!(damage_type_from_name(b"FLESHY_SNIPER"), None);

    let mut data = GameData::default();
    let text = "\
Armor Tank
  Armor = Default 50%
  Armor = CRUSH 200%
  Armor = small_arms 12.5
End
Armor Infantry
  Armor = SNIPER 0%
End
";
    load(&mut data, text).unwrap();
    let tank = &data.armor.templates[&1];
    assert_eq!(tank.damage_coefficient[0], 0.5);
    assert_eq!(tank.damage_coefficient[1], 2.0);
    assert_eq!(tank.damage_coefficient[3], 0.125);
    assert_eq!(data.armor.templates[&2].damage_coefficient[8], 0.0);
    assert_eq!(data.armor.templates[&2].damage_coefficient[0], 1.0);

    load(&mut data, "Armor Tank\n  Armor = LASER 10%\nEnd\n").unwrap();
    let tank = &data.armor.templates[&1];
    assert_eq!(tank.damage_coefficient[0], 1.0);
    assert_eq!(tank.damage_coefficient[7], 0.1);

    let unknown = "Armor X\n  Armor = FLESHY_SNIPER 10%\nEnd\n";
    assert_eq!(
        load(&mut data, unknown),
        Err((IniErrorKind::InvalidData, 2))
    );
    let missing = "Armor X\n  Armor = LASER\nEnd\n";
    assert_eq!(
        load(&mut data, missing),
        Err((IniErrorKind::InvalidData, 2))
    );
}

#[test]
fn block_types_are_matched_case_sensitively() {
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "\n\narmor X\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 3))
    );
    assert_eq!(
        load(&mut data, "Weapon X\nEnd\n"),
        Err((IniErrorKind::NotPorted, 1))
    );
}

#[test]
fn loading_feeds_the_ini_crc_like_the_line_reader() {
    let mut crc = XferCrc::new();
    let mut data = GameData::default();
    data.load_ini(SCIENCES.as_bytes(), LoadType::Overwrite, Some(&mut crc))
        .unwrap();
    let mut whole = XferCrc::new();
    iron_dunes_formats::ini::crc_file(&mut whole, SCIENCES.as_bytes());
    assert_eq!(crc.crc(), whole.crc());
}

fn read(fs: &mut FileSystem, name: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let found = fs.copy(name, &mut data).unwrap();
    assert!(found.is_some(), "missing {}", String::from_utf8_lossy(name));
    data
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Loads the stock files these blocks come from, in engine order. Reads only.
#[test]
fn parses_stock_science_rank_and_armor_files() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut data = GameData::default();
    for name in [
        b"Data\\INI\\Default\\Science.ini".as_slice(),
        b"Data\\INI\\Science.ini",
        b"Data\\INI\\Rank.ini",
        b"Data\\INI\\Armor.ini",
    ] {
        let bytes = read(&mut fs, name);
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {:?}",
            String::from_utf8_lossy(name),
            result
        );
    }
    let key = |data: &mut GameData, name: &[u8]| data.name_keys.name_to_key(name);
    eprintln!(
        "{} sciences, {} ranks, {} armors, next name key {}",
        data.sciences.sciences.len(),
        data.ranks.ranks.len(),
        data.armor.templates.len(),
        data.name_keys.next_id()
    );
    // Nothing allocates a name key before Science.ini in the original, so
    // the first science receives key 1 there too.
    assert_eq!(data.sciences.sciences[0].science, 1);
    assert_eq!(data.ranks.ranks.len(), 5);

    let human = key(&mut data, b"HumanArmor");
    let human = &data.armor.templates[&human];
    assert_eq!(
        human.damage_coefficient[damage_type_from_name(b"CRUSH").unwrap()],
        2.0
    );
    assert_eq!(
        human.damage_coefficient[damage_type_from_name(b"ARMOR_PIERCING").unwrap()],
        0.1
    );
    let none = key(&mut data, b"NoArmor");
    let none = &data.armor.templates[&none];
    assert_eq!(
        none.damage_coefficient[damage_type_from_name(b"HAZARD_CLEANUP").unwrap()],
        0.0
    );
}
