// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Single player games from `TheCampaignManager`'s campaign and mission:
//! the USA campaign's first mission keeps its map's sides with the
//! map's human side local, and a Generals' Challenge mission adds the
//! general as `player0`, the local human, with the map's opponent
//! general a computer. Both run their first frames with the scripts at
//! the chosen difficulty.

use iron_dunes_logic::player::PlayerType;
use iron_dunes_tools::headless::{run_campaign_game, CampaignGame, InstallPaths};
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL").map(PathBuf::from);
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
