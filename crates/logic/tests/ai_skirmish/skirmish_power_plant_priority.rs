// `AISkirmishPlayer::processBaseBuilding`'s build-list selection: the
// automatic entry withdrawn, and a structural power plant forced before it
// when the player is short of power.
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::dozer::choose_skirmish_build_entry;
use oxide_hour_map::sides::BuildListInfo;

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
ObjectReskin PowerPlantReskin PowerPlant
End
";

fn data() -> GameData {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

fn entry(name: &[u8], automatically_build: bool, num_rebuilds: i32) -> BuildListInfo {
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
        |_| true,
        |_, _| Ok(Some(true)),
    )
    .unwrap()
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

/// `reference/ea-SidesList.h:265,386-389`: `Rebuilds = -1` is the unlimited
/// count, not zero, and an ordinary entry with it is buildable.
#[test]
fn unlimited_rebuilds_are_buildable() {
    let data = data();
    let power_plant = [entry(b"Barracks", true, 1), entry(b"PowerPlant", true, -1)];
    assert_eq!(choose(&data, &power_plant, false, false, &[0]), Some(1));

    let ordinary = [entry(b"Barracks", true, -1), entry(b"PowerPlant", true, 1)];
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

/// `reference/ea-AISkirmishPlayer.cpp:204-211`: a priority entry is chosen
/// even when it comes after an ordinary one, and even with no rebuilds left
/// and `AutomaticallyBuild = No`; neither gate applies to priority entries.
#[test]
fn a_priority_entry_ignores_order_rebuilds_and_the_automatic_flag() {
    let data = data();
    let entries = [
        entry(b"Barracks", true, 1),
        BuildListInfo {
            priority_build: true,
            ..entry(b"Barracks", false, 0)
        },
    ];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(1));
}

/// `reference/ea-AISkirmishPlayer.cpp:247-252`: a different power plan
/// overrides a priority entry, still provided no power plant is under
/// construction.
#[test]
fn a_different_power_plan_overrides_a_priority_entry() {
    let data = data();
    let entries = [
        BuildListInfo {
            priority_build: true,
            ..entry(b"Barracks", false, 0)
        },
        entry(b"PowerPlant", true, 1),
    ];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(1));
    assert_eq!(choose(&data, &entries, false, true, &[]), Some(0));
}

/// `reference/ea-ThingTemplate.cpp:1478-1509`: an equivalent power plan does
/// not override the priority entry (here the same plan reskinned).
#[test]
fn an_equivalent_power_plan_does_not_override_the_priority_entry() {
    let data = data();
    let entries = [
        BuildListInfo {
            priority_build: true,
            ..entry(b"PowerPlantReskin", false, 0)
        },
        entry(b"PowerPlant", true, 1),
    ];
    assert_eq!(choose(&data, &entries, false, false, &[]), Some(0));
}

/// `reference/ea-AISkirmishPlayer.cpp:200-203`: an unsafe location skips
/// both the priority and the ordinary entry before either is remembered.
#[test]
fn an_unsafe_location_skips_priority_and_ordinary_entries() {
    let data = data();
    let entries = [
        BuildListInfo {
            priority_build: true,
            ..entry(b"Barracks", false, 0)
        },
        entry(b"PowerPlant", true, 1),
    ];
    let choose = |unsafe_index: Option<usize>| {
        choose_skirmish_build_entry(
            &entries,
            &data.things,
            true,
            false,
            |_| false,
            |index| Some(index) != unsafe_index,
            |_, _| Ok(Some(true)),
        )
        .unwrap()
    };
    assert_eq!(choose(Some(0)), Some(1));
    assert_eq!(choose(Some(1)), Some(0));
    assert_eq!(
        choose_skirmish_build_entry(
            &entries,
            &data.things,
            true,
            false,
            |_| false,
            |index| index != 0 && index != 1,
            |_, _| Ok(Some(true)),
        )
        .unwrap(),
        None
    );
}

/// `reference/ea-AISkirmishPlayer.cpp:220-245`: the ordinary entry needs a
/// dozer that can make it, and only then its rebuild count; priority is
/// remembered before either test.
#[test]
fn ordinary_entries_need_a_dozer_that_can_build_them() {
    let data = data();
    let entries = [entry(b"Barracks", true, 1), entry(b"Barracks", true, 1)];
    let choose = |barracks_can_build: Option<bool>| {
        choose_skirmish_build_entry(
            &entries,
            &data.things,
            false,
            false,
            |_| false,
            |_| true,
            |index, _| {
                Ok(if index == 0 {
                    barracks_can_build
                } else {
                    Some(true)
                })
            },
        )
        .unwrap()
    };
    assert_eq!(choose(Some(true)), Some(0));
    assert_eq!(choose(Some(false)), Some(1));
    assert_eq!(choose(None), Some(1));
}

/// `reference/ea-AISkirmishPlayer.cpp:224-245` (the retail binary passes the
/// chosen `bldgPlan` to `canMakeUnit` at 0x76ba2d): each ordinary entry's
/// dozer is asked about the plan chosen so far, not the entry's own. A null
/// plan is `CANMAKE_NO_PREREQ`, so with no priority entry ahead no ordinary
/// entry is taken; after one, the dozer is asked about the priority plan.
#[test]
fn the_dozer_is_asked_about_the_plan_chosen_so_far() {
    let data = data();
    let barracks = data.things.find_index(b"Barracks");
    let mut asked = Vec::new();
    let mut choose = |entries: &[BuildListInfo]| {
        choose_skirmish_build_entry(
            entries,
            &data.things,
            false,
            false,
            |_| false,
            |_| true,
            |index, chosen| {
                asked.push((index, chosen));
                Ok(Some(chosen.is_some()))
            },
        )
        .unwrap()
    };
    let ordinary = [entry(b"Barracks", true, 1), entry(b"Barracks", true, 1)];
    assert_eq!(choose(&ordinary), None);
    let priority = [
        entry(b"Barracks", true, 1),
        BuildListInfo {
            priority_build: true,
            ..entry(b"Barracks", false, 1)
        },
        entry(b"Barracks", true, 1),
    ];
    assert_eq!(choose(&priority), Some(1));
    assert_eq!(asked, [(0, None), (1, None), (0, None), (2, barracks)]);
}
