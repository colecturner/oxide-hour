//! Not in retail: the in-game network overlay of a LAN game, a small text
//! panel near the top right corner toggled with F11 ([`TOGGLE_KEY`]; retail's
//! `CommandMap.ini` binds F1-F9 and F12, not F10 or F11).
//!
//! It shows [`NetStats`] (`oxide_hour_net::stats`): the profile, the logic
//! frame, the run-ahead and frame rate the packet router set
//! (`RunAheadMetrics`), our display rate and the frame-info round trip
//! (`FrameMetrics`), the stalls so far and the current wait, the traffic,
//! and for each player their slot, name, ack round trip ("ping"), resends
//! in the current ten-second retry window, queued commands and reported
//! frame rate.
//!
//! The logic thread's frame callback takes a snapshot on every call, idle
//! calls included ([`observe`]); the window draws the latest one
//! ([`draw`]). `OXIDE_HOUR_NET_OVERLAY=1` shows the panel from the start
//! of each game; `OXIDE_HOUR_NET_OVERLAY_SHOT=<frame>:<path>` also saves a
//! screenshot once the logic reaches that frame (for
//! `tools/lan_two_viewers.sh`).
//!
//! Desync recovery's banner ([`draw_resync`]) is drawn whether or not the
//! panel is shown: "Resyncing..." with the transfer's progress while the
//! game is held, then "Resynced" or "Resync failed: <reason>" for a few
//! seconds.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use oxide_hour_tools::lan_recovery::{RecoveryPhase, RecoveryStatus};

use oxide_hour_net::network::Network;
use oxide_hour_net::stats::{NetStats, StallMeter};
use winit::keyboard::KeyCode;

/// The key that shows and hides the panel.
pub const TOGGLE_KEY: KeyCode = KeyCode::F11;
/// Shows the panel from the start of a game when set (to anything but 0).
pub const SHOW_ENV: &str = "OXIDE_HOUR_NET_OVERLAY";
/// `<frame>:<path>`: a screenshot once the logic reaches the frame.
pub const SHOT_ENV: &str = "OXIDE_HOUR_NET_OVERLAY_SHOT";

struct Overlay {
    shown: bool,
    stats: Option<NetStats>,
    stalls: StallMeter,
    /// The screenshot asked for by [`SHOT_ENV`], not yet due.
    shot: Option<(u32, PathBuf)>,
    /// The screenshot to take at the next redraw.
    shot_due: Option<PathBuf>,
    /// The latest desync recovery, and when it ended.
    resync: Option<(RecoveryStatus, Option<Instant>)>,
}

static OVERLAY: Mutex<Overlay> = Mutex::new(Overlay {
    shown: false,
    stats: None,
    stalls: StallMeter::new(),
    shot: None,
    shot_due: None,
    resync: None,
});

fn overlay<R>(f: impl FnOnce(&mut Overlay) -> R) -> Option<R> {
    OVERLAY.lock().ok().map(|mut o| f(&mut o))
}

/// Shows or hides the panel; whether it is now shown.
pub fn toggle() -> bool {
    overlay(|o| {
        o.shown = !o.shown;
        o.shown
    })
    .unwrap_or(false)
}

fn parse_shot(value: &str) -> Option<(u32, PathBuf)> {
    let (frame, path) = value.split_once(':')?;
    Some((frame.trim().parse().ok()?, PathBuf::from(path)))
}

/// A LAN game starts: no snapshot yet, no stalls, and the environment's
/// panel and screenshot.
pub(super) fn begin_game() {
    let show = oxide_hour_core::env::var(SHOW_ENV).is_ok_and(|v| !v.is_empty() && v != "0");
    let shot = oxide_hour_core::env::var(SHOT_ENV)
        .ok()
        .and_then(|v| parse_shot(&v));
    overlay(|o| {
        o.shown |= show || shot.is_some();
        o.stats = None;
        o.stalls = StallMeter::new();
        o.shot = shot;
        o.shot_due = None;
        o.resync = None;
    });
}

/// The game is over: nothing more to draw.
pub(super) fn end_game() {
    overlay(|o| {
        o.stats = None;
        o.shot = None;
        o.resync = None;
    });
}

/// A frame callback's desync-recovery state (`LanFrame::recovery`).
pub(super) fn observe_recovery(status: Option<RecoveryStatus>) {
    overlay(|o| {
        o.resync = match (status, o.resync.take()) {
            (None, _) => None,
            // The same session: keep when it ended.
            (Some(new), Some((old, ended))) if old.frame == new.frame && old.phase == new.phase => {
                Some((new, ended))
            }
            (Some(new), _) => {
                let ended = (new.phase != RecoveryPhase::Running).then(Instant::now);
                Some((new, ended))
            }
        };
    });
}

/// How long the outcome stays up.
const RESYNCED_SHOWN: Duration = Duration::from_secs(4);
const RESYNC_FAILED_SHOWN: Duration = Duration::from_secs(10);

/// The banner's text, `since` the session ended (`None` while it runs).
pub fn resync_line(status: &RecoveryStatus, since: Option<Duration>) -> Option<String> {
    let shown = match status.phase {
        RecoveryPhase::Running => true,
        RecoveryPhase::Done => since.is_none_or(|s| s < RESYNCED_SHOWN),
        RecoveryPhase::Failed(_) => since.is_none_or(|s| s < RESYNC_FAILED_SHOWN),
    };
    shown.then(|| status.text())
}

/// The desync-recovery banner, centred below the desync banner.
pub fn draw_resync(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let Some((line, phase)) = overlay(|o| {
        let (status, ended) = o.resync.as_ref()?;
        let line = resync_line(status, ended.map(|at| at.elapsed()))?;
        Some((line, status.phase))
    })
    .flatten() else {
        return;
    };
    let scale = 1.6 * h / 800.0;
    let tw = crate::hud::HudFrame::text_width(&line, scale);
    let tall = 26.0 * scale;
    let y = h * 0.18;
    let background = match phase {
        RecoveryPhase::Running => [0.0, 0.0, 0.0, 0.75],
        RecoveryPhase::Done => [0.0, 0.3, 0.0, 0.8],
        RecoveryPhase::Failed(_) => [0.4, 0.0, 0.0, 0.85],
    };
    let pad = 12.0 * scale;
    frame.rect((w - tw) / 2.0 - pad, y, tw + 2.0 * pad, tall, background);
    frame.text(
        (w - tw) / 2.0,
        y + 17.0 * scale,
        scale,
        &line,
        [1.0, 1.0, 1.0, 1.0],
    );
}

/// A frame callback (idle or not): the network's state now.
pub(super) fn observe(network: &Network) {
    let stats = network.stats();
    overlay(|o| {
        o.stalls.observe(stats.waiting_ms);
        if let Some((frame, path)) = &o.shot {
            if stats.logic_frame >= *frame {
                o.shot_due = Some(path.clone());
                o.shot = None;
            }
        }
        o.stats = Some(stats);
    });
}

/// The screenshot [`SHOT_ENV`] asked for, once due (the panel is drawn
/// in the same redraw).
pub fn take_shot() -> Option<PathBuf> {
    overlay(|o| o.shot_due.take()).flatten()
}

fn seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

fn rate(bytes: f32, packets: f32) -> String {
    format!("{:.1} KB/s {:.0} pkt/s", bytes / 1024.0, packets)
}

/// The panel's lines.
pub fn lines(stats: &NetStats, stalls: &StallMeter) -> Vec<String> {
    let latency_s = if stats.profile.is_enhanced() {
        stats.enhanced_latency_s
    } else {
        stats.frame_latency_s
    };
    let mut out = vec![
        format!("Network: {:?} profile", stats.profile),
        format!(
            "frame {}  run-ahead {}  {} fps (display {})",
            stats.logic_frame, stats.run_ahead, stats.frame_rate, stats.average_fps
        ),
        format!(
            "latency {:.0} ms  cushion {}",
            latency_s * 1000.0,
            stats.minimum_cushion
        ),
    ];
    let mut stall = format!("stalls {}", stalls.stalls());
    if stalls.stalls() > 0 {
        stall += &format!(
            " ({} total, longest {})",
            seconds(stalls.stalled_ms()),
            seconds(u64::from(stalls.longest_ms.max(stalls.current_ms)))
        );
    }
    if stats.waiting_ms >= 100 {
        stall += &format!("  waiting {}", seconds(u64::from(stats.waiting_ms)));
    }
    if stats.disconnect_screen {
        stall += "  (disconnect screen)";
    }
    out.push(stall);
    out.push(format!(
        "in {}  out {}",
        rate(
            stats.incoming_bytes_per_second,
            stats.incoming_packets_per_second
        ),
        rate(
            stats.outgoing_bytes_per_second,
            stats.outgoing_packets_per_second
        )
    ));
    for peer in &stats.peers {
        let name = if peer.name.is_empty() {
            format!("Player {}", peer.slot + 1)
        } else {
            peer.name.clone()
        };
        let mut line = format!("{} {name}", peer.slot);
        let mut tags = Vec::new();
        if peer.local {
            tags.push("you");
        }
        if peer.slot == stats.packet_router_slot {
            tags.push("router");
        }
        if !peer.connected {
            tags.push("gone");
        }
        if !tags.is_empty() {
            line += &format!(" ({})", tags.join(", "));
        }
        if let Some(ack) = peer.ack_latency_ms {
            line += &format!("  ping {ack:.0} ms");
        }
        if let Some((srtt, var)) = peer.round_trip_ms {
            line += &format!(" (rtt {srtt:.0}+-{var:.0})");
        }
        if !peer.local {
            line += &format!("  resends {}  queued {}", peer.resends, peer.queued);
        }
        if peer.fps >= 0 {
            line += &format!("  {} fps", peer.fps);
        }
        out.push(line);
    }
    out
}

/// The panel over the game, when shown and a LAN game is running.
pub fn draw(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let Some(text) = overlay(|o| {
        o.shown
            .then(|| o.stats.as_ref().map(|s| lines(s, &o.stalls)))
            .flatten()
    })
    .flatten() else {
        return;
    };
    let scale = h / 800.0;
    let step = 14.0 * scale;
    let pad = 6.0 * scale;
    let width = text
        .iter()
        .map(|l| crate::hud::HudFrame::text_width(l, scale))
        .fold(0.0, f32::max);
    // Below the general's button and left of the special power shortcuts
    // down the right edge.
    let x = w - width - 70.0 * scale;
    let y = h * 0.06;
    frame.rect(
        x - pad,
        y - step,
        width + 2.0 * pad,
        step * text.len() as f32 + pad,
        [0.0, 0.0, 0.0, 0.55],
    );
    for (k, line) in text.iter().enumerate() {
        let colour = if k == 0 {
            [1.0, 0.9, 0.4, 1.0]
        } else {
            [0.85, 0.95, 0.85, 1.0]
        };
        frame.text(x, y + step * k as f32, scale, line, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_net::command::NetLocalStatus;
    use oxide_hour_net::profile::NetProfile;
    use oxide_hour_net::stats::PeerStats;

    fn stats() -> NetStats {
        let peer = |slot: u32, name: &str, local: bool| PeerStats {
            slot,
            name: name.to_owned(),
            local,
            connected: true,
            ack_latency_ms: (!local).then_some(18.4),
            round_trip_ms: (!local).then_some((15.2, 3.1)),
            resends: 2,
            queued: 3,
            fps: 30,
            reported_latency_s: 0.02,
        };
        NetStats {
            profile: NetProfile::Enhanced,
            local_status: NetLocalStatus::Ingame,
            local_slot: 1,
            packet_router_slot: 0,
            logic_frame: 1234,
            run_ahead: 6,
            frame_rate: 30,
            average_fps: 29,
            frame_latency_s: 0.05,
            enhanced_latency_s: 0.031,
            minimum_cushion: 4,
            waiting_ms: 400,
            disconnect_screen: false,
            incoming_bytes_per_second: 2048.0,
            outgoing_bytes_per_second: 1536.0,
            incoming_packets_per_second: 40.0,
            outgoing_packets_per_second: 38.0,
            peers: vec![peer(0, "Alice", false), peer(1, "", true)],
        }
    }

    #[test]
    fn the_panel_lists_the_game_and_each_player() {
        let mut stalls = StallMeter::new();
        stalls.observe(600);
        stalls.observe(0);
        stalls.observe(400);
        assert_eq!(
            lines(&stats(), &stalls),
            [
                "Network: Enhanced profile",
                "frame 1234  run-ahead 6  30 fps (display 29)",
                "latency 31 ms  cushion 4",
                "stalls 2 (1.0 s total, longest 0.6 s)  waiting 0.4 s",
                "in 2.0 KB/s 40 pkt/s  out 1.5 KB/s 38 pkt/s",
                "0 Alice (router)  ping 18 ms (rtt 15+-3)  resends 2  queued 3  30 fps",
                "1 Player 2 (you)  30 fps",
            ]
        );
    }

    #[test]
    fn a_quiet_retail_game_shows_no_stall_detail() {
        let mut s = stats();
        s.profile = NetProfile::Retail;
        s.waiting_ms = 20;
        s.peers[0].round_trip_ms = None;
        s.peers[0].fps = -1;
        let text = lines(&s, &StallMeter::new());
        assert_eq!(text[0], "Network: Retail profile");
        assert_eq!(text[2], "latency 50 ms  cushion 4");
        assert_eq!(text[3], "stalls 0");
        assert_eq!(text[5], "0 Alice (router)  ping 18 ms  resends 2  queued 3");
    }

    #[test]
    fn the_resync_banner_shows_progress_then_the_outcome_for_a_while() {
        use oxide_hour_net::recovery::{RecoveryFailure, RecoveryRole};
        let mut status = RecoveryStatus {
            frame: 509,
            role: RecoveryRole::Client,
            phase: RecoveryPhase::Running,
            chunks: 3850,
            total_chunks: 7700,
        };
        assert_eq!(
            resync_line(&status, None).as_deref(),
            Some("Resyncing... 50% (1.7 of 3.4 MB)")
        );
        status.phase = RecoveryPhase::Done;
        let s = Duration::from_secs;
        assert_eq!(
            resync_line(&status, Some(s(1))).as_deref(),
            Some("Resynced")
        );
        assert_eq!(resync_line(&status, Some(s(5))), None);
        status.phase = RecoveryPhase::Failed(RecoveryFailure::RestoreError);
        assert_eq!(
            resync_line(&status, Some(s(5))).as_deref(),
            Some("Resync failed: the state could not be loaded")
        );
        assert_eq!(resync_line(&status, Some(s(11))), None);
    }

    #[test]
    fn the_screenshot_knob_names_a_frame_and_a_path() {
        assert_eq!(
            parse_shot("900:/tmp/a:b.png"),
            Some((900, PathBuf::from("/tmp/a:b.png")))
        );
        assert_eq!(parse_shot("x:/tmp/a.png"), None);
        assert_eq!(parse_shot("900"), None);
    }
}
