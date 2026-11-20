//! A map's `map.ini` (`INI_LOAD_CREATE_OVERRIDES`) over the global INI:
//! special powers and crates read the map's values into their final
//! override, upgrades are read into the stored template, and a weapon's
//! override is a copy nothing finds.

use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;

fn data(global: &str) -> GameData {
    let mut data = GameData::default();
    data.load_ini(global.as_bytes(), LoadType::Overwrite, None)
        .expect("the global INI");
    data
}

fn map(data: &mut GameData, ini: &str) {
    data.load_ini(ini.as_bytes(), LoadType::CreateOverrides, None)
        .expect("the map INI");
}

#[test]
fn a_special_power_override_changes_its_fields_but_not_its_id_or_academy_class() {
    let mut d = data(
        "SpecialPower SuperweaponA\n  ReloadTime = 1000\n  AcademyClassify = ACT_SUPERPOWER\nEnd\n\
         SpecialPower SuperweaponB\n  ReloadTime = 3000\nEnd\n",
    );
    let id = d.special_powers.find(b"SuperweaponA").unwrap().id;
    map(
        &mut d,
        "SpecialPower SuperweaponA\n  ReloadTime = 2000\n  AcademyClassify = ACT_NONE\nEnd\n\
         SpecialPower SuperweaponC\n  ReloadTime = 500\nEnd\n",
    );
    let a = d.special_powers.find(b"SuperweaponA").unwrap();
    assert_eq!((a.id, a.reload_time), (id, 60));
    assert_eq!(a.academy_classification, 2);
    // A map's new power takes the next ID.
    let c = d.special_powers.find(b"SuperweaponC").unwrap();
    assert_eq!(c.id, d.special_powers.next_id);
    assert_eq!(c.reload_time, 15);
    // Defining a power twice is still an error outside a map.
    assert!(d
        .load_ini(
            b"SpecialPower SuperweaponB\nEnd\n",
            LoadType::Overwrite,
            None
        )
        .is_err());
}

#[test]
fn a_weapon_override_is_read_and_dropped() {
    let mut d = data("Weapon GunA\n  PrimaryDamage = 10.0\nEnd\n");
    map(
        &mut d,
        "Weapon GunA\n  PrimaryDamage = 99.0\nEnd\nWeapon GunB\n  PrimaryDamage = 5.0\nEnd\n",
    );
    let key = d.name_keys.name_to_key(b"GunA");
    assert_eq!(d.weapons.get(key).unwrap().primary_damage, 10.0);
    assert_eq!(d.weapons.templates.len(), 2);
    let key = d.name_keys.name_to_key(b"GunB");
    assert_eq!(d.weapons.get(key).unwrap().primary_damage, 5.0);
    // The copy's fields are still checked.
    assert!(d
        .load_ini(
            b"Weapon GunA\n  NoSuchField = 1\nEnd\n",
            LoadType::CreateOverrides,
            None
        )
        .is_err());
}

#[test]
fn an_upgrade_and_a_crate_take_the_maps_values() {
    let mut d = data(
        "Upgrade Upgrade_A\n  BuildCost = 100\nEnd\n\
         CrateData CrateA\n  CreationChance = 0.5\nEnd\n",
    );
    map(
        &mut d,
        "Upgrade Upgrade_A\n  BuildCost = 250\nEnd\n\
         CrateData CrateA\n  CreationChance = 0.25\nEnd\n",
    );
    assert_eq!(
        d.upgrades
            .find(b"Upgrade_A", &mut d.name_keys)
            .unwrap()
            .cost,
        250
    );
    assert_eq!(d.crates.find(b"CrateA").unwrap().creation_chance, 0.25);
}
