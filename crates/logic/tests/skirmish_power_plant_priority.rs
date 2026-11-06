// `AISkirmishPlayer::processBaseBuilding`'s build-list selection: the
// automatic entry withdrawn, and a structural power plant forced before it
// when the player is short of power.
use iron_dunes_data::ai_data::BuildListInfo;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::dozer::choose_skirmish_build_entry;

const OBJECTS: &str = "\
Object PowerPlant
  KindOf = STRUCTURE FS_POWER
End
Object CashGenerator
  KindOf = STRUCTURE FS_POWER CASH_GENERATOR
End
Object Barracks
  KindOf = STRUCTURE
End
";

fn data() -> GameData {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

fn entry(name: &[u8], automatically_build: bool, num_rebuilds: u32) -> BuildListInfo {
    BuildListInfo {
        template_name: name.to_vec(),
        automatically_build,
        num_rebuilds,
        ..BuildListInfo::default()
    }
}

fn choose(
    data: &GameData,
    entries: &[BuildListInfo],
    under_powered: bool,
    power_under_construction: bool,
    built: &[usize],
) -> Option<usize> {
    choose_skirmish_build_entry(
        entries,
        &data.things,
        under_powered,
        power_under_construction,
        |index| built.contains(&index),
    )
}

/// `reference/ea-AISkirmishPlayer.cpp:212-219,247-252`: with insufficient
/// power the first structural power plant is forced ahead of the ordinary
/// automatic entry, whose plan differs from it.
#[test]
fn under_powered_chooses_the_power_plant() {
    let data = data();
    let entries = [entry(b"Barracks", true, 1), entry(b"PowerPlant", true, 1)];
    assert_eq!(choose(&data, &entries, true, false, &[]), Some(1));
}

/// `reference/ea-AISkirmishPlayer.cpp:212-219,247-252`: an automatic power
/// plant is forced even with enough power, because the automatic flag
/// satisfies the same condition as being short of power.
#[test]
fn a_powered_player_still_forces_an_automatic_power_plant() {
    let data = data();
    let entries = [entry(b"Barracks", true, 1), entry(b"PowerPlant", true, 1)];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(1));
}

/// `reference/ea-AISkirmishPlayer.cpp:212-222,238-245`: with enough power a
/// power plant marked not to build automatically leaves the first ordinary
/// automatic entry.
#[test]
fn powered_chooses_the_ordinary_entry_when_the_plant_is_not_automatic() {
    let data = data();
    let entries = [entry(b"Barracks", true, 1), entry(b"PowerPlant", false, 1)];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(0));
}

/// `reference/ea-AISkirmishPlayer.cpp:212-222,247-252`: an unpowered player
/// still takes a power plant marked not to build automatically, but a
/// powered one skips it with the other non-automatic entries.
#[test]
fn automatic_flag_controls_a_powered_power_plant() {
    let data = data();
    let entries = [entry(b"Barracks", true, 1), entry(b"PowerPlant", false, 1)];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(0));
    assert_eq!(choose(&data, &entries, true, false, &[]), Some(1));
}

/// `reference/ea-AISkirmishPlayer.cpp:247-252`: a power plant already under
/// construction suppresses the forced power plan, leaving the ordinary
/// entry.
#[test]
fn power_under_construction_suppresses_the_power_plan() {
    let data = data();
    let entries = [entry(b"Barracks", true, 1), entry(b"PowerPlant", true, 1)];
    assert_eq!(choose(&data, &entries, true, true, &[]), Some(0));
}

/// `reference/ea-AISkirmishPlayer.cpp:112-118,197-199,238-245`: empty and
/// unknown names, built entries and entries out of rebuilds are skipped;
/// the first automatic buildable entry remains the ordinary build.
#[test]
fn skips_invalid_built_and_unbuildable_entries() {
    let data = data();
    let entries = [
        entry(b"", true, 1),
        entry(b"NotAnObject", true, 1),
        entry(b"Barracks", true, 1),
        entry(b"Barracks", true, 0),
        entry(b"Barracks", true, 1),
        entry(b"Barracks", true, 1),
    ];
    assert_eq!(choose(&data, &entries, false, false, &[2]), Some(4));
}

/// `reference/ea-SidesList.h:265,386-389`: `Rebuilds = -1` parses into the
/// unsigned `0xffffffff`, the unlimited count, not zero, and an ordinary
/// entry with it is buildable.
#[test]
fn unlimited_rebuilds_are_buildable() {
    let data = data();
    let power_plant = [
        entry(b"Barracks", true, 1),
        entry(b"PowerPlant", true, u32::MAX),
    ];
    assert_eq!(choose(&data, &power_plant, false, false, &[0]), Some(1));

    let ordinary = [
        entry(b"Barracks", true, u32::MAX),
        entry(b"PowerPlant", true, 1),
    ];
    assert_eq!(choose(&data, &ordinary, false, false, &[1]), Some(0));
}

/// `reference/ea-AISkirmishPlayer.cpp:212-219`: a cash generator is also a
/// structural power plant, but it is excluded from the power plan; it can
/// still be the ordinary automatic build. A non-automatic one is skipped
/// entirely when powered.
#[test]
fn cash_generator_is_never_the_power_plan() {
    let data = data();
    let with_power_plant = [
        entry(b"CashGenerator", true, 1),
        entry(b"PowerPlant", true, 1),
    ];
    assert_eq!(choose(&data, &with_power_plant, true, false, &[]), Some(1));

    let without_power_plant = [
        entry(b"CashGenerator", false, 1),
        entry(b"Barracks", true, 1),
    ];
    assert_eq!(
        choose(&data, &without_power_plant, true, false, &[]),
        Some(1)
    );
}

/// `reference/ea-AISkirmishPlayer.cpp:212-241`: the power plan is
/// remembered before the `isBuildable` test, so an automatic power plant
/// with no rebuilds left is still forced ahead of the ordinary entry.
#[test]
fn an_unbuildable_power_plant_is_still_a_power_plan() {
    let data = data();
    let entries = [entry(b"PowerPlant", true, 0), entry(b"Barracks", true, 1)];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(0));
}
