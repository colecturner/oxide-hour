//! `GameLogic::startNewGame`'s initial shroud in the reusable headless
//! skirmish scenario.
//!
//! `startNewGame` reveals the map permanently for `ReplayObserver` and then,
//! for every occupied slot of `TheGameInfo`, permanently for an observer
//! template or once for an ordinary player when `UseShroud = No`
//! (`reference/ea-GameLogic.cpp:1727-1756`). A skirmish start sets
//! `TheGameInfo` to `TheSkirmishGameInfo` (`reference/ea-GameLogic.cpp:
//! 1198-1203`), so it takes the same slot loop; the shroud check is not
//! conditional on a network session.
//!
//! The one-time reveal leaves every unseen cell fogged (level 0); without it
//! the passive shroud (level 1) remains, and sight only ever lowers a cell.
//! This test therefore tells the two apart by the presence of fogged cells.
//! Opt-in: set `OXIDE_HOUR_INSTALL` (and optionally
//! `OXIDE_HOUR_BASE_INSTALL`); otherwise it is a skip.
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::partition::CellShroudStatus;
use oxide_hour_tools::headless::{load_game_data, run_scenario, InstallPaths, ScenarioOptions};
use std::io;
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

#[test]
fn stock_skirmish_starts_with_retail_shroud() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref())?;
    let use_shroud = load_game_data(&mut fs)?.multiplayer.shroud_in_multiplayer;

    let options = ScenarioOptions {
        map: Some("Tournament Desert".to_owned()),
        seed: 0,
        start_frame: 0,
        frames: 1,
    };
    let mut checked = false;
    let summary = run_scenario(&paths, &options, |list, ctx, frame| {
        if frame != 0 {
            return Ok(());
        }
        let observer_key = ctx.name_keys.name_to_key(b"ReplayObserver");
        let observer = ctx
            .players
            .find_player_with_name_key(observer_key)
            .expect("the scenario has a ReplayObserver");
        let player0_key = ctx.name_keys.name_to_key(b"player0");
        let player0 = ctx
            .players
            .find_player_with_name_key(player0_key)
            .expect("the scenario has a player0");
        let player1_key = ctx.name_keys.name_to_key(b"player1");
        let player1 = ctx
            .players
            .find_player_with_name_key(player1_key)
            .expect("the scenario has a player1");

        let cells = &list.partition.cells;
        assert!(!cells.is_empty(), "the partition has no cells");
        let count = |player: usize, status: CellShroudStatus| {
            cells
                .iter()
                .filter(|cell| cell.shroud_status(player) == status)
                .count()
        };

        assert_eq!(
            count(observer, CellShroudStatus::Clear),
            cells.len(),
            "the replay observer does not see the whole map"
        );
        for (name, player) in [("player0", player0), ("player1", player1)] {
            let fogged = count(player, CellShroudStatus::Fogged);
            let shrouded = count(player, CellShroudStatus::Shrouded);
            let clear = count(player, CellShroudStatus::Clear);
            eprintln!(
                "{name} (UseShroud = {use_shroud}): {clear} clear, {fogged} fogged, {shrouded} shrouded"
            );
            if use_shroud {
                // No one-time reveal: the passive shroud is never fogged by
                // startup sight, only cleared or left shrouded.
                assert_eq!(fogged, 0, "{name} has fogged cells with shroud on");
            } else {
                assert!(
                    fogged > 0,
                    "{name} has no fogged cells; startNewGame did not reveal it"
                );
            }
        }
        checked = true;
        Ok(())
    })?;
    assert!(checked, "the frame-0 callback did not run");
    assert!(
        summary.stop.is_none(),
        "the scenario stopped at {:?}",
        summary
            .stop
            .map(|(frame, error)| (frame, error.to_string()))
    );
    Ok(())
}
