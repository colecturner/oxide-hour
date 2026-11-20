// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Two LAN peers with the real logic behind a lossy, jittery simulated
//! link, under the retail and the enhanced network profile. Both profiles
//! must stay in lockstep (the same CRC on every CRC frame, the same
//! executed commands); the enhanced one must finish the same frames in
//! less network-clock time.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Instant;

use oxide_hour_net::link_sim::LinkSpec;
use oxide_hour_net::profile::NetProfile;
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

fn assert_in_sync(a: &LanGameSummary, b: &LanGameSummary, frames: u32) {
    for peer in [a, b] {
        assert!(peer.stop.is_none(), "a frame stopped: {:?}", peer.stop);
        assert!(peer.frames_run >= frames, "{}", peer.frames_run);
        assert!(peer.desync.is_none(), "{:?}", peer.desync);
    }
    assert!(a.crc_history.len() as u32 >= frames / 100);
    assert_eq!(a.crc_history, b.crc_history, "the peers' CRCs differ");
    let upto = |s: &LanGameSummary| -> Vec<_> {
        s.executed
            .iter()
            .filter(|(f, _)| *f < frames)
            .cloned()
            .collect()
    };
    assert_eq!(upto(a), upto(b), "the executed commands differ");
}

#[test]
fn both_profiles_stay_in_sync_over_a_lossy_link() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    // Network-clock milliseconds (the self test's clock runs 8x).
    let link = LinkSpec {
        delay_ms: 20,
        jitter_ms: 20,
        loss_permille: 30,
        outage: Some((20_000, 500)),
        bursts: None,
        ..LinkSpec::clean(0)
    };
    let mut seconds = Vec::new();
    for (profile, ips) in [
        (
            NetProfile::Retail,
            [Ipv4Addr::new(127, 0, 0, 7), Ipv4Addr::new(127, 0, 0, 8)],
        ),
        (
            NetProfile::Enhanced,
            [Ipv4Addr::new(127, 0, 0, 9), Ipv4Addr::new(127, 0, 0, 10)],
        ),
    ] {
        let mut test = SelfTestOptions {
            frames: 3000,
            ips,
            profile,
            ..SelfTestOptions::default()
        };
        test.options.link = Some(link);
        let started = Instant::now();
        let [a, b] = run_two_peer_selftest(&paths, &test).expect("both peers run");
        let elapsed = started.elapsed().as_secs_f64();
        eprintln!(
            "{profile:?}: {} frames in {elapsed:.1}s wall ({:.1}s of network clock), {} commands",
            a.frames_run,
            elapsed * 8.0,
            a.executed.len()
        );
        assert_in_sync(&a, &b, test.frames);
        seconds.push(elapsed);
    }
    assert!(
        seconds[1] < seconds[0],
        "enhanced took {:.1}s, retail {:.1}s",
        seconds[1],
        seconds[0]
    );
}
