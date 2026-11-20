// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A human leaving a running LAN game must not desync the others: three
//! bot-driven human peers and a brutal computer over the soak's lossy,
//! jittery link; one peer leaves early on and the other two play on for
//! another 1500 frames. The survivors must execute the same commands on
//! every frame and compute the same CRCs, and what they executed before
//! the leave must be what the leaver executed.
//!
//! - The abrupt leave (the disconnect screen's quit, `Network::quit_game`)
//!   runs under the Enhanced profile, whose quit lets the survivors finish
//!   the leaver's frames. Retail's own abrupt quit has the hole this
//!   closes (`crates/net/tests/leave.rs` shows it), and the Retail profile
//!   keeps retail's behaviour.
//! - The graceful leave (the quit menu's exit, `MSG_CLEAR_GAME_DATA`'s
//!   frame-synchronised `PlayerLeave`) runs under both profiles. Under
//!   Enhanced the leaver exits on a CRC frame's own update, before its
//!   logic runs that frame. Retail's leaver never sends that frame's CRC,
//!   and a run-ahead drop there has the survivors find it missing ("Not
//!   enough CRCs!", see `Network::enhanced_leave_waits_for`), so the
//!   Retail profile, which keeps that, exits a frame later. By then its
//!   CRC is out, and the next CRC frame is out of reach.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Instant;

use oxide_hour_net::profile::NetProfile;
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{
    run_selftest, selftest_report, soak_options, LanGameSummary, LeaveMode,
};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

/// A CRC frame (the interval is 100).
const LEAVE_AT: u32 = 900;
const FRAMES: u32 = LEAVE_AT + 1500;

/// Runs the game with `leaver` leaving at [`LEAVE_AT`] (Retail's graceful
/// exit a frame later; see the module docs) and checks the survivors.
/// `net` picks the loopback addresses (127.0.0.net0 on).
fn leave_and_check(
    paths: &InstallPaths,
    profile: NetProfile,
    leaver: usize,
    mode: LeaveMode,
    net: u8,
) {
    let mut test = soak_options(profile, 3, FRAMES);
    let ip = |n: u8| Ipv4Addr::new(127, 0, 0, net * 10 + n);
    test.ips = [ip(0), ip(1)];
    test.more_ips = vec![ip(2)];
    let at = if profile == NetProfile::Retail && mode == LeaveMode::Exit {
        LEAVE_AT + 1
    } else {
        LEAVE_AT
    };
    test.leave = Some((leaver, at, mode));
    let started = Instant::now();
    let peers = run_selftest(paths, &test).expect("the peers run");
    let report = selftest_report(&test, &peers, started.elapsed());
    eprint!("{profile:?} {mode:?} leaver {leaver}\n{}", report.text);

    let survivors: Vec<&LanGameSummary> = peers
        .iter()
        .enumerate()
        .filter(|&(slot, _)| slot != leaver)
        .map(|(_, peer)| peer)
        .collect();
    for (slot, peer) in peers.iter().enumerate() {
        assert!(peer.stop.is_none(), "peer {slot} stopped: {:?}", peer.stop);
        assert!(
            peer.desync.is_none(),
            "peer {slot} desynced: {:?}",
            peer.desync
        );
        assert!(
            peer.crc_checks.iter().all(|c| !c.mismatch),
            "peer {slot} saw a CRC mismatch"
        );
    }
    for peer in &survivors {
        assert_eq!(peer.frames_run, FRAMES, "a survivor stopped early");
    }
    let (a, b) = (survivors[0], survivors[1]);
    if a.executed != b.executed {
        let at = a
            .executed
            .iter()
            .zip(&b.executed)
            .position(|(x, y)| x != y)
            .unwrap_or(a.executed.len().min(b.executed.len()));
        panic!(
            "the survivors' commands differ at index {at}: {:?} / {:?}",
            a.executed.get(at),
            b.executed.get(at)
        );
    }
    assert_eq!(a.crc_history, b.crc_history, "the survivors' CRCs differ");
    assert!(a.crc_history.len() as u32 >= FRAMES / 100 - 1);

    // Before the leave, the leaver ran what the survivors ran.
    let gone = &peers[leaver];
    let before = |s: &LanGameSummary| -> Vec<_> {
        s.executed
            .iter()
            .filter(|(f, _)| *f < LEAVE_AT)
            .cloned()
            .collect()
    };
    assert_eq!(before(gone), before(a), "the leaver ran other commands");
    let crcs_before = |s: &LanGameSummary| -> Vec<_> {
        s.crc_history
            .iter()
            .copied()
            .filter(|&(f, _)| f < LEAVE_AT)
            .collect()
    };
    assert_eq!(crcs_before(gone), crcs_before(a));
}

#[test]
fn an_abrupt_quit_keeps_the_survivors_in_sync() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    // A client, then the packet router.
    leave_and_check(&paths, NetProfile::Enhanced, 1, LeaveMode::Quit, 7);
    leave_and_check(&paths, NetProfile::Enhanced, 0, LeaveMode::Quit, 7);
}

#[test]
fn a_graceful_exit_keeps_the_survivors_in_sync() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    leave_and_check(&paths, NetProfile::Retail, 2, LeaveMode::Exit, 8);
    leave_and_check(&paths, NetProfile::Enhanced, 0, LeaveMode::Exit, 8);
}
