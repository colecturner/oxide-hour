use oxide_hour_formats::game_info::{
    parse_ascii_string_to_game_info, parse_ascii_string_to_game_info_with,
    portable_map_path_to_real_map_path, GameInfoPaths, GameSlot, SlotState, MAX_SLOTS,
    PLAYERTEMPLATE_RANDOM,
};
use oxide_hour_formats::replay::{parse_replay, parse_replay_strict};
use std::path::{Path, PathBuf};

const KANA: &str = "11-25-57_2v2_Kana_HardAI_Erbolat_Hulk.rep";

fn corpus_dir() -> Option<PathBuf> {
    let dir = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/\
                 GeneralsReplays-src/GeneralsZH/1.04/Replays",
            )
        });
    dir.is_dir().then_some(dir)
}

fn replay_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("replay corpus")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rep"))
        })
        .collect();
    files.sort();
    files
}

#[test]
fn parses_every_corpus_replay_header_and_its_game_info() {
    let Some(dir) = corpus_dir() else {
        eprintln!("skipped: replay corpus is absent");
        return;
    };
    let files = replay_files(&dir);
    assert!(
        !files.is_empty(),
        "replay corpus {} is empty",
        dir.display()
    );
    let mut parsed = 0;
    for path in &files {
        let bytes = std::fs::read(path).expect("read replay");
        let replay =
            parse_replay(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let info = replay.header.game_info.as_ref().unwrap_or_else(|| {
            panic!(
                "{}: retail ParseAsciiStringToGameInfo would reject {:?}",
                path.display(),
                String::from_utf8_lossy(&replay.header.game_options)
            )
        });
        assert!(
            !info.map.is_empty(),
            "{}: parsed GameInfo has no map",
            path.display()
        );
        assert!(
            info.slots.iter().any(|slot| slot.is_occupied()),
            "{}: parsed GameInfo has no occupied slot",
            path.display()
        );
        parsed += 1;
    }
    assert_eq!(parsed, files.len());
    assert!(parsed >= 10, "expected the ten retail replay headers");
}

#[test]
fn kana_replay_game_info_matches_the_recorded_header() {
    let Some(dir) = corpus_dir() else {
        eprintln!("skipped: replay corpus is absent");
        return;
    };
    let path = dir.join(KANA);
    let bytes = std::fs::read(&path).expect("read Kana replay");
    let replay = parse_replay_strict(&bytes).expect("parse Kana replay");
    assert_eq!(replay.header.local_player_index, 2);
    let info = replay.header.game_info.as_ref().expect("Kana GameInfo");

    assert_eq!(info.map, b"maps\\tournamentb\\tournamentb.map");
    assert_eq!(info.map_contents_mask, 3);
    assert_eq!(info.map_crc, 0x8771_BBC9);
    assert_eq!(info.map_size, 165_576);
    assert_eq!(info.seed, 5_498_875);
    assert_eq!(info.crc_interval, 100);
    assert_eq!(info.use_stats, 1);
    assert_eq!(info.superweapon_restriction, 0);
    assert_eq!(info.starting_cash, 10_000);
    assert!(!info.old_factions_only);

    let kana = &info.slots[0];
    assert_eq!(kana.state, SlotState::Player);
    assert_eq!(kana.name_text(), "Kana");
    assert_eq!(kana.color, -1);
    assert_eq!(kana.player_template, -1);
    assert_eq!(kana.start_pos, 0);
    assert_eq!(kana.team_number, 0);
    assert_eq!(kana.ip, 0x1AD6_9000);
    assert_eq!(kana.port, 8088);
    assert!(!kana.is_accepted);
    assert!(kana.has_map);
    assert_eq!(kana.nat_behavior, 1);

    let erbolat = &info.slots[1];
    assert_eq!(erbolat.name_text(), "Erbolat");
    assert_eq!((erbolat.start_pos, erbolat.team_number), (-1, 1));

    let hulk = &info.slots[2];
    assert_eq!(hulk.name_text(), "Hulk");
    assert_eq!((hulk.start_pos, hulk.team_number), (3, 1));

    let ai = &info.slots[3];
    assert_eq!(ai.state, SlotState::BrutalAi);
    assert_eq!(ai.color, -1);
    assert_eq!(ai.player_template, -1);
    assert_eq!(ai.start_pos, 1);
    assert_eq!(ai.team_number, 0);

    for slot in &info.slots[4..] {
        assert_eq!(slot.state, SlotState::Closed);
        assert!(!slot.is_occupied());
    }
}

#[test]
fn slot_defaults_and_the_ai_duplicate_start_position_check_are_faithful() {
    let slot = GameSlot::default();
    assert_eq!(slot.state, SlotState::Closed);
    assert_eq!(slot.color, -1);
    assert_eq!(slot.start_pos, -1);
    assert_eq!(slot.player_template, PLAYERTEMPLATE_RANDOM);
    assert_eq!(slot.team_number, -1);
    assert_eq!(slot.nat_behavior, 1);

    // Two AI slots share start position 1. The original compares against the
    // slot being filled instead of the earlier slot, so this parses.
    let options = b"US=1;M=00maps/x;MC=0;MS=1;SD=1;C=100;SR=0;SC=1;O=N;S=\
CH,-1,-1,1,1:CH,-1,-1,1,1:X:X:X:X:X:X:";
    let info = parse_ascii_string_to_game_info(options).expect("duplicate AI positions parse");
    assert_eq!(info.slots[0].start_pos, 1);
    assert_eq!(info.slots[1].start_pos, 1);
    assert_eq!(info.slots.len(), MAX_SLOTS);
}

#[test]
fn malformed_required_keys_and_empty_values_fail_the_whole_parse() {
    let good = b"US=1;M=00maps/x;MC=0;MS=1;SD=1;C=100;SR=0;SC=1;O=N;S=X:X:X:X:X:X:X:X:";
    let info = parse_ascii_string_to_game_info(good).expect("good options");
    assert_eq!(info.slots[0].state, SlotState::Closed);
    for missing in [
        &b"US=1;MC=0;MS=1;SD=1;C=100;SR=0;SC=1;O=N;S=X:X:X:X:X:X:X:X:"[..],
        &b"US=1;M=00maps/x;MC=0;MS=1;SD=1;C=100;SR=0;SC=1;O=N"[..],
        &b"US=1;O=;M=00maps/x;MC=0;MS=1;SD=1;C=100;SR=0;SC=1;S=X:X:X:X:X:X:X:X:"[..],
    ] {
        assert!(
            parse_ascii_string_to_game_info(missing).is_none(),
            "{}",
            String::from_utf8_lossy(missing)
        );
    }
}

#[test]
fn map_contents_mask_and_portable_paths_follow_retail() {
    let info = parse_ascii_string_to_game_info(
        b"US=1;M=03maps/tournament island;MC=A219AF2D;MS=251105;SD=1;C=100;SR=0;SC=1;O=N;S=X:X:X:X:X:X:X:X:",
    )
    .expect("parse");
    assert_eq!(info.map_contents_mask, 3);
    assert_eq!(info.map, b"maps\\tournament island\\tournament island.map");

    let paths = GameInfoPaths {
        map_dir: b"Maps".to_vec(),
        user_map_dir: b"C:\\Users\\me\\Command and Conquer Generals Zero Hour Data\\Maps".to_vec(),
        save_dir: b"Save\\".to_vec(),
        map_extension: b"map".to_vec(),
    };
    assert_eq!(
        portable_map_path_to_real_map_path(b"userdata\\maps\\tansooo\\tansooo.map", &paths),
        b"c:\\users\\me\\command and conquer generals zero hour data\\maps\\tansooo\\tansooo.map"
    );
    assert_eq!(
        portable_map_path_to_real_map_path(b"maps\\foo\\foo.map", &paths),
        b"maps\\foo\\foo.map"
    );
    let info = parse_ascii_string_to_game_info_with(
        b"US=1;M=0fuserdata/maps/[rank] arctic arena zh v1;MC=43396DD8;MS=162490;SD=1;C=100;SR=0;SC=1;O=N;S=X:X:X:X:X:X:X:X:",
        Default::default(),
        &paths,
    )
    .expect("parse user map");
    assert_eq!(
        info.map,
        b"c:\\users\\me\\command and conquer generals zero hour data\\maps\\[rank] arctic arena zh v1\\[rank] arctic arena zh v1.map"
    );
}

#[test]
fn every_slot_state_and_the_observer_template_parse() {
    let options = b"US=1;M=00maps/x;MC=0;MS=1;SD=1;C=150;SR=0;SC=1;O=Y;S=\
CE,-1,-1,-1,-1:CM,0,-1,-1,-1:O:X:Hname,0,1,TT,0,-2,-1,-1,1:X:X:X:";
    let info = parse_ascii_string_to_game_info(options).expect("parse every slot state");
    assert_eq!(info.crc_interval, 100, "setCRCInterval clamps above 100");
    assert!(info.old_factions_only);
    assert_eq!(info.slots[0].state, SlotState::EasyAi);
    assert_eq!(info.slots[1].state, SlotState::MedAi);
    assert_eq!(info.slots[2].state, SlotState::Open);
    assert_eq!(info.slots[3].state, SlotState::Closed);
    assert_eq!(info.slots[4].state, SlotState::Player);
    assert_eq!(info.slots[4].name_text(), "name");
    assert_eq!(info.slots[4].player_template, -2);
    assert_eq!(info.slots[4].start_pos, -1);
    assert_eq!(info.slots[5].state, SlotState::Closed);
    assert_eq!(info.slots[6].state, SlotState::Closed);
    assert_eq!(info.slots[7].state, SlotState::Closed);

    let below = b"US=1;M=00maps/x;MC=0;MS=1;SD=1;C=50;SR=0;SC=1;O=N;S=X:X:X:X:X:X:X:X:";
    assert_eq!(
        parse_ascii_string_to_game_info(below)
            .expect("parse C below 100")
            .crc_interval,
        50
    );
}
