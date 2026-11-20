//! Two in-process peers over loopback UDP run the lockstep exchange
//! against a fake logic that advances only when the network says the
//! frame's commands are in. Both must execute the same commands on every
//! frame, follow the packet router's run-ahead changes on the same frames,
//! and keep to the frame rate on a fake clock.

use std::net::Ipv4Addr;
use std::time::Duration;

use oxide_hour_formats::game_info::{GameInfo, SlotState};
use oxide_hour_formats::replay::ReplayArgument;
use oxide_hour_net::command::GameMessage;
use oxide_hour_net::network::{Network, MSG_FRAME_TICK, MSG_LOGIC_CRC};
use oxide_hour_net::transport::{Transport, TransportMessage};

const LOCALHOST: u32 = 0x7f00_0001;
/// A network-range message type for the test commands.
const MSG_TEST_COMMAND: i32 = 1001;

struct Peer {
    slot: usize,
    net: Network,
    /// The fake logic's frame counter (`TheGameLogic->getFrame()`).
    frame: u32,
    /// The commands executed on each frame, indexed by frame.
    executed: Vec<Vec<GameMessage>>,
    /// (frame, run-ahead) whenever the run-ahead seen at a frame changes.
    run_ahead_history: Vec<(u32, u32)>,
    frame_rates: Vec<u32>,
    issued: u32,
    /// The frame a command was last issued on, so one goes out per frame.
    last_issue_frame: u32,
    issue_every: u32,
}

impl Peer {
    fn new(slot: usize, issue_every: u32) -> (Self, u16) {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, 0).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::new();
        net.set_local_address(LOCALHOST, port);
        net.attach_transport(transport);
        // Player list index = slot + 1, as if slot 0 were "player0" after
        // the neutral player.
        for s in 0..2 {
            net.set_slot_player_index(s, Some(s as i32 + 1));
        }
        (
            Self {
                slot,
                net,
                frame: 0,
                executed: Vec::new(),
                run_ahead_history: Vec::new(),
                frame_rates: Vec::new(),
                issued: 0,
                last_issue_frame: u32::MAX,
                issue_every,
            },
            port,
        )
    }

    fn step(&mut self, now: Duration) {
        // TheCommandList as retail builds it: messages the logic appended
        // last frame (its CRC), then GameClient's MSG_FRAME_TICK, then the
        // player's commands translated this client frame.
        let mut local = Vec::new();
        let new_frame = self.frame >= 1
            && self.frame.is_multiple_of(self.issue_every)
            && self.last_issue_frame != self.frame;
        if new_frame && self.frame.is_multiple_of(100) {
            // A logic CRC travels like any network-range command, and is
            // sent before the frame tick's command counts.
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

        self.net.update(self.frame, &mut local, now);
        // Only the non-network frame tick stays with the caller.
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].message_type, MSG_FRAME_TICK);

        if self.net.is_frame_data_ready() {
            let commands = self.net.take_frame_commands();
            assert_eq!(self.executed.len(), self.frame as usize);
            self.executed.push(commands);
            let run_ahead = self.net.run_ahead();
            if self.run_ahead_history.last().map(|&(_, r)| r) != Some(run_ahead) {
                self.run_ahead_history.push((self.frame, run_ahead));
            }
            self.frame_rates.push(self.net.frame_rate());
            self.frame += 1;
        }
        let _ = self.net.take_events();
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

fn make_peers() -> (Peer, Peer) {
    let (mut a, port_a) = Peer::new(0, 3);
    let (mut b, port_b) = Peer::new(1, 4);
    let info = two_player_game([port_a, port_b]);
    a.net.parse_user_list(&info, 0);
    b.net.parse_user_list(&info, 1);
    assert!(a.net.is_packet_router());
    assert!(!b.net.is_packet_router());
    assert_eq!(Ipv4Addr::from(LOCALHOST), Ipv4Addr::LOCALHOST);
    (a, b)
}

/// Runs both peers on a 1 ms fake clock tick until both reach
/// `target_frames` (or the fake time limit). `display_fps` gives each
/// peer's reported display rate at a fake time.
fn run(
    a: &mut Peer,
    b: &mut Peer,
    start: Duration,
    target_frames: u32,
    limit: Duration,
    display_fps: impl Fn(usize, Duration) -> f32,
    mut on_tick: impl FnMut(Duration, &Peer, &Peer),
) -> Duration {
    let mut now = start;
    while (a.frame < target_frames || b.frame < target_frames) && now < start + limit {
        a.net.set_display_fps(display_fps(0, now - start));
        b.net.set_display_fps(display_fps(1, now - start));
        a.step(now);
        b.step(now);
        on_tick(now - start, a, b);
        now += Duration::from_millis(1);
    }
    now
}

fn assert_same_commands(a: &Peer, b: &Peer, min_frames: usize) {
    let frames = a.executed.len().min(b.executed.len());
    assert!(
        frames >= min_frames,
        "only {frames} frames ran (a {}, b {})",
        a.executed.len(),
        b.executed.len()
    );
    for frame in 0..frames {
        assert_eq!(
            a.executed[frame], b.executed[frame],
            "frame {frame} commands differ"
        );
    }
    // Every command each peer issued ran exactly once, from the right
    // player, `run_ahead` or more frames after it was issued.
    let all: Vec<(usize, &GameMessage)> = a.executed[..frames]
        .iter()
        .enumerate()
        .flat_map(|(f, cmds)| cmds.iter().map(move |c| (f, c)))
        .collect();
    for (peer, slot) in [(a, 0i32), (b, 1i32)] {
        let mut seen = Vec::new();
        for &(frame, msg) in &all {
            if msg.message_type != MSG_TEST_COMMAND {
                continue;
            }
            if msg.arguments[0] != ReplayArgument::Integer(slot) {
                continue;
            }
            assert_eq!(msg.player_index, slot + 1);
            let ReplayArgument::Integer(index) = msg.arguments[1] else {
                panic!("bad argument")
            };
            let ReplayArgument::Integer(issued_on) = msg.arguments[2] else {
                panic!("bad argument")
            };
            assert!(frame as i32 >= issued_on + 10, "command ran too early");
            seen.push(index);
        }
        let expected: Vec<i32> = (0..seen.len() as i32).collect();
        assert_eq!(seen, expected, "slot {slot} commands lost or reordered");
        // One command every 3 or 4 frames.
        assert!(
            seen.len() >= frames / 5,
            "slot {slot}: {} commands",
            seen.len()
        );
        assert!(seen.len() as u32 <= peer.issued);
    }
    let crcs = all
        .iter()
        .filter(|(_, m)| m.message_type == MSG_LOGIC_CRC)
        .count();
    assert!(crcs > 0, "logic CRC messages were not delivered");
}

/// Both peers changed run-ahead on the same frames, up to the frames
/// both executed.
fn assert_same_run_ahead(a: &Peer, b: &Peer) {
    let frames = a.frame.min(b.frame);
    let common = |p: &Peer| -> Vec<(u32, u32)> {
        p.run_ahead_history
            .iter()
            .copied()
            .filter(|&(f, _)| f < frames)
            .collect()
    };
    assert_eq!(common(a), common(b));
}

#[test]
fn two_peers_execute_identical_frames() {
    let (mut a, mut b) = make_peers();
    let start = Duration::from_secs(10);
    // Slot 1's display drops to 15 fps between 40 s and 70 s.
    let display = |slot: usize, t: Duration| {
        if slot == 1 && t >= Duration::from_secs(40) && t < Duration::from_secs(70) {
            15.0
        } else {
            30.0
        }
    };
    let mut frames_at = Vec::new();
    run(
        &mut a,
        &mut b,
        start,
        3200,
        Duration::from_secs(400),
        display,
        |t, a, _| {
            if t.as_millis() % 1000 == 0 {
                frames_at.push(a.frame);
            }
        },
    );

    assert_same_commands(&a, &b, 3000);

    // The router's run-ahead (30 at start) takes effect on the same
    // frames on both peers.
    assert_same_run_ahead(&a, &b);
    eprintln!("run-ahead history: {:?}", a.run_ahead_history);
    eprintln!(
        "frames per fake second: {:?}",
        frames_at
            .windows(2)
            .map(|w| w[1] - w[0])
            .collect::<Vec<_>>()
    );
    assert_eq!(a.run_ahead_history[0].1, 30);
    assert!(
        a.run_ahead_history.len() > 1,
        "run-ahead never changed: {:?}",
        a.run_ahead_history
    );
    assert!(a.run_ahead_history.iter().any(|&(_, r)| r < 30));

    // The slow display pulled the frame rate down, the slowest player
    // getting 10% more.
    let min_a = *a.frame_rates.iter().min().unwrap();
    let min_b = *b.frame_rates.iter().min().unwrap();
    assert!(min_a < 30, "frame rate never dropped");
    assert!(
        min_b > min_a,
        "slow player not given extra fps: {min_a} {min_b}"
    );

    // Pacing: at 30 fps (minus self-slugging) over fake seconds 10..30.
    let rate = (frames_at[30] - frames_at[10]) as f32 / 20.0;
    assert!((26.0..=30.5).contains(&rate), "{rate} frames per second");
}

/// A deterministic impairment: drops every `drop_every`th packet and
/// holds every `hold_every`th back until the next batch.
fn impair(drop_every: u32, hold_every: u32) -> oxide_hour_net::connection_manager::IncomingFilter {
    let mut count = 0u32;
    let mut held: Vec<TransportMessage> = Vec::new();
    Box::new(move |incoming: Vec<TransportMessage>| {
        let mut out = Vec::new();
        let released = std::mem::take(&mut held);
        for message in incoming {
            count += 1;
            if count.is_multiple_of(drop_every) {
                continue;
            }
            if count.is_multiple_of(hold_every) {
                held.push(message);
                continue;
            }
            out.push(message);
        }
        // Held packets arrive after newer ones.
        out.extend(released);
        out
    })
}

#[test]
fn lockstep_survives_packet_loss_and_reordering() {
    let (mut a, mut b) = make_peers();
    a.net.set_incoming_filter(Some(impair(13, 5)));
    b.net.set_incoming_filter(Some(impair(11, 7)));
    run(
        &mut a,
        &mut b,
        Duration::from_secs(10),
        1500,
        Duration::from_secs(1200),
        |_, _| 30.0,
        |_, _, _| {},
    );
    assert_same_commands(&a, &b, 1500);
    assert_same_run_ahead(&a, &b);
    eprintln!("impaired run-ahead history: {:?}", a.run_ahead_history);
}
