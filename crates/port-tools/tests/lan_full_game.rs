// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A whole bot-vs-bot LAN game, start to end: peer 1 surrenders as the
//! quit menu does (`MSG_SELF_DESTRUCT(TRUE)` through the network), both
//! peers' `VictoryConditions` defeat it and leave a single alliance on the
//! same frame, the multiplayer scripts' `VICTORY` and `DEFEAT` start the
//! end-game timer, and its `MSG_CLEAR_GAME_DATA` takes both peers out of
//! the game together, with matching CRCs throughout.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Instant;

use oxide_hour_net::command::NetLocalStatus;
use oxide_hour_net::network::MSG_SELF_DESTRUCT;
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{run_selftest, selftest_report, SelfTestOptions};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

/// `FRAMES_TO_SHOW_WIN_LOSE_MESSAGE`.
const END_GAME_TIMER: u32 = 120;
const SURRENDER_AT: u32 = 900;
const CAP: u32 = 5000;

#[test]
fn a_surrender_ends_the_game_on_both_peers_together() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let test = SelfTestOptions {
        frames: CAP,
        // Apart from the other LAN tests' peers, which may run alongside.
        ips: [Ipv4Addr::new(127, 0, 0, 11), Ipv4Addr::new(127, 0, 0, 12)],
        surrender: Some((1, SURRENDER_AT)),
        ..SelfTestOptions::default()
    };
    let started = Instant::now();
    let peers = run_selftest(&paths, &test).expect("both peers run");
    let report = selftest_report(&test, &peers, started.elapsed());
    eprint!("{}", report.text);
    assert!(report.ok, "the peers are out of sync");
    let [a, b] = [&peers[0], &peers[1]];

    // The surrender went through the network from peer 1's player.
    let loser = b
        .executed
        .iter()
        .find(|(_, m)| m.message_type == MSG_SELF_DESTRUCT)
        .map(|(frame, m)| (*frame, m.player_index))
        .expect("the surrender executed");
    assert!(loser.0 > SURRENDER_AT, "{loser:?}");
    assert_eq!(a.executed, b.executed);

    // The same defeats, alliance end and game over on both peers.
    for peer in [a, b] {
        assert!(
            peer.defeats.contains(&(loser.0, loser.1)),
            "{:?}",
            peer.defeats
        );
        assert_eq!(peer.alliance_end, Some(loser.0));
        assert_eq!(peer.local_status, NetLocalStatus::Postgame);
        assert!(peer.frames_run < CAP, "the game did not end");
    }
    assert_eq!(a.defeats, b.defeats);
    let (won_at, won) = a.outcome.expect("peer 0 saw the end");
    let (lost_at, lost_won) = b.outcome.expect("peer 1 saw the end");
    assert!(won && !lost_won, "{:?} {:?}", a.outcome, b.outcome);
    assert_eq!(won_at, lost_at);
    assert_eq!(a.game_over, Some(won_at + END_GAME_TIMER));
    assert_eq!(a.game_over, b.game_over);
    assert_eq!(a.frames_run, b.frames_run);
    assert_eq!(a.crc_history, b.crc_history);
    assert!(!a.crc_checks.is_empty());
}
