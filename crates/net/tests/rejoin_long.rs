//! Rejoin late in a long game over a bad link, at the network layer with a
//! fake logic on a fake 1 ms clock: four peers (one of them the packet
//! router), logic CRCs every 100 frames, a peer that dies late in the
//! game, a long freeze while its new process catches up, and then
//! thousands of frames in lockstep.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use oxide_hour_formats::game_info::{GameInfo, SlotState};
use oxide_hour_formats::replay::ReplayArgument;
use oxide_hour_net::command::GameMessage;
use oxide_hour_net::link_sim::{link_filter, LinkClock, LinkSpec};
use oxide_hour_net::network::{Network, MSG_FRAME_TICK, MSG_LOGIC_CRC};
use oxide_hour_net::profile::NetProfile;
use oxide_hour_net::transport::Transport;

const LOCALHOST: u32 = 0x7f00_0001;
const MSG_TEST_COMMAND: i32 = 1001;
const CRC_INTERVAL: u32 = 100;

struct Peer {
    slot: usize,
    net: Network,
    frame: u32,
    executed: Vec<Vec<GameMessage>>,
    issued: u32,
    last_issue_frame: u32,
    /// A CRC computed on the last frame, sent with the next update.
    crc_due: Option<u32>,
    /// `(crc frame, execution frame)` of each CRC sent.
    crc_sends: Vec<(u32, u32)>,
    /// Starvation: per million, the chance each ms that the process is
    /// descheduled for 100-600 ms (a loaded machine), and until when.
    starve: u64,
    asleep_until: u64,
    rng: u64,
}

impl Peer {
    fn new(
        slot: usize,
        port: u16,
        peers: usize,
        clock: &LinkClock,
        spec: LinkSpec,
        mesh: bool,
    ) -> (Self, u16) {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, port).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::with_profile(
            oxide_hour_net::frame_metrics::NetworkTiming::RETAIL,
            NetProfile::Enhanced,
        );
        net.set_local_address(LOCALHOST, port);
        net.set_mesh(mesh);
        net.attach_transport(transport);
        net.set_record_sent(true);
        for s in 0..peers {
            net.set_slot_player_index(s, Some(s as i32 + 1));
        }
        net.set_incoming_filter(Some(link_filter(
            spec,
            Arc::clone(clock),
            0x5eed_0000 + slot as u64 * 7919 + u64::from(port),
        )));
        (
            Self {
                slot,
                net,
                frame: 0,
                executed: Vec::new(),
                issued: 0,
                last_issue_frame: u32::MAX,
                crc_due: None,
                crc_sends: Vec::new(),
                starve: 0,
                asleep_until: 0,
                rng: 0x9e37_79b9_7f4a_7c15
                    ^ (slot as u64 + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9)
                    ^ u64::from(port),
            },
            port,
        )
    }

    fn step(&mut self, now_ms: u64) {
        if self.starve > 0 {
            if now_ms < self.asleep_until {
                return;
            }
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 7;
            self.rng ^= self.rng << 17;
            if self.rng % 1_000_000 < self.starve {
                self.asleep_until = now_ms + 100 + self.rng / 1_000_000 % 500;
                return;
            }
        }
        let mut local = Vec::new();
        let crc_frame = self.crc_due.take();
        if let Some(crc_frame) = crc_frame {
            let mut crc = GameMessage::new(MSG_LOGIC_CRC);
            crc.arguments
                .push(ReplayArgument::Integer(crc_frame as i32));
            crc.arguments.push(ReplayArgument::Boolean(false));
            local.push(crc);
        }
        local.push(GameMessage::new(MSG_FRAME_TICK));
        let every = 3 + self.slot as u32;
        if self.frame >= 1
            && self.frame.is_multiple_of(every)
            && self.last_issue_frame != self.frame
        {
            self.last_issue_frame = self.frame;
            let mut msg = GameMessage::new(MSG_TEST_COMMAND);
            msg.arguments
                .push(ReplayArgument::Integer(self.slot as i32));
            msg.arguments
                .push(ReplayArgument::Integer(self.issued as i32));
            local.push(msg);
            self.issued += 1;
        }
        self.net
            .update(self.frame, &mut local, Duration::from_millis(now_ms));
        for (exec, message) in self.net.take_sent_log() {
            if message.message_type == MSG_LOGIC_CRC {
                if let Some(crc_frame) = crc_frame {
                    self.crc_sends.push((crc_frame, exec));
                }
            }
        }
        if self.net.is_frame_data_ready() {
            self.executed.push(self.net.take_frame_commands());
            if self.frame > 0 && self.frame.is_multiple_of(CRC_INTERVAL) {
                self.crc_due = Some(self.frame);
            }
            self.frame += 1;
        }
        let _ = self.net.take_events();
    }
}

fn game(ports: &[u16]) -> GameInfo {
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

struct Case {
    peers: usize,
    dead: usize,
    /// Fake ms the peer dies at.
    die_at: u64,
    /// How long the new process takes to come back and ask (relaunch).
    relaunch_ms: u64,
    /// How long it re-simulates before it enters lockstep.
    freeze_ms: u64,
    spec: LinkSpec,
    /// Fake ms to play on after the rejoin.
    after_ms: u64,
    /// [`Peer::starve`] for every process.
    starve: u64,
    /// Every peer plays the mesh.
    mesh: bool,
}

/// Runs `case`; the frames each peer reached.
fn run(case: &Case) -> Vec<u32> {
    let now = Arc::new(AtomicU64::new(0));
    let clock_now = Arc::clone(&now);
    let clock: LinkClock = Arc::new(move || clock_now.load(Ordering::SeqCst));
    let mut peers: Vec<Option<Peer>> = Vec::new();
    let mut ports = Vec::new();
    for slot in 0..case.peers {
        let (mut peer, port) = Peer::new(slot, 0, case.peers, &clock, case.spec, case.mesh);
        peer.starve = case.starve;
        peers.push(Some(peer));
        ports.push(port);
    }
    let info = game(&ports);
    for (slot, peer) in peers.iter_mut().enumerate() {
        peer.as_mut().unwrap().net.parse_user_list(&info, slot);
    }
    let mut t = 10_000u64;
    let step_all = |peers: &mut Vec<Option<Peer>>, t: u64| {
        now.store(t, Ordering::SeqCst);
        for peer in peers.iter_mut().flatten() {
            peer.step(t);
        }
    };
    while t < case.die_at {
        step_all(&mut peers, t);
        t += 1;
    }
    let dead = peers[case.dead].take().unwrap();
    let dead_crcs = dead.crc_sends.clone();
    drop(dead);
    let ask_at = t + case.relaunch_ms;
    while t < ask_at {
        step_all(&mut peers, t);
        t += 1;
    }
    // The first human other than the rejoiner serves it.
    let server = (0..case.peers).find(|&s| s != case.dead).unwrap();
    // The survivor holds the request until the point settles.
    let point = loop {
        let s = peers[server].as_mut().unwrap();
        if let Some(point) = s.net.begin_rejoin(case.dead as u32, s.frame) {
            break point;
        }
        if t >= ask_at + 45_000 {
            for peer in peers.iter().flatten() {
                eprintln!(
                    "slot {} frame {} wait {:?} data {}",
                    peer.slot,
                    peer.frame,
                    peer.net.wait_cause(),
                    peer.net.connection_manager().frame_status(peer.frame)
                );
            }
            panic!("the rejoin point never settled");
        }
        step_all(&mut peers, t);
        t += 1;
    };
    let asked_for = t - ask_at;
    let log = peers[server].as_ref().unwrap().executed.clone();
    // The new process binds its address now; it reads nothing until it
    // has caught up.
    let (mut r, _) = Peer::new(
        case.dead,
        ports[case.dead],
        case.peers,
        &clock,
        case.spec,
        case.mesh,
    );
    r.net.parse_user_list(&info, case.dead);
    r.starve = case.starve;
    let resume_at = t + case.freeze_ms;
    while t < resume_at {
        step_all(&mut peers, t);
        t += 1;
    }
    r.executed = log;
    r.frame = point.frame;
    r.issued = r
        .executed
        .iter()
        .flatten()
        .filter(|m| {
            m.message_type == MSG_TEST_COMMAND
                && m.arguments.first() == Some(&ReplayArgument::Integer(case.dead as i32))
        })
        .count() as u32;
    r.net.resume_at(point);
    // The CRCs the dead process had sent for frames nobody has run.
    for &(crc_frame, exec) in &dead_crcs {
        if exec >= point.frame {
            let mut crc = GameMessage::new(MSG_LOGIC_CRC);
            crc.arguments
                .push(ReplayArgument::Integer(crc_frame as i32));
            crc.arguments.push(ReplayArgument::Boolean(false));
            r.net.send_at_frame(&crc, exec);
        }
    }
    // A CRC of the frame just before the point goes out live.
    if (point.frame - 1).is_multiple_of(CRC_INTERVAL)
        && !dead_crcs.iter().any(|&(f, _)| f == point.frame - 1)
    {
        r.crc_due = Some(point.frame - 1);
    }
    peers[case.dead] = Some(r);
    peers[server].as_mut().unwrap().net.finish_rejoin();
    let end = t + case.after_ms;
    while t < end {
        step_all(&mut peers, t);
        t += 1;
    }
    let frames: Vec<u32> = peers.iter().map(|p| p.as_ref().unwrap().frame).collect();
    eprintln!(
        "peers {} dead {} at {} ms, point {} (run-ahead {}) after {asked_for} ms, freeze {} ms: frames {frames:?}",
        case.peers, case.dead, case.die_at, point.frame, point.run_ahead, case.freeze_ms
    );
    let a = peers[server].as_ref().unwrap();
    let mut differ = Vec::new();
    for peer in peers.iter().flatten() {
        let n = a.executed.len().min(peer.executed.len());
        if let Some(f) = (0..n).find(|&f| a.executed[f] != peer.executed[f]) {
            eprintln!(
                "slot {} differs from slot {server} at frame {f}:\n  {:?}\n  {:?}",
                peer.slot, a.executed[f], peer.executed[f]
            );
            differ.push((peer.slot, f));
        }
    }
    assert!(differ.is_empty(), "{differ:?}");
    frames
}

fn env(name: &str, default: u64) -> u64 {
    oxide_hour_core::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// An exploration knob set: `REJOIN_LONG_*` environment variables.
#[test]
#[ignore]
fn explore() {
    let spec = match std::env::var("REJOIN_LONG_LINK").as_deref() {
        Ok("vpn") => LinkSpec::VPN,
        Ok("lan") => LinkSpec::LAN,
        _ => LinkSpec::BAD,
    };
    let case = Case {
        peers: env("REJOIN_LONG_PEERS", 4) as usize,
        dead: env("REJOIN_LONG_DEAD", 2) as usize,
        die_at: env("REJOIN_LONG_DIE_MS", 680_000),
        relaunch_ms: env("REJOIN_LONG_RELAUNCH_MS", 3_000),
        freeze_ms: env("REJOIN_LONG_FREEZE_MS", 46_000),
        spec,
        after_ms: env("REJOIN_LONG_AFTER_MS", 60_000),
        starve: env("REJOIN_LONG_STARVE", 0),
        mesh: env("REJOIN_LONG_MESH", 0) != 0,
    };
    let frames = run(&case);
    let min = *frames.iter().min().unwrap();
    let max = *frames.iter().max().unwrap();
    assert!(max - min < 200, "{frames:?}");
}

/// On a loaded machine (processes descheduled for 100-600 ms at random)
/// and a bad link, the survivor that serves the rejoin is often stuck on
/// another player's frame while the dead process's later frames are in:
/// it and the others it relayed them to would run those frames with the
/// dead process's commands while the rejoiner replaced them. The survivor
/// now holds the request until it is stuck on the dead process itself.
/// Every case here ran different commands on some peers before.
#[test]
fn a_loaded_survivor_holds_the_rejoin_until_the_dead_frames_end() {
    for (dead, die_at, freeze_ms) in [
        (1, 300_000, 30_000),
        (1, 680_000, 55_000),
        (2, 500_000, 46_000),
        (2, 690_000, 5_000),
        (3, 300_000, 5_000),
        (3, 690_000, 46_000),
    ] {
        let frames = run(&Case {
            peers: 4,
            dead,
            die_at,
            relaunch_ms: 3_000,
            freeze_ms,
            spec: LinkSpec::BAD,
            after_ms: 60_000,
            starve: 2000,
            mesh: false,
        });
        let min = *frames.iter().min().unwrap();
        let max = *frames.iter().max().unwrap();
        // A minute on: everyone moved on together.
        assert!(max - min < 200, "{frames:?}");
        assert!(min > die_at as u32 / 100, "{frames:?}");
    }
}

/// Runs `cases` of `(dead, die_at, freeze_ms)` on four loaded peers over
/// the bad link, and checks everyone moved on together a minute later.
fn loaded_rejoins(cases: &[(usize, u64, u64)], mesh: bool) {
    for &(dead, die_at, freeze_ms) in cases {
        let frames = run(&Case {
            peers: 4,
            dead,
            die_at,
            relaunch_ms: 3_000,
            freeze_ms,
            spec: LinkSpec::BAD,
            after_ms: 60_000,
            starve: 2000,
            mesh,
        });
        let min = *frames.iter().min().unwrap();
        let max = *frames.iter().max().unwrap();
        assert!(max - min < 200, "{frames:?}");
        assert!(min > die_at as u32 / 100, "{frames:?}");
    }
}

/// The packet router sent its own commands to each survivor directly, so
/// when it dies they hold different amounts of them, and one may already
/// have run a frame past the server's next with them. The server agrees
/// the point with every survivor first (`rejoin_cut`): each holds its next
/// frame, the point is the latest, and all forget what the dead process
/// sent from there on. Before, the rejoiner ran its own (empty) commands
/// for frames the others ran with the dead router's: most of these broke.
#[test]
fn a_dead_router_rejoins_at_a_point_every_survivor_agreed() {
    loaded_rejoins(
        &[
            (0, 300_000, 5_000),
            (0, 330_000, 41_000),
            (0, 360_000, 17_000),
            (0, 420_000, 53_000),
            (0, 480_000, 29_000),
            (0, 570_000, 41_000),
            (0, 630_000, 5_000),
            (0, 690_000, 46_000),
        ],
        false,
    );
}

/// In the mesh every peer sends its commands to every other directly, so
/// any peer's death leaves the survivors holding different amounts of its
/// commands: the same agreement applies.
#[test]
fn a_dead_mesh_peer_rejoins_at_a_point_every_survivor_agreed() {
    loaded_rejoins(
        &[
            (0, 330_000, 17_000),
            (1, 360_000, 41_000),
            (2, 480_000, 5_000),
            (3, 570_000, 29_000),
            (2, 630_000, 53_000),
            (1, 690_000, 5_000),
        ],
        true,
    );
}
