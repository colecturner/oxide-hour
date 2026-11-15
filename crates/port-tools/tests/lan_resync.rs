// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Desync recovery in a real LAN game: two peers under the Enhanced
//! profile with every capability, a brutal computer, over a lossy link.
//! One peer draws an extra logic random number at frame 450; the CRC
//! exchange catches it, both peers hold at the next frame, the host's
//! logic snapshot replaces the client's, and the game plays on with the
//! same CRC on both peers for 1500+ frames. Whichever peer diverged, the
//! host's state wins. A restore that fails leaves the game diverged, with
//! a failure event on both peers.

use std::net::Ipv4Addr;
use std::path::PathBuf;

use iron_dunes_formats::game_info::SlotState;
use iron_dunes_net::profile::{Capabilities, NetProfile};
use iron_dunes_net::recovery::{RecoveryEvent, RecoveryFailure, RecoveryRole};
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::lan_game::{
    run_two_peer_selftest, LanGameSummary, SelfTestOptions, SOAK_LINK,
};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

const PERTURB_AT: u32 = 450;
const AFTER: u32 = 1500;

fn options(perturbed: usize, ips: [Ipv4Addr; 2], frames: u32) -> SelfTestOptions {
    let mut test = SelfTestOptions {
        map: b"maps\\tournament island\\tournament island.map".to_vec(),
        frames,
        ips,
        ai: Some(SlotState::BrutalAi),
        perturb: Some((perturbed, PERTURB_AT)),
        profile: NetProfile::Enhanced,
        capabilities: Capabilities::LOCAL,
        ..SelfTestOptions::default()
    };
    test.options.link = Some(SOAK_LINK);
    test
}

fn started(peer: &LanGameSummary) -> Option<(u32, RecoveryRole)> {
    peer.recovery_events.iter().find_map(|e| match e {
        RecoveryEvent::Started { frame, role } => Some((*frame, *role)),
        _ => None,
    })
}

fn failures(peer: &LanGameSummary) -> Vec<RecoveryFailure> {
    peer.recovery_events
        .iter()
        .filter_map(|e| match e {
            RecoveryEvent::Failed { failure, .. } => Some(*failure),
            _ => None,
        })
        .collect()
}

fn recovers(perturbed: usize, ips: [Ipv4Addr; 2]) {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let test = options(perturbed, ips, PERTURB_AT + 150 + AFTER);
    let [a, b] = run_two_peer_selftest(&paths, &test).expect("both peers run");
    for peer in [&a, &b] {
        assert!(peer.stop.is_none(), "a frame stopped: {:?}", peer.stop);
        assert!(peer.frames_run >= test.frames, "{}", peer.frames_run);
        eprintln!(
            "frames {}, desyncs {:?}, recovery {:?}",
            peer.frames_run,
            peer.desyncs.iter().map(|d| d.frame).collect::<Vec<_>>(),
            peer.recovery_events
        );
    }
    // Detected once, on the same frame, from the first CRC after the draw.
    assert_eq!(a.desyncs.len(), 1, "{:?}", a.desyncs);
    assert_eq!(b.desyncs.len(), 1, "{:?}", b.desyncs);
    let detected = a.desyncs[0].frame;
    assert_eq!(b.desyncs[0].frame, detected);
    assert_eq!(a.desyncs[0].crc_frame, Some(500));
    // Both held at the next frame, the packet router as the host.
    let barrier = detected + 1;
    assert_eq!(started(&a), Some((barrier, RecoveryRole::Host)));
    assert_eq!(started(&b), Some((barrier, RecoveryRole::Client)));
    for peer in [&a, &b] {
        assert!(
            peer.recovery_events
                .iter()
                .any(|e| matches!(e, RecoveryEvent::Done { frame, .. } if *frame == barrier)),
            "{:?}",
            peer.recovery_events
        );
        assert!(failures(peer).is_empty());
        assert!(peer.desync.is_none(), "the desync is over");
    }
    // The divergence was real...
    let at = |s: &LanGameSummary, f: u32| s.crc_history.iter().find(|(x, _)| *x == f).copied();
    assert_ne!(at(&a, 500), at(&b, 500));
    // ...and after the barrier every CRC agrees.
    let after = |s: &LanGameSummary| -> Vec<(u32, u32)> {
        s.crc_history
            .iter()
            .copied()
            .filter(|&(f, _)| f >= barrier && f < test.frames)
            .collect()
    };
    let (ha, hb) = (after(&a), after(&b));
    assert!(ha.len() as u32 >= AFTER / 100, "{} CRCs after", ha.len());
    assert_eq!(ha, hb, "the CRCs differ after the resync");
    // The exchange compared them again, and they matched.
    let compared: Vec<_> = a
        .crc_checks
        .iter()
        .chain(&b.crc_checks)
        .filter(|c| c.frame > barrier)
        .collect();
    assert!(
        compared.len() as u32 >= 2 * (AFTER / 100 - 2),
        "{}",
        compared.len()
    );
    for check in compared {
        assert!(!check.mismatch, "{check:?}");
        assert_eq!(check.crcs.len(), 2, "{check:?}");
    }
}

#[test]
fn a_diverged_client_is_resynced_from_the_host() {
    recovers(
        1,
        [Ipv4Addr::new(127, 0, 0, 21), Ipv4Addr::new(127, 0, 0, 22)],
    );
}

#[test]
fn a_diverged_host_resyncs_the_client_to_its_state() {
    recovers(
        0,
        [Ipv4Addr::new(127, 0, 0, 23), Ipv4Addr::new(127, 0, 0, 24)],
    );
}

#[test]
fn a_failed_restore_leaves_the_game_diverged_with_an_event() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let mut test = options(
        1,
        [Ipv4Addr::new(127, 0, 0, 25), Ipv4Addr::new(127, 0, 0, 26)],
        1200,
    );
    test.fail_restore = Some(1);
    let [a, b] = run_two_peer_selftest(&paths, &test).expect("both peers run");
    for peer in [&a, &b] {
        assert!(peer.stop.is_none(), "a frame stopped: {:?}", peer.stop);
        assert!(peer.frames_run >= test.frames, "the game went on");
        assert_eq!(peer.desyncs.len(), 1);
        assert!(peer.desync.is_some(), "still diverged");
        assert_eq!(
            failures(peer),
            vec![RecoveryFailure::RestoreError],
            "{:?}",
            peer.recovery_events
        );
        assert!(!peer
            .recovery_events
            .iter()
            .any(|e| matches!(e, RecoveryEvent::Done { .. })));
    }
    // Retail's behaviour from there: still diverged, no more comparisons.
    let last = |s: &LanGameSummary| s.crc_history.last().copied();
    assert_ne!(last(&a), last(&b));
}
