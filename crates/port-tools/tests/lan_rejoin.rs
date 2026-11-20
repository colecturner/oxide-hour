// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Reconnect with the real logic: two LAN peers play with bots; one
//! peer's process dies at frame 1200 (its thread drops its network without
//! a word); a new process for the same slot rejoins through the survivor's
//! rejoin service and plays on: from the survivor's snapshot, by
//! re-simulating from frame 0, or from a snapshot that fails its check and
//! so falls back to re-simulating. Both must then agree on every CRC (from
//! the snapshot's frame, or including all the re-simulated ones) for 2500
//! more frames, under the retail and the enhanced profile.

use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use oxide_hour_net::connection_manager::NetEvent;
use oxide_hour_net::lan::api::LanGameStart;
use oxide_hour_net::profile::{Capabilities, NetProfile};
use oxide_hour_tools::bot::{Bot, BotConfig};
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{
    rejoin_lan_game_with, run_lan_game_with, two_player_lan_game, LanGameEvent, LanGameSummary,
    RejoinVia, SelfTestOptions,
};

/// How the test's rejoiner catches up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Snapshot,
    Replay,
    BadSnapshot,
}

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

const DIE_AT: u32 = 1200;
const END: u32 = 3700;

fn play(
    paths: InstallPaths,
    start: LanGameStart,
    test: SelfTestOptions,
    die_at: Option<u32>,
    rejoin: bool,
) -> std::thread::JoinHandle<io::Result<(LanGameSummary, Vec<NetEvent>, bool)>> {
    std::thread::Builder::new()
        .name(format!("peer-{}-{rejoin}", start.local_slot))
        .stack_size(64 << 20)
        .spawn(move || {
            let mut bot = Bot::new(BotConfig::default());
            let mut seen = Vec::new();
            let mut screen_while_frozen = false;
            let on_frame = |frame: &mut oxide_hour_tools::lan_game::LanFrame| {
                for event in &frame.events {
                    if let LanGameEvent::Net(event) = event {
                        if frame.idle && *event == NetEvent::DisconnectScreenOn {
                            screen_while_frozen = true;
                        }
                        if !matches!(
                            event,
                            NetEvent::DisconnectPlayerTimeout { .. }
                                | NetEvent::DisconnectVotes { .. }
                                | NetEvent::DisconnectPlayerName { .. }
                        ) {
                            seen.push(event.clone());
                        }
                    }
                }
                if frame.idle {
                    return Ok(true);
                }
                let now = frame.live.ctx.frame;
                if die_at == Some(now) {
                    return Err(io::Error::other("killed"));
                }
                if now >= END {
                    return Ok(false);
                }
                bot.think(frame.live)?;
                Ok(true)
            };
            let summary = if rejoin {
                rejoin_lan_game_with(&paths, &start, &test.options, on_frame)?
            } else {
                run_lan_game_with(&paths, &start, &test.options, on_frame)?
            };
            Ok((summary, seen, screen_while_frozen))
        })
        .expect("spawn")
}

fn kill_and_rejoin(paths: &InstallPaths, profile: NetProfile, ips: [Ipv4Addr; 2], mode: Mode) {
    let mut test = SelfTestOptions {
        ips,
        profile,
        ..SelfTestOptions::default()
    };
    test.options.rejoin_snapshot = mode != Mode::Replay;
    test.options.rejoin_bad_snapshot = mode == Mode::BadSnapshot;
    let raw_ips = ips.map(u32::from);
    let game = two_player_lan_game(&test.map, test.seed, raw_ips, test.port);
    let start = |slot: usize| LanGameStart {
        game: game.clone(),
        options: Vec::new(),
        local_slot: slot as i32,
        local_ip: raw_ips[slot],
        local_port: test.port,
        seed: test.seed,
        capabilities: Capabilities::LOCAL,
        net_profile: profile,
    };
    let started = Instant::now();
    let survivor = play(paths.clone(), start(0), test.clone(), None, false);
    let doomed = play(paths.clone(), start(1), test.clone(), Some(DIE_AT), false);
    let died = doomed.join().expect("no panic");
    assert!(died.is_err(), "the peer was meant to die");
    // The survivor freezes and shows the disconnect screen (5 s); the new
    // process comes back a little later.
    std::thread::sleep(Duration::from_secs(7));
    let rejoined = play(paths.clone(), start(1), test.clone(), None, true);
    let (b, b_events, _) = rejoined.join().expect("no panic").expect("rejoined");
    let (a, a_events, a_frozen_screen) = survivor.join().expect("no panic").expect("survived");
    eprintln!(
        "{profile:?} {mode:?}: {} and {} frames in {:.1}s ({:?}); survivor events {:?}; \
         rejoiner events {:?}",
        a.frames_run,
        b.frames_run,
        started.elapsed().as_secs_f64(),
        b.rejoin_via,
        a_events,
        b_events
    );
    match (mode, &b.rejoin_via) {
        (Mode::Snapshot, Some(RejoinVia::Snapshot { .. }))
        | (Mode::Replay, Some(RejoinVia::Replay))
        | (Mode::BadSnapshot, Some(RejoinVia::Fallback(_))) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(b.snapshot_from.is_some(), mode == Mode::Snapshot);
    assert_eq!(a.rejoins_served.len(), 1);
    assert_eq!(a.rejoins_served[0].2 > 0, mode != Mode::Replay);
    for peer in [&a, &b] {
        assert!(peer.stop.is_none(), "{:?}", peer.stop);
        assert!(peer.desync.is_none(), "{:?}", peer.desync);
        assert!(peer.frames_run >= END, "{}", peer.frames_run);
    }
    let point = b_events
        .iter()
        .find_map(|e| match e {
            NetEvent::RejoinedGame { frame } => Some(*frame),
            _ => None,
        })
        .expect("the rejoiner reports where it came back");
    assert!((DIE_AT..DIE_AT + 64).contains(&point), "{point}");
    assert!(a_events.contains(&NetEvent::DisconnectScreenOn));
    assert!(
        a_frozen_screen,
        "the survivor's callback saw the disconnect screen while frozen"
    );
    assert!(a_events.contains(&NetEvent::RejoinStarted {
        slot: 1,
        frame: point
    }));
    assert!(a_events.contains(&NetEvent::PlayerRejoined { slot: 1 }));
    // Every CRC, re-simulated and live, agrees: 2000+ frames after. A
    // snapshot rejoiner computed none before the snapshot's frame.
    let from = b.snapshot_from.unwrap_or(0);
    assert!(from == 0 || from == point, "{from} {point}");
    let own = |s: &LanGameSummary| -> Vec<(u32, u32)> {
        s.crc_history
            .iter()
            .copied()
            .filter(|&(f, _)| f >= from)
            .collect()
    };
    assert_eq!(own(&a), own(&b), "the peers' CRCs differ");
    assert!(b.crc_history.iter().all(|&(f, _)| f >= from));
    let live = a.crc_history.iter().filter(|(f, _)| *f >= point).count();
    assert!(live >= 20, "{live} CRCs after the rejoin");
    // Every CRC exchange after the rejoin compared both players.
    for check in a.crc_checks.iter().chain(&b.crc_checks) {
        assert!(!check.mismatch, "{check:?}");
    }
    let after = |s: &LanGameSummary| s.crc_checks.iter().filter(|c| c.frame > point).count();
    assert!(after(&a) >= 20 && after(&b) >= 20);
    for check in a.crc_checks.iter().filter(|c| c.frame > point + 200) {
        assert_eq!(check.num_players, 2, "{check:?}");
        assert_eq!(check.crcs.len(), 2, "{check:?}");
    }
    let upto = |s: &LanGameSummary| -> Vec<_> {
        s.executed
            .iter()
            .filter(|(f, _)| *f < END)
            .cloned()
            .collect()
    };
    assert_eq!(upto(&a), upto(&b), "the executed commands differ");
    let issuers_after: std::collections::BTreeSet<i32> = a
        .executed
        .iter()
        .filter(|(f, m)| *f > point && m.message_type != 1095)
        .map(|(_, m)| m.player_index)
        .collect();
    assert_eq!(issuers_after.len(), 2, "both bots play on after the rejoin");
}

#[test]
fn a_dead_peer_rejoins_and_stays_in_sync() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    kill_and_rejoin(
        &paths,
        NetProfile::Retail,
        [Ipv4Addr::new(127, 0, 0, 11), Ipv4Addr::new(127, 0, 0, 12)],
        Mode::Snapshot,
    );
    kill_and_rejoin(
        &paths,
        NetProfile::Enhanced,
        [Ipv4Addr::new(127, 0, 0, 13), Ipv4Addr::new(127, 0, 0, 14)],
        Mode::Snapshot,
    );
}

#[test]
fn a_dead_peer_rejoins_by_re_simulating() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    kill_and_rejoin(
        &paths,
        NetProfile::Retail,
        [Ipv4Addr::new(127, 0, 0, 15), Ipv4Addr::new(127, 0, 0, 16)],
        Mode::Replay,
    );
}

#[test]
fn a_snapshot_that_fails_its_check_falls_back_to_re_simulating() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    kill_and_rejoin(
        &paths,
        NetProfile::Enhanced,
        [Ipv4Addr::new(127, 0, 0, 17), Ipv4Addr::new(127, 0, 0, 18)],
        Mode::BadSnapshot,
    );
}
