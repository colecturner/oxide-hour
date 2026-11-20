// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The score screen's columns at the end of 11-25-57 (Kana 2v2), as
//! retail's score screen shows them after the replay. A skirmish script's
//! `doGiveMoney` paid the Hard AI 25200 through `Money::deposit`, which
//! never calls `ScoreKeeper::addMoneyEarned` (Money.cpp:77-100); the port
//! counted it as supplies collected and showed 36600 for retail's 11400.
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::replay::{run_replay_observed, ReplayOptions};
use std::path::PathBuf;

/// Opt-in: `OXIDE_HOUR_INSTALL` and `OXIDE_HOUR_REPLAY_CORPUS`.
#[test]
fn kana_replay_ends_with_retails_score_columns() -> std::io::Result<()> {
    let (Some(game), Some(corpus)) = (
        oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL"),
        oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS"),
    ) else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL and OXIDE_HOUR_REPLAY_CORPUS");
        return Ok(());
    };
    let corpus = PathBuf::from(corpus);
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    let paths = InstallPaths::new(PathBuf::from(game), base);
    let Some(rep) = std::fs::read_dir(corpus.join("Replays"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().contains("11-25-57_2v2_Kana"))
    else {
        eprintln!("skipped: the corpus has no Kana replay");
        return Ok(());
    };
    let options = ReplayOptions {
        frames: None,
        user_data_root: Some(corpus.clone()),
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: false,
    };
    let mut rows: Vec<(String, [i32; 7])> = Vec::new();
    run_replay_observed(&paths, &rep, &options, &mut |_, ctx, _| {
        rows = ctx
            .players
            .players
            .iter()
            .map(|p| {
                let k = &p.score_keeper;
                (
                    String::from_utf16_lossy(&p.display_name),
                    [
                        k.total_units_built,
                        k.total_units_lost,
                        k.total_units_destroyed(),
                        k.total_buildings_built,
                        k.total_buildings_lost,
                        k.total_buildings_destroyed(),
                        p.money_earned,
                    ],
                )
            })
            .collect();
        Ok(true)
    })?;
    // Read off retail's score screen after the replay (units built, lost,
    // destroyed; buildings built, lost, destroyed; supplies collected).
    let retail = [
        ("Hulk", [18, 3, 24, 7, 0, 6, 19050]),
        ("Erbolat", [27, 1, 15, 7, 0, 3, 16650]),
        ("Hard Army", [14, 32, 1, 7, 6, 0, 11400]),
        ("Kana", [15, 7, 2, 7, 4, 0, 3300]),
    ];
    for (name, want) in retail {
        let got = rows
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no player {name}"));
        assert_eq!(got.1, want, "{name}'s score columns");
    }
    Ok(())
}
