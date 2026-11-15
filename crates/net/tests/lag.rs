//! Lag tolerance, measured: two in-process peers over loopback UDP behind
//! a simulated link (one-way delay, jitter, random loss, outage bursts and
//! the reordering jitter causes), on a fake 1 ms clock, under the retail
//! and the enhanced [`NetProfile`]. Both peers must execute identical
//! commands on every frame under every link and profile; the enhanced
//! profile must stall less than retail on the lossy links.
//!
//! The metrics, per run: effective frames per second, stalls (gaps of more
//! than 100 ms between two logic frames, against 33 ms nominal), the
//! longest stall, the total stalled time, how often the disconnect screen
//! came up, and the mean run-ahead (input delay in frames). Run with
//! `--nocapture` to see the table.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iron_dunes_formats::game_info::{GameInfo, SlotState};
use iron_dunes_formats::replay::ReplayArgument;
use iron_dunes_net::command::GameMessage;
use iron_dunes_net::connection_manager::NetEvent;
use iron_dunes_net::frame_metrics::NetworkTiming;
use iron_dunes_net::link_sim::{link_filter, LinkClock, LinkSpec};
use iron_dunes_net::network::{Network, MSG_FRAME_TICK, MSG_LOGIC_CRC};
use iron_dunes_net::profile::NetProfile;
use iron_dunes_net::transport::Transport;

const LOCALHOST: u32 = 0x7f00_0001;
const MSG_TEST_COMMAND: i32 = 1001;
/// A gap between logic frames longer than this is a stall.
const STALL_MS: u64 = 100;

/// The fake clock, shared with the link filters.
#[derive(Clone, Default)]
struct Clock(Arc<AtomicU64>);

impl Clock {
    fn set(&self, ms: u64) {
        self.0.store(ms, Ordering::Relaxed);
    }
    fn link(&self) -> LinkClock {
        let inner = self.0.clone();
        Arc::new(move || inner.load(Ordering::Relaxed))
    }
}

struct Peer {
    slot: usize,
    net: Network,
    frame: u32,
    executed: Vec<Vec<GameMessage>>,
    issued: u32,
    last_issue_frame: u32,
    issue_every: u32,
    /// Fake ms of each frame advance.
    advanced_at: Vec<u64>,
    screens: u32,
    run_ahead_sum: u64,
}

impl Peer {
    fn new(slot: usize, issue_every: u32, profile: NetProfile) -> (Self, u16) {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, 0).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::with_profile(NetworkTiming::RETAIL, profile);
        net.set_local_address(LOCALHOST, port);
        net.attach_transport(transport);
        for s in 0..2 {
            net.set_slot_player_index(s, Some(s as i32 + 1));
        }
        (
            Self {
                slot,
                net,
                frame: 0,
                executed: Vec::new(),
                issued: 0,
                last_issue_frame: u32::MAX,
                issue_every,
                advanced_at: Vec::new(),
                screens: 0,
                run_ahead_sum: 0,
            },
            port,
        )
    }

    fn step(&mut self, now_ms: u64) {
        let mut local = Vec::new();
        let new_frame = self.frame >= 1
            && self.frame.is_multiple_of(self.issue_every)
            && self.last_issue_frame != self.frame;
        if new_frame && self.frame.is_multiple_of(100) {
            let mut crc = GameMessage::new(MSG_LOGIC_CRC);
            crc.arguments.push(ReplayArgument::Integer(0x1234_5678));
            local.push(crc);
        }
        local.push(GameMessage::new(MSG_FRAME_TICK));
        if new_frame {
            self.last_issue_frame = self.frame;
            let mut msg = GameMessage::new(MSG_TEST_COMMAND);
            msg.arguments
                .push(ReplayArgument::Integer(self.slot as i32));
            msg.arguments
                .push(ReplayArgument::Integer(self.issued as i32));
            msg.arguments
                .push(ReplayArgument::Integer(self.frame as i32));
            local.push(msg);
            self.issued += 1;
        }
        self.net
            .update(self.frame, &mut local, Duration::from_millis(now_ms));
        if self.net.is_frame_data_ready() {
            let commands = self.net.take_frame_commands();
            self.executed.push(commands);
            self.advanced_at.push(now_ms);
            self.run_ahead_sum += u64::from(self.net.run_ahead());
            self.frame += 1;
        }
        for event in self.net.take_events() {
            if event == NetEvent::DisconnectScreenOn {
                self.screens += 1;
            }
        }
    }
}

/// What one run measured, for one peer.
#[derive(Debug, Clone, Copy)]
struct Metrics {
    fps: f64,
    stalls: usize,
    max_stall_ms: u64,
    stalled_ms: u64,
    screens: u32,
    mean_run_ahead: f64,
}

fn metrics(peer: &Peer, start_ms: u64, end_ms: u64) -> Metrics {
    let mut stalls = 0;
    let mut max_stall_ms = 0;
    let mut stalled_ms = 0;
    let mut last = start_ms;
    for &at in &peer.advanced_at {
        let gap = at - last;
        if gap > STALL_MS && last != start_ms {
            stalls += 1;
            stalled_ms += gap;
            max_stall_ms = max_stall_ms.max(gap);
        }
        last = at;
    }
    Metrics {
        fps: peer.frame as f64 * 1000.0 / (end_ms - start_ms) as f64,
        stalls,
        max_stall_ms,
        stalled_ms,
        screens: peer.screens,
        mean_run_ahead: peer.run_ahead_sum as f64 / peer.frame.max(1) as f64,
    }
}

fn two_player_game(ports: [u16; 2]) -> GameInfo {
    let mut info = GameInfo::default();
    for (slot, &port) in ports.iter().enumerate() {
        let s = &mut info.slots[slot];
        s.state = SlotState::Player;
        s.name = format!("Player{slot}").encode_utf16().collect();
        s.ip = LOCALHOST;
        s.port = port;
    }
    info
}

/// Runs both peers for `seconds` of fake time over `spec` (each
/// direction its own link) and checks their commands agree.
fn run_link(spec: LinkSpec, profile: NetProfile, seconds: u64, seed: u64) -> [Metrics; 2] {
    let (mut a, port_a) = Peer::new(0, 3, profile);
    let (mut b, port_b) = Peer::new(1, 4, profile);
    let info = two_player_game([port_a, port_b]);
    a.net.parse_user_list(&info, 0);
    b.net.parse_user_list(&info, 1);
    let clock = Clock::default();
    a.net
        .set_incoming_filter(Some(link_filter(spec, clock.link(), seed)));
    b.net
        .set_incoming_filter(Some(link_filter(spec, clock.link(), seed ^ 0x9e37_79b9)));
    let start = 10_000u64;
    let end = start + seconds * 1000;
    for now in start..end {
        clock.set(now);
        a.step(now);
        b.step(now);
    }
    let frames = a.executed.len().min(b.executed.len());
    assert!(frames > 100, "only {frames} frames ran");
    for frame in 0..frames {
        assert_eq!(
            a.executed[frame], b.executed[frame],
            "{profile:?} {spec:?}: frame {frame} commands differ"
        );
    }
    for (slot, peer) in [(0i32, &a), (1i32, &b)] {
        let seen: Vec<i32> = a.executed[..frames]
            .iter()
            .flatten()
            .filter(|m| {
                m.message_type == MSG_TEST_COMMAND
                    && m.arguments[0] == ReplayArgument::Integer(slot)
            })
            .map(|m| match m.arguments[1] {
                ReplayArgument::Integer(i) => i,
                _ => panic!("bad argument"),
            })
            .collect();
        let expected: Vec<i32> = (0..seen.len() as i32).collect();
        assert_eq!(seen, expected, "slot {slot} commands lost or reordered");
        assert!(seen.len() as u32 <= peer.issued);
    }
    [metrics(&a, start, end), metrics(&b, start, end)]
}

/// The links: a clean LAN, Wi-Fi-like jitter, random loss, outages and a
/// bad internet path.
fn scenarios() -> Vec<(&'static str, LinkSpec)> {
    vec![
        ("lan 1ms", LinkSpec::clean(1)),
        (
            "jitter 20+-30ms",
            LinkSpec {
                jitter_ms: 30,
                ..LinkSpec::clean(20)
            },
        ),
        (
            "loss 2%",
            LinkSpec {
                loss_permille: 20,
                ..LinkSpec::clean(2)
            },
        ),
        (
            "loss 5% 20+-15ms",
            LinkSpec {
                delay_ms: 20,
                jitter_ms: 15,
                loss_permille: 50,
                outage: None,
                bursts: None,
                ..LinkSpec::clean(0)
            },
        ),
        (
            "outage 400ms/7s",
            LinkSpec {
                outage: Some((7_000, 400)),
                ..LinkSpec::clean(2)
            },
        ),
        (
            "bad 60+-40ms 3% 600ms/15s",
            LinkSpec {
                delay_ms: 60,
                jitter_ms: 40,
                loss_permille: 30,
                outage: Some((15_000, 600)),
                bursts: None,
                ..LinkSpec::clean(0)
            },
        ),
    ]
}

fn row(name: &str, profile: NetProfile, m: &[Metrics; 2]) -> String {
    let worst = if m[0].stalled_ms >= m[1].stalled_ms {
        m[0]
    } else {
        m[1]
    };
    format!(
        "{name:<27} {:<8} fps {:>5.2} stalls {:>3} max {:>5} ms total {:>6} ms screens {} run-ahead {:>5.1}",
        format!("{profile:?}"),
        worst.fps,
        worst.stalls,
        worst.max_stall_ms,
        worst.stalled_ms,
        worst.screens,
        worst.mean_run_ahead
    )
}

#[test]
fn retail_and_enhanced_profiles_under_impaired_links() {
    let seconds = 120;
    let mut table = Vec::new();
    let mut results = Vec::new();
    for (index, (name, spec)) in scenarios().into_iter().enumerate() {
        let seed = 0x5eed_0000 + index as u64;
        let retail = run_link(spec, NetProfile::Retail, seconds, seed);
        let enhanced = run_link(spec, NetProfile::Enhanced, seconds, seed);
        table.push(row(name, NetProfile::Retail, &retail));
        table.push(row(name, NetProfile::Enhanced, &enhanced));
        results.push((name, spec, retail, enhanced));
    }
    eprintln!("{}", table.join("\n"));
    for (name, spec, retail, enhanced) in results {
        let total = |m: &[Metrics; 2]| m[0].stalled_ms.max(m[1].stalled_ms);
        if spec.loss_permille > 0 || spec.outage.is_some() {
            assert!(
                total(&enhanced) < total(&retail),
                "{name}: enhanced stalled {} ms, retail {} ms",
                total(&enhanced),
                total(&retail)
            );
        }
        // Enhanced never runs slower overall.
        let fps = |m: &[Metrics; 2]| m[0].fps.min(m[1].fps);
        assert!(
            fps(&enhanced) >= fps(&retail) - 0.5,
            "{name}: enhanced {:.2} fps, retail {:.2}",
            fps(&enhanced),
            fps(&retail)
        );
    }
}
