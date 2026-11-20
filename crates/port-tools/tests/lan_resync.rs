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
//! a failure event on both peers. A four-peer game desyncs three times,
//! on different peers (the host among them), and recovers every time.

use std::net::Ipv4Addr;
use std::path::PathBuf;

use oxide_hour_formats::game_info::SlotState;
use oxide_hour_net::profile::{Capabilities, NetProfile};
use oxide_hour_net::recovery::{RecoveryEvent, RecoveryFailure, RecoveryRole};
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{
    run_selftest, run_two_peer_selftest, soak_options, LanGameSummary, SelfTestOptions, SOAK_LINK,
};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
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

/// The state's size in chunks per peer it went to or came from.
fn chunks(peer: &LanGameSummary) -> Vec<(u32, u32)> {
    let mut seen = Vec::new();
    for e in &peer.recovery_events {
        if let RecoveryEvent::Progress { slot, total, .. } = e {
            if !seen.contains(&(*slot, *total)) {
                seen.push((*slot, *total));
            }
        }
    }
    seen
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
            "frames {}, desyncs {:?}, holds {:?}, chunks {:?}, recovery {:?}",
            peer.frames_run,
            peer.desyncs.iter().map(|d| d.frame).collect::<Vec<_>>(),
            peer.resync_holds,
            chunks(peer),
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

/// Four human peers on the Enhanced profile over the lossy link: peer 1
/// diverges at frame 450, the host at 1450 and peer 3 at 2450. Each desync
/// is caught by the next CRC exchange, every peer holds at the same barrier
/// and runs on from the host's state, and after the last one all four
/// agree on every CRC. The host sends the whole state to each of the three
/// clients, so a session moves three times the bytes of a two-peer one
/// (about 3.5 MB each here; on loopback the freeze stays near 0.4-0.5 s,
/// as against 0.4 s for two peers, since capture and restore dominate).
#[test]
fn four_peers_recover_from_three_desyncs_on_different_peers() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    const PERTURBS: [(usize, u32); 3] = [(1, 450), (0, 1450), (3, 2450)];
    let mut test = soak_options(NetProfile::Enhanced, 4, 3600);
    test.ips = [Ipv4Addr::new(127, 0, 0, 31), Ipv4Addr::new(127, 0, 0, 32)];
    test.more_ips = vec![Ipv4Addr::new(127, 0, 0, 33), Ipv4Addr::new(127, 0, 0, 34)];
    test.capabilities = Capabilities::LOCAL;
    test.perturbs = PERTURBS.to_vec();
    let started_at = std::time::Instant::now();
    let peers = run_selftest(&paths, &test).expect("every peer runs");
    eprintln!("wall {:.1} s", started_at.elapsed().as_secs_f64());
    assert_eq!(peers.len(), 4);
    for (slot, peer) in peers.iter().enumerate() {
        eprintln!(
            "peer {slot}: frames {}, desyncs {:?}, holds {:?}, chunks {:?}, recovery {:?}",
            peer.frames_run,
            peer.desyncs.iter().map(|d| d.frame).collect::<Vec<_>>(),
            peer.resync_holds,
            chunks(peer),
            peer.recovery_events
                .iter()
                .filter(|e| !matches!(e, RecoveryEvent::Progress { .. }))
                .collect::<Vec<_>>()
        );
        assert!(peer.stop.is_none(), "a frame stopped: {:?}", peer.stop);
        assert!(peer.frames_run >= test.frames, "{}", peer.frames_run);
    }
    // Three desyncs, each detected on the same frame by every peer, from
    // the first CRC exchange after the draw.
    let detected: Vec<u32> = peers[0].desyncs.iter().map(|d| d.frame).collect();
    assert_eq!(detected.len(), 3, "{:?}", peers[0].desyncs);
    let crc_frames: Vec<_> = peers[0].desyncs.iter().map(|d| d.crc_frame).collect();
    assert_eq!(crc_frames, vec![Some(500), Some(1500), Some(2500)]);
    let barriers: Vec<u32> = detected.iter().map(|f| f + 1).collect();
    for (slot, peer) in peers.iter().enumerate() {
        let mine: Vec<u32> = peer.desyncs.iter().map(|d| d.frame).collect();
        assert_eq!(mine, detected, "peer {slot}");
        let role = if slot == 0 {
            RecoveryRole::Host
        } else {
            RecoveryRole::Client
        };
        let starts: Vec<_> = peer
            .recovery_events
            .iter()
            .filter_map(|e| match e {
                RecoveryEvent::Started { frame, role } => Some((*frame, *role)),
                _ => None,
            })
            .collect();
        assert_eq!(
            starts,
            barriers.iter().map(|&b| (b, role)).collect::<Vec<_>>()
        );
        let dones: Vec<u32> = peer
            .recovery_events
            .iter()
            .filter_map(|e| match e {
                RecoveryEvent::Done { frame, .. } => Some(*frame),
                _ => None,
            })
            .collect();
        assert_eq!(dones, barriers, "peer {slot} recovered every time");
        assert!(failures(peer).is_empty(), "peer {slot}");
        assert!(
            !peer
                .recovery_events
                .iter()
                .any(|e| matches!(e, RecoveryEvent::GaveUp)),
            "peer {slot}"
        );
        assert!(peer.desync.is_none(), "peer {slot}: the desync is over");
    }
    // Each divergence was real, and after each barrier (up to the next
    // perturbation) all four agree; after the last, to the end.
    let at = |s: &LanGameSummary, f: u32| s.crc_history.iter().find(|(x, _)| *x == f).copied();
    for (slot, crc) in [(1, 500), (0, 1500), (3, 2500)] {
        let other = if slot == 1 { 2 } else { 1 };
        assert_ne!(at(&peers[slot], crc), at(&peers[other], crc), "frame {crc}");
    }
    let ends = [PERTURBS[1].1, PERTURBS[2].1, test.frames];
    for (barrier, end) in barriers.iter().zip(ends) {
        let span = |s: &LanGameSummary| -> Vec<(u32, u32)> {
            s.crc_history
                .iter()
                .copied()
                .filter(|&(f, _)| f > *barrier && f < end)
                .collect()
        };
        let first = span(&peers[0]);
        assert!(!first.is_empty(), "CRCs after {barrier}");
        for (slot, peer) in peers.iter().enumerate().skip(1) {
            assert_eq!(
                span(peer),
                first,
                "peer {slot} after the resync at {barrier}"
            );
        }
    }
    // The exchange compared them again after the last one, and they matched.
    let last = *barriers.last().unwrap();
    let compared: Vec<_> = peers
        .iter()
        .flat_map(|p| &p.crc_checks)
        .filter(|c| c.frame > last)
        .collect();
    assert!(compared.len() >= 4 * 5, "{}", compared.len());
    for check in compared {
        assert!(!check.mismatch, "{check:?}");
        assert_eq!(check.crcs.len(), 4, "{check:?}");
    }
}
