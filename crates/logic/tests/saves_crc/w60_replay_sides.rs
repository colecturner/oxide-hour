// The Kana replay's start state: `populateRandomSideAndColor` must use the
// same eligible template list, RNG draws and slot order as the retail build.
// The reference is `target/retail-traces/kana/DebugLogFile_Instance02.txt`
// lines 832-843 (template indices 3, 10, 8, 6 and colors 0, 4, 6, 1) plus
// the object ownership in `frames/DebugFrame_000100.txt`.
use oxide_hour_core::random::Random;
use oxide_hour_data::challenge::GeneralPersona;
use oxide_hour_data::multiplayer::MultiplayerColor;
use oxide_hour_data::player_template::PlayerTemplate;
use oxide_hour_data::GameData;
use oxide_hour_formats::game_info::{
    parse_ascii_string_to_game_info, parse_ascii_string_to_game_info_with_labels, GameInfoLimits,
    GameInfoPaths, SlotLabels, SlotState,
};
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::replay_slots::{
    check_for_duplicate_colors, populate_random_side_and_color, populate_random_start_position,
    StartSpotLayout,
};
use std::path::PathBuf;

const KANA_OPTIONS: &[u8] = b"US=1;M=03maps/tournamentb;MC=8771BBC9;MS=165576;SD=5498875;C=100;SR=0;SC=10000;O=N;S=HKana,1AD69000,8088,FT,-1,-1,0,0,1:HErbolat,1A6F5000,8088,FT,-1,-1,-1,1,1:HHulk,1ADF2000,8088,FT,-1,-1,3,1,1:CH,-1,-1,1,0:X:X:X:X:;";

/// The stock `PlayerTemplate.ini` definition order (the store order retail's
/// `getNthPlayerTemplate` indexes). `FactionCivilian` and `FactionObserver`
/// have no starting building; every general except the boss is unlocked by
/// `ChallengeMode.ini`.
const STOCK_TEMPLATES: &[(&str, &str, bool)] = &[
    ("FactionCivilian", "", true),
    ("FactionObserver", "", true),
    ("FactionAmerica", "AmericaCommandCenter", true),
    ("FactionChina", "ChinaCommandCenter", true),
    ("FactionGLA", "GLACommandCenter", true),
    (
        "FactionAmericaSuperWeaponGeneral",
        "SupW_AmericaCommandCenter",
        false,
    ),
    (
        "FactionAmericaLaserGeneral",
        "Lazr_AmericaCommandCenter",
        false,
    ),
    (
        "FactionAmericaAirForceGeneral",
        "AirF_AmericaCommandCenter",
        false,
    ),
    ("FactionChinaTankGeneral", "Tank_ChinaCommandCenter", false),
    (
        "FactionChinaInfantryGeneral",
        "Infa_ChinaCommandCenter",
        false,
    ),
    ("FactionChinaNukeGeneral", "Nuke_ChinaCommandCenter", false),
    ("FactionGLAToxinGeneral", "Chem_GLACommandCenter", false),
    (
        "FactionGLADemolitionGeneral",
        "Demo_GLACommandCenter",
        false,
    ),
    ("FactionGLAStealthGeneral", "Slth_GLACommandCenter", false),
    ("FactionBossGeneral", "Boss_CommandCenter", false),
];

/// The `ChallengeMode.ini` personas that lock `FactionBossGeneral` (and the
/// two trailing personas with no template) while every other general starts
/// enabled.
const STOCK_PERSONAS: &[(&str, bool)] = &[
    ("FactionAmericaAirForceGeneral", true),
    ("FactionGLAToxinGeneral", true),
    ("FactionChinaNukeGeneral", true),
    ("FactionAmericaSuperWeaponGeneral", true),
    ("FactionChinaTankGeneral", true),
    ("FactionAmericaLaserGeneral", true),
    ("FactionGLAStealthGeneral", true),
    ("FactionChinaInfantryGeneral", true),
    ("FactionGLADemolitionGeneral", true),
    ("FactionBossGeneral", false),
    ("", false),
    ("", false),
];

fn stock_data() -> GameData {
    let mut data = GameData::default();
    for (name, building, old_faction) in STOCK_TEMPLATES {
        let name_key = data.name_keys.name_to_key(name.as_bytes());
        data.player_templates.templates.push(PlayerTemplate {
            name_key,
            starting_building: building.as_bytes().to_vec(),
            old_faction: *old_faction,
            playable_side: !building.is_empty(),
            ..Default::default()
        });
    }
    for (index, (template, enabled)) in STOCK_PERSONAS.iter().enumerate() {
        data.challenge_generals.position[index] = GeneralPersona {
            starts_enabled: *enabled,
            player_template_name: template.as_bytes().to_vec(),
            ..Default::default()
        };
    }
    data.multiplayer.colors = vec![MultiplayerColor::default(); 8];
    data
}

fn template_name(data: &GameData, index: i32) -> String {
    let key = data.player_templates.templates[index as usize].name_key;
    String::from_utf8_lossy(data.name_keys.key_to_name(key).unwrap()).into_owned()
}

#[test]
fn kana_replay_random_factions_and_colors_match_retail() {
    let data = stock_data();
    let mut game = parse_ascii_string_to_game_info(KANA_OPTIONS).expect("Kana GameInfo");

    // `GameSlot::setState(SLOT_BRUTAL_AI)` fetches `GUI:HardAI`, which is
    // "Hard Army" in the stock English string table. The player dictionary
    // uses this as `playerDisplayName`.
    assert_eq!(game.slots[3].state, SlotState::BrutalAi);
    assert_eq!(game.slots[3].name_text(), "Hard Army");

    check_for_duplicate_colors(&mut game, &data);
    for slot in &mut game.slots {
        if slot.is_occupied() {
            slot.save_off_original_info();
        }
    }

    let seed = game.seed as u32;
    let mut random = Random::new(seed);
    populate_random_side_and_color(&mut game, &data, seed, &mut random);

    // DebugLogFile_Instance02.txt: "Setting playerTemplateIdx 0 to 3",
    // "... 1 to 10", "... 2 to 8", "... 3 to 6".
    assert_eq!(game.slots[0].player_template, 3);
    assert_eq!(game.slots[1].player_template, 10);
    assert_eq!(game.slots[2].player_template, 8);
    assert_eq!(game.slots[3].player_template, 6);
    assert_eq!(
        template_name(&data, game.slots[0].player_template),
        "FactionChina"
    );
    assert_eq!(
        template_name(&data, game.slots[1].player_template),
        "FactionChinaNukeGeneral"
    );
    assert_eq!(
        template_name(&data, game.slots[2].player_template),
        "FactionChinaTankGeneral"
    );
    assert_eq!(
        template_name(&data, game.slots[3].player_template),
        "FactionAmericaLaserGeneral"
    );

    // The same log lines: "Setting color 0 to 0", "1 to 4", "2 to 6",
    // "3 to 1".
    assert_eq!(game.slots[0].color, 0);
    assert_eq!(game.slots[1].color, 4);
    assert_eq!(game.slots[2].color, 6);
    assert_eq!(game.slots[3].color, 1);
}

#[test]
fn kana_replay_start_positions_match_retail() {
    let data = stock_data();
    let mut game = parse_ascii_string_to_game_info(KANA_OPTIONS).expect("Kana GameInfo");
    check_for_duplicate_colors(&mut game, &data);
    for slot in &mut game.slots {
        if slot.is_occupied() {
            slot.save_off_original_info();
        }
    }
    let seed = game.seed as u32;
    let mut random = Random::new(seed);
    populate_random_side_and_color(&mut game, &data, seed, &mut random);

    // The header already assigns Kana Player_1 (0), Hulk Player_4 (3) and
    // Hard Army Player_2 (1). Erbolat's only free spot is Player_3 (2).
    let layout = StartSpotLayout::new(
        4,
        vec![
            Some([0.0, 0.0]),
            Some([100.0, 0.0]),
            Some([0.0, 100.0]),
            Some([100.0, 100.0]),
        ],
    );
    populate_random_start_position(&mut game, &layout, &mut random);

    assert_eq!(game.slots[0].start_pos, 0);
    assert_eq!(game.slots[1].start_pos, 2);
    assert_eq!(game.slots[2].start_pos, 3);
    assert_eq!(game.slots[3].start_pos, 1);
}

#[test]
fn a_caller_can_supply_localized_slot_labels() {
    let labels = SlotLabels {
        brutal_ai: "Custom Hard AI".encode_utf16().collect(),
        ..Default::default()
    };
    let info = parse_ascii_string_to_game_info_with_labels(
        KANA_OPTIONS,
        GameInfoLimits::default(),
        &GameInfoPaths::default(),
        &labels,
    )
    .expect("Kana GameInfo");
    assert_eq!(info.slots[3].name_text(), "Custom Hard AI");
}

#[test]
fn the_stock_installation_locks_the_boss_general() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: OXIDE_HOUR_INSTALL is absent");
        return;
    };
    let game = PathBuf::from(game);
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    let mut fs = FileSystem::open(&game, base.as_deref()).expect("installation");
    let mut data = GameData::default();
    for name in [
        &b"Data\\INI\\Default\\Science.ini"[..],
        b"Data\\INI\\Science.ini",
        b"Data\\INI\\Default\\Multiplayer.ini",
        b"Data\\INI\\Multiplayer.ini",
        b"Data\\INI\\Default\\PlayerTemplate.ini",
        b"Data\\INI\\PlayerTemplate.ini",
        b"Data\\INI\\ChallengeMode.ini",
    ] {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes).expect("read INI").is_none() {
            eprintln!("skipped: {} is absent", String::from_utf8_lossy(name));
            return;
        }
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|error| panic!("{}: {error:?}", String::from_utf8_lossy(name)));
    }
    // The real INI order is the order `getNthPlayerTemplate` indexes:
    // civilian, observer, the three base factions, then nine generals and
    // the boss.
    assert_eq!(data.player_templates.templates.len(), 15);
    assert_eq!(template_name(&data, 3), "FactionChina");
    assert_eq!(template_name(&data, 10), "FactionChinaNukeGeneral");
    assert_eq!(template_name(&data, 8), "FactionChinaTankGeneral");
    assert_eq!(template_name(&data, 6), "FactionAmericaLaserGeneral");
    assert!(
        !data
            .challenge_generals
            .by_template_name(b"FactionBossGeneral")
            .expect("boss persona")
            .starts_enabled
    );
    assert!(
        data.challenge_generals
            .by_template_name(b"FactionChinaNukeGeneral")
            .expect("nuke persona")
            .starts_enabled
    );

    let mut game_info = parse_ascii_string_to_game_info(KANA_OPTIONS).expect("Kana GameInfo");
    check_for_duplicate_colors(&mut game_info, &data);
    for slot in &mut game_info.slots {
        if slot.is_occupied() {
            slot.save_off_original_info();
        }
    }
    let seed = game_info.seed as u32;
    let mut random = Random::new(seed);
    populate_random_side_and_color(&mut game_info, &data, seed, &mut random);
    assert_eq!(game_info.slots[0].player_template, 3);
    assert_eq!(game_info.slots[1].player_template, 10);
    assert_eq!(game_info.slots[2].player_template, 8);
    assert_eq!(game_info.slots[3].player_template, 6);
}

#[test]
fn a_locked_general_is_not_eligible_for_a_random_faction() {
    // Same store and RNG, but unlock the boss: the eligible list grows to 13
    // and the first draw (8) lands on the nuke general instead of China.
    let mut data = stock_data();
    data.challenge_generals.position[9].starts_enabled = true;
    let mut game = parse_ascii_string_to_game_info(KANA_OPTIONS).expect("Kana GameInfo");
    check_for_duplicate_colors(&mut game, &data);
    for slot in &mut game.slots {
        if slot.is_occupied() {
            slot.save_off_original_info();
        }
    }
    let seed = game.seed as u32;
    let mut random = Random::new(seed);
    populate_random_side_and_color(&mut game, &data, seed, &mut random);

    assert_eq!(game.slots[0].player_template, 10);
    assert_eq!(
        template_name(&data, game.slots[0].player_template),
        "FactionChinaNukeGeneral"
    );
}
