// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Two LAN peers over loopback, each in its own thread with its own logic,
//! each driving its own player with the bot against the other. They must
//! run in lockstep: the same CRC on every CRC frame, no CRC mismatch, and
//! the same executed commands. A deliberate random draw on one peer must be
//! caught by both peers' CRC exchange on the same frame.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Instant;

use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{run_two_peer_selftest, LanGameSummary, SelfTestOptions};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

fn assert_ok(peer: &LanGameSummary, frames: u32) {
    assert!(peer.stop.is_none(), "a frame stopped: {:?}", peer.stop);
    assert!(
        peer.frames_run >= frames,
        "only {} of {frames} frames ran",
        peer.frames_run
    );
}

#[test]
fn two_peers_stay_in_sync_for_ten_thousand_frames() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let test = SelfTestOptions::default();
    let started = Instant::now();
    let [a, b] = run_two_peer_selftest(&paths, &test).expect("both peers run");
    eprintln!(
        "{} and {} frames in {:.1}s; {} CRC checks; {} and {} commands",
        a.frames_run,
        b.frames_run,
        started.elapsed().as_secs_f64(),
        a.crc_checks.len(),
        a.executed.len(),
        b.executed.len()
    );
    assert_ok(&a, test.frames);
    assert_ok(&b, test.frames);
    assert!(a.desync.is_none(), "peer A saw a desync: {:?}", a.desync);
    assert!(b.desync.is_none(), "peer B saw a desync: {:?}", b.desync);

    // The same CRC on every CRC frame.
    assert_eq!(a.crc_history.len(), b.crc_history.len());
    assert!(a.crc_history.len() as u32 >= test.frames / 100);
    assert_eq!(a.crc_history, b.crc_history, "the peers' CRCs differ");

    // Every interval was actually compared, with both players' CRCs.
    assert!(a.crc_checks.len() as u32 >= test.frames / 100 - 2);
    for check in a.crc_checks.iter().chain(&b.crc_checks) {
        assert!(!check.mismatch, "{check:?}");
        assert_eq!(check.num_players, 2, "{check:?}");
        assert_eq!(check.crcs.len(), 2, "{check:?}");
    }
    assert_eq!(a.crc_checks, b.crc_checks);

    // The same commands on the same frames, both players' bots issuing.
    let frames = a.frames_run.min(b.frames_run);
    let upto = |s: &LanGameSummary| -> Vec<_> {
        s.executed
            .iter()
            .filter(|(f, _)| *f < frames)
            .cloned()
            .collect()
    };
    let (ca, cb) = (upto(&a), upto(&b));
    assert_eq!(ca.len(), cb.len(), "the command counts differ");
    for (i, (x, y)) in ca.iter().zip(&cb).enumerate() {
        assert_eq!(x, y, "command {i} differs");
    }
    let mut issuers: Vec<i32> = ca
        .iter()
        .filter(|(_, m)| m.message_type != 1095)
        .map(|(_, m)| m.player_index)
        .collect();
    issuers.sort();
    issuers.dedup();
    assert_eq!(issuers.len(), 2, "both bots issue orders: {issuers:?}");
}

#[test]
fn a_perturbed_peer_is_caught_on_the_same_crc_frame() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let test = SelfTestOptions {
        frames: 1200,
        // Other addresses than the sync test so both can run at once.
        ips: [Ipv4Addr::new(127, 0, 0, 3), Ipv4Addr::new(127, 0, 0, 4)],
        perturb: Some((1, 450)),
        ..SelfTestOptions::default()
    };
    let [a, b] = run_two_peer_selftest(&paths, &test).expect("both peers run");
    assert_ok(&a, test.frames);
    assert_ok(&b, test.frames);
    let da = a.desync.clone().expect("peer A detects the desync");
    let db = b.desync.clone().expect("peer B detects the desync");
    eprintln!("A {da:?}\nB {db:?}");
    assert_eq!(da.frame, db.frame, "both detect it on the same frame");
    assert!(da.frame > 450, "not before the divergence");
    assert_eq!(da.crc_frame, Some(500), "the first CRC after the draw");
    assert_eq!(db.crc_frame, Some(500));
    assert_eq!(da.crcs.len(), 2);
    assert_ne!(da.crcs[0].crc, da.crcs[1].crc);
    assert_eq!(da.crcs, db.crcs, "both saw the same two values");
    // Before the draw the peers agreed.
    let before = |s: &LanGameSummary| -> Vec<(u32, u32)> {
        s.crc_history
            .iter()
            .copied()
            .filter(|&(f, _)| f < 450)
            .collect()
    };
    assert_eq!(before(&a), before(&b));
}
