// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Every LAN game records a retail-format replay (`RecorderClass`), and a
//! desync writes a report each peer can diff against the other's.
//!
//! - Two bot peers and a computer play until peer 1 surrenders and the
//!   game ends; each peer's replay then plays back in the headless replay
//!   runner with every recorded CRC matching the one the runner computes.
//! - One peer's object is nudged before a CRC frame; both peers write a
//!   desync report, and the diff of the two names that object and field.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use oxide_hour_formats::game_info::SlotState;
use oxide_hour_formats::replay::parse_replay_strict;
use oxide_hour_net::network::{MSG_CLEAR_GAME_DATA, MSG_LOGIC_CRC};
use oxide_hour_tools::desync_report::{diff, diff_text, DesyncReport, Difference};
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::lan_game::{run_selftest, selftest_report, LanGameSummary, SelfTestOptions};
use oxide_hour_tools::lan_replay::LAST_REPLAY_FILE;
use oxide_hour_tools::replay::{run_replay, ReplayOptions};

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

/// A fresh directory under the target's temporary directory.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-dunes-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the scratch directory");
    dir
}

/// The peer's replay: the timestamped copy, identical to `LastReplay.rep`.
fn replay_of(dir: &Path, peer: &LanGameSummary) -> PathBuf {
    assert_eq!(peer.record_error, None);
    let copy = peer.replay.clone().expect("the game recorded a replay");
    assert_eq!(copy.parent(), Some(dir));
    let last = std::fs::read(dir.join(LAST_REPLAY_FILE)).expect("LastReplay.rep");
    assert_eq!(std::fs::read(&copy).expect("the copy"), last);
    copy
}

#[test]
fn both_peers_replays_play_back_with_every_crc_matching() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let dir = scratch("lan-replay");
    let mut test = SelfTestOptions {
        map: b"maps\\tournament island\\tournament island.map".to_vec(),
        frames: 5000,
        // Apart from the other LAN tests' peers, which may run alongside.
        ips: [Ipv4Addr::new(127, 0, 0, 21), Ipv4Addr::new(127, 0, 0, 22)],
        // The computer is peer 0's ally, so peer 1's surrender ends it.
        ai: Some(SlotState::BrutalAi),
        teams: vec![(0, 0), (2, 0)],
        surrender: Some((1, 900)),
        ..SelfTestOptions::default()
    };
    test.options.replay_dir = Some(dir.clone());
    let started = Instant::now();
    let peers = run_selftest(&paths, &test).expect("both peers run");
    let report = selftest_report(&test, &peers, started.elapsed());
    eprint!("{}", report.text);
    assert!(report.ok, "the peers are out of sync");
    assert!(peers[0].game_over.is_some(), "the game did not end");

    for (slot, peer) in peers.iter().enumerate() {
        let peer_dir = dir.join(format!("peer{slot}"));
        let path = replay_of(&peer_dir, peer);
        let file = parse_replay_strict(&std::fs::read(&path).expect("read")).expect("parse");
        assert_eq!(file.header.local_player_index, slot as i32);
        assert!(!file.header.desync_game);
        assert_eq!(file.header.frame_duration, peer.frames_run);
        // Exactly what the logic ran, then the CLEAR_GAME_DATA that stops
        // the recording.
        let (last, recorded) = file.commands.split_last().expect("commands");
        assert_eq!(last.message_type, MSG_CLEAR_GAME_DATA);
        assert_eq!(recorded.len(), peer.executed.len());
        for (command, (frame, message)) in recorded.iter().zip(&peer.executed) {
            assert_eq!(command.frame, *frame);
            assert_eq!(command.message_type, message.message_type);
            assert_eq!(command.player_index, message.player_index);
            assert_eq!(command.arguments, message.arguments);
        }
        let crc_groups = {
            let mut frames: Vec<u32> = recorded
                .iter()
                .filter(|c| c.message_type == MSG_LOGIC_CRC)
                .map(|c| c.frame)
                .collect();
            frames.dedup();
            frames.len()
        };
        assert!(crc_groups > 0);

        let summary = run_replay(&paths, &path, &ReplayOptions::default()).expect("replay");
        if let Some((frame, error)) = &summary.stop {
            panic!("peer {slot}'s replay stopped on frame {frame}: {error:?}");
        }
        assert_eq!(summary.crc_mismatch, None, "peer {slot}'s replay");
        assert_eq!(summary.fifo_mismatch, None, "peer {slot}'s replay");
        assert_eq!(summary.crc_groups_unchecked, 0, "peer {slot}'s replay");
        assert_eq!(summary.crc_checks, crc_groups, "peer {slot}'s replay");
        eprintln!(
            "peer {slot}: {} commands, {} CRC checks matched over {} frames",
            summary.command_count, summary.crc_checks, summary.frames_run
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn both_peers_report_a_desync_and_the_diff_names_the_object() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let dir = scratch("lan-desync");
    let mut test = SelfTestOptions {
        frames: 700,
        ips: [Ipv4Addr::new(127, 0, 0, 23), Ipv4Addr::new(127, 0, 0, 24)],
        perturb_object: Some((1, 450)),
        ..SelfTestOptions::default()
    };
    test.options.replay_dir = Some(dir.clone());
    let peers = run_selftest(&paths, &test).expect("both peers run");

    let mut reports = Vec::new();
    for (slot, peer) in peers.iter().enumerate() {
        let desync = peer.desync.as_ref().expect("the desync was seen");
        let path = peer.desync_report.clone().expect("a desync report");
        assert_eq!(
            path.parent(),
            Some(dir.join(format!("peer{slot}")).as_path())
        );
        let report = DesyncReport::parse(&std::fs::read_to_string(&path).expect("read"))
            .expect("parse the report");
        assert_eq!(report.frame, desync.frame);
        assert_eq!(report.crc_frame, Some(500));
        assert_eq!(report.dump_frame, Some(500));
        assert!(!report.dump.is_empty());
        assert_eq!(report.crcs.len(), 2, "{:?}", report.crcs);
        // The replay says it desynced.
        let replay = replay_of(&dir.join(format!("peer{slot}")), peer);
        let file = parse_replay_strict(&std::fs::read(&replay).expect("read")).expect("parse");
        assert!(file.header.desync_game);
        reports.push(report);
    }
    assert_eq!(reports[0].frame, reports[1].frame);

    let d = diff(&reports[0], &reports[1]);
    eprint!("{}", diff_text(&reports[0], &reports[1]));
    // The nudged object is the one with the lowest ID.
    let lowest = reports[0]
        .dump
        .iter()
        .filter_map(|line| line.strip_prefix("CRC of Object "))
        .filter_map(|rest| rest.split(' ').next()?.parse::<u32>().ok())
        .min()
        .expect("objects in the dump");
    match &d.first {
        Some(Difference::Object { id, field, .. }) => {
            assert_eq!(*id, lowest);
            assert_eq!(field, "m_experienceTracker");
        }
        other => panic!("not an object difference: {other:?}"),
    }
    assert_eq!(d.objects_differing, 1, "{d:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
