// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Two LAN peers over loopback with a hard computer in slot 2: both peers'
//! logic runs the computer, so they must stay in lockstep with the same CRC
//! on every CRC frame while it builds and fights.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Instant;

use oxide_hour_formats::game_info::SlotState;
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{run_two_peer_selftest, SelfTestOptions};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

#[test]
fn two_peers_and_a_computer_stay_in_sync() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let test = SelfTestOptions {
        map: b"maps\\tournament island\\tournament island.map".to_vec(),
        frames: 10_000,
        // Apart from `lan_two_peer.rs`'s peers, which may run alongside.
        ips: [Ipv4Addr::new(127, 0, 0, 5), Ipv4Addr::new(127, 0, 0, 6)],
        ai: Some(SlotState::BrutalAi),
        ..SelfTestOptions::default()
    };
    let started = Instant::now();
    let [a, b] = run_two_peer_selftest(&paths, &test).expect("both peers run");
    eprintln!(
        "{} and {} frames in {:.1}s; {} CRC checks; {} commands",
        a.frames_run,
        b.frames_run,
        started.elapsed().as_secs_f64(),
        a.crc_checks.len(),
        a.executed.len()
    );
    for peer in [&a, &b] {
        assert!(peer.stop.is_none(), "a frame stopped: {:?}", peer.stop);
        assert!(peer.frames_run >= test.frames, "{}", peer.frames_run);
        assert!(peer.desync.is_none(), "{:?}", peer.desync);
    }
    assert!(a.crc_history.len() as u32 >= test.frames / 100);
    assert_eq!(a.crc_history, b.crc_history, "the peers' CRCs differ");
    // The computer sends no CRC: only the two humans' are compared.
    for check in a.crc_checks.iter().chain(&b.crc_checks) {
        assert!(!check.mismatch, "{check:?}");
        assert_eq!(check.num_players, 2, "{check:?}");
    }
    assert_eq!(a.crc_checks, b.crc_checks);
}
