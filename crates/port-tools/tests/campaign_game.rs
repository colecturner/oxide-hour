// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Single player games from `TheCampaignManager`'s campaign and mission:
//! the USA campaign's first mission keeps its map's sides with the
//! map's human side local, and a Generals' Challenge mission adds the
//! general as `player0`, the local human, with the map's opponent
//! general a computer. Both run their first frames with the scripts at
//! the chosen difficulty.

use oxide_hour_logic::player::PlayerType;
use oxide_hour_tools::headless::{run_campaign_game, CampaignGame, InstallPaths};
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

fn run(game: &CampaignGame, frames: u32) -> (Vec<u8>, PlayerType, PlayerType, i32) {
    let paths = opt_in_install().unwrap();
    let mut seen = None;
    let summary = run_campaign_game(&paths, game, |frame| {
        let players = &frame.ctx.players;
        if seen.is_none() {
            let difficulty = frame.list.scripts.as_ref().unwrap().global_difficulty;
            seen = Some((
                players.players[frame.human].name.clone(),
                players.players[frame.human].player_type,
                players.players[frame.computer].player_type,
                difficulty,
            ));
        }
        Ok(frame.ctx.frame < frames)
    })
    .unwrap();
    assert_eq!(summary.stop.map(|(f, e)| format!("{f}: {e}")), None);
    assert_eq!(summary.frames_run, frames);
    seen.unwrap()
}

#[test]
fn the_first_usa_mission_and_a_challenge_mission_start_and_run() {
    if opt_in_install().is_none() {
        return;
    }
    let usa = CampaignGame {
        campaign: b"USA".to_vec(),
        mission: 0,
        difficulty: 2,
        rank_points: 0,
        general: None,
    };
    let (name, human, computer, difficulty) = run(&usa, 120);
    assert_eq!(name, b"The_Player");
    assert_eq!(human, PlayerType::Human);
    assert_eq!(computer, PlayerType::Computer);
    assert_eq!(difficulty, 2);

    let challenge = CampaignGame {
        campaign: b"CHALLENGE_0".to_vec(),
        mission: 0,
        difficulty: 0,
        rank_points: 0,
        general: Some(0),
    };
    let (name, human, computer, difficulty) = run(&challenge, 120);
    assert_eq!(name, b"player0");
    assert_eq!(human, PlayerType::Human);
    assert_eq!(computer, PlayerType::Computer);
    assert_eq!(difficulty, 0);
}

/// `TheAI->getAiData()` is the newest `map.ini` override
/// (`reference/ea-AI.cpp:386-436`): the China campaign's second map
/// (MD_CHI02) sets its GLA side's gatherers to 2/4/6 and a skill set led by
/// SCIENCE_MarauderTank, where AIData.ini has 5/5/5. Its GLA computer
/// player reads those, so it buys the Marauder science and can build the
/// map's Marauder team (MD_CHI02 matched retail only to frame 2169 while
/// the logic read the loaded block).
#[test]
fn a_map_ini_ai_data_block_is_the_ai_data_the_logic_reads() {
    if opt_in_install().is_none() {
        return;
    }
    let chi02 = CampaignGame {
        campaign: b"CHINA".to_vec(),
        mission: 1,
        difficulty: 1,
        rank_points: 0,
        general: None,
    };
    let paths = opt_in_install().unwrap();
    let mut seen = None;
    run_campaign_game(&paths, &chi02, |frame| {
        if seen.is_none() {
            let gla = frame.ctx.ai_data.side_info(b"GLA").unwrap();
            let first = gla.skill_sets[1].first().copied().unwrap();
            let name = frame.ctx.name_keys.key_to_name(first).map(<[u8]>::to_vec);
            seen = Some((gla.easy, gla.normal, gla.hard, name));
        }
        Ok(frame.ctx.frame < 2)
    })
    .unwrap();
    let (easy, normal, hard, first_of_set2) = seen.unwrap();
    assert_eq!((easy, normal, hard), (2, 4, 6));
    assert_eq!(first_of_set2.as_deref(), Some(&b"SCIENCE_MarauderTank"[..]));
}
