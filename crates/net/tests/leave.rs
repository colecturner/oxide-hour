//! A player leaving mid-game must not desync the players who stay.
//!
//! Three in-process peers over loopback UDP run lockstep against a fake
//! logic, each issuing a command on every frame. One survivor is held back
//! (not serviced) for a while so that it is the run-ahead behind the others
//! when the leaver goes: the case where retail's survivors disagree, since
//! the ones ahead have already executed the leaver's last frames and the
//! one behind drops them with the leaver's frame data. Then everyone
//! resumes, and the survivors play on well past the leave. They must have
//! executed exactly the same commands on every frame, the leaver's
//! included.
//!
//! - An abrupt leave is `Network::quit_game` (the disconnect screen's
//!   quit). Retail drops the leaver at once on `DisconnectPlayer`
//!   (`DisconnectManager::processDisconnectPlayer`), which is the hole;
//!   [`NetProfile::Enhanced`] closes it (see `ConnectionCore::defer_leave`),
//!   so these tests run Enhanced.
//! - A graceful leave is the quit menu's `MSG_CLEAR_GAME_DATA`: a
//!   frame-synchronised `PlayerLeave` that every peer processes on the same
//!   frame. That is retail's own behaviour and holds under both profiles.

use std::time::Duration;

use iron_dunes_formats::game_info::{GameInfo, SlotState};
use iron_dunes_formats::replay::ReplayArgument;
use iron_dunes_net::command::{GameMessage, NetLocalStatus};
use iron_dunes_net::frame_metrics::NetworkTiming;
use iron_dunes_net::network::{Network, MSG_CLEAR_GAME_DATA, MSG_FRAME_TICK};
use iron_dunes_net::profile::NetProfile;
use iron_dunes_net::transport::Transport;

const LOCALHOST: u32 = 0x7f00_0001;
/// A network-range message type for the test commands.
const MSG_TEST_COMMAND: i32 = 1001;
const PEERS: usize = 3;
const TICK: Duration = Duration::from_millis(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leave {
    /// `Network::quit_game`, then two seconds of `liteupdate` while the
    /// queues drain, as `lan_game` does.
    Quit,
    /// `MSG_CLEAR_GAME_DATA` through `TheCommandList`, then normal play
    /// until the network clears the game.
    Exit,
}

struct Peer {
    slot: usize,
    net: Network,
    frame: u32,
    executed: Vec<Vec<GameMessage>>,
    /// Put `MSG_CLEAR_GAME_DATA` on the next frame's command list.
    exit_next: bool,
    /// The frame a command was last issued on: one per logic frame.
    issued_on: u32,
}

impl Peer {
    fn new(slot: usize, profile: NetProfile) -> (Self, u16) {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, 0).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::with_profile(NetworkTiming::RETAIL, profile);
        net.set_local_address(LOCALHOST, port);
        net.attach_transport(transport);
        for s in 0..PEERS {
            net.set_slot_player_index(s, Some(s as i32 + 1));
        }
        (
            Self {
                slot,
                net,
                frame: 0,
                executed: Vec::new(),
                exit_next: false,
                issued_on: 0,
            },
            port,
        )
    }

    /// One client frame: a command for this frame (once per logic frame),
    /// the frame tick, then the logic frame if the network allows it.
    fn step(&mut self, now: Duration) {
        let mut local = Vec::new();
        if self.exit_next {
            self.exit_next = false;
            local.push(GameMessage::new(MSG_CLEAR_GAME_DATA));
        }
        local.push(GameMessage::new(MSG_FRAME_TICK));
        if self.frame >= 1 && self.issued_on != self.frame {
            self.issued_on = self.frame;
            let mut msg = GameMessage::new(MSG_TEST_COMMAND);
            msg.arguments
                .push(ReplayArgument::Integer(self.slot as i32));
            msg.arguments
                .push(ReplayArgument::Integer(self.frame as i32));
            local.push(msg);
        }
        self.net.update(self.frame, &mut local, now);
        if self.net.is_frame_data_ready() {
            let commands = self.net.take_frame_commands();
            self.executed.push(commands);
            self.frame += 1;
        }
        let _ = self.net.take_events();
        let _ = self.net.take_stream_messages();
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

/// The game with `leaver` leaving once the others are well into it, with
/// `lagger` held back just before. Returns every peer and the leaver's
/// frame when it left.
fn play(profile: NetProfile, leaver: usize, lagger: usize, leave: Leave) -> (Vec<Peer>, u32) {
    let mut peers = Vec::new();
    let mut ports = Vec::new();
    for slot in 0..PEERS {
        let (peer, port) = Peer::new(slot, profile);
        peers.push(peer);
        ports.push(port);
    }
    let info = game(&ports);
    for peer in &mut peers {
        peer.net.parse_user_list(&info, peer.slot);
    }
    let mut now = Duration::from_secs(1);
    let limit = now + Duration::from_secs(120);

    // Into the game.
    while peers.iter().any(|p| p.frame < 150) && now < limit {
        for peer in &mut peers {
            peer.step(now);
        }
        now += TICK;
    }
    // The lagger's logic stops (its network is still serviced, so what it
    // has queued goes out); the others run on as far as its command counts
    // let them (its run-ahead), then wait.
    let hold_until = now + Duration::from_millis(1500);
    while now < hold_until {
        for peer in &mut peers {
            if peer.slot == lagger {
                peer.net.liteupdate(peer.frame, now);
                let _ = peer.net.take_events();
            } else {
                peer.step(now);
            }
        }
        now += TICK;
    }
    assert!(
        peers[leaver].frame > peers[lagger].frame + 3,
        "the lagger is not behind: leaver {} lagger {}",
        peers[leaver].frame,
        peers[lagger].frame
    );

    let left_at = peers[leaver].frame;
    match leave {
        Leave::Quit => peers[leaver].net.quit_game(),
        Leave::Exit => peers[leaver].exit_next = true,
    }
    let pump_until = now + Duration::from_secs(2);
    let target = left_at + 600;
    while peers
        .iter()
        .filter(|p| p.slot != leaver)
        .any(|p| p.frame < target)
        && now < limit
    {
        for peer in &mut peers {
            // The survivors, and a graceful leaver until the game clears.
            if peer.slot != leaver || peer.net.local_status() != NetLocalStatus::Postgame {
                peer.step(now);
            } else if now < pump_until && !peer.net.are_all_queues_empty() {
                peer.net.liteupdate(peer.frame, now);
            }
        }
        now += TICK;
    }
    (peers, left_at)
}

/// The survivors ran past the leave, executed the same commands on every
/// frame, every survivor's command on every frame, and the leaver's
/// commands up to some frame past the leave and none after it.
fn assert_survivors_agree(peers: &[Peer], leaver: usize, left_at: u32) {
    let survivors: Vec<&Peer> = peers.iter().filter(|p| p.slot != leaver).collect();
    for peer in &survivors {
        assert!(
            peer.frame >= left_at + 600,
            "survivor {} stalled at frame {} (left at {left_at})",
            peer.slot,
            peer.frame
        );
    }
    let frames = survivors.iter().map(|p| p.executed.len()).min().unwrap();
    for frame in 0..frames {
        let first = &survivors[0].executed[frame];
        for other in &survivors[1..] {
            assert_eq!(
                first, &other.executed[frame],
                "frame {frame} differs between survivors {} and {} (left at {left_at})",
                survivors[0].slot, other.slot
            );
        }
    }
    // The frames each player issued its executed commands on, in order.
    let issued = |slot: usize| -> Vec<i32> {
        survivors[0].executed[..frames]
            .iter()
            .flatten()
            .filter(|m| m.message_type == MSG_TEST_COMMAND)
            .filter(|m| m.arguments[0] == ReplayArgument::Integer(slot as i32))
            .map(|m| match m.arguments[1] {
                ReplayArgument::Integer(frame) => frame,
                _ => panic!("bad argument"),
            })
            .collect()
    };
    // Every command a player issued ran once, in order, none lost: one per
    // frame from frame 1 on.
    for slot in 0..PEERS {
        let frames = issued(slot);
        let expected: Vec<i32> = (1..=frames.len() as i32).collect();
        assert_eq!(
            frames, expected,
            "slot {slot}'s commands (left at {left_at})"
        );
    }
    // The leaver's last command is the one it issued on the frame it was
    // waiting on when it left.
    assert_eq!(
        issued(leaver).last().copied(),
        Some(left_at as i32),
        "the leaver's last command"
    );
}

#[test]
fn an_abrupt_quit_keeps_the_survivors_in_sync() {
    let (peers, left_at) = play(NetProfile::Enhanced, 1, 2, Leave::Quit);
    assert_survivors_agree(&peers, 1, left_at);
}

#[test]
fn an_abrupt_quit_of_the_packet_router_keeps_the_survivors_in_sync() {
    let (peers, left_at) = play(NetProfile::Enhanced, 0, 2, Leave::Quit);
    assert_survivors_agree(&peers, 0, left_at);
}

#[test]
fn an_abrupt_quit_with_the_router_behind_keeps_the_survivors_in_sync() {
    let (peers, left_at) = play(NetProfile::Enhanced, 2, 0, Leave::Quit);
    assert_survivors_agree(&peers, 2, left_at);
}

/// Retail's own abrupt quit, for the record: the survivor that was behind
/// drops the leaver's last commands, so this fails (run with `--ignored`).
/// The Retail profile keeps that behaviour on purpose; Enhanced fixes it.
#[test]
#[ignore = "retail's abrupt quit desyncs the survivors"]
fn retail_abrupt_quit_desyncs_the_survivors() {
    let (peers, left_at) = play(NetProfile::Retail, 1, 2, Leave::Quit);
    assert_survivors_agree(&peers, 1, left_at);
}

#[test]
fn a_graceful_exit_keeps_the_survivors_in_sync() {
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let (peers, left_at) = play(profile, 1, 2, Leave::Exit);
        assert_survivors_agree(&peers, 1, left_at);
    }
}

#[test]
fn a_graceful_exit_of_the_packet_router_keeps_the_survivors_in_sync() {
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let (peers, left_at) = play(profile, 0, 2, Leave::Exit);
        assert_survivors_agree(&peers, 0, left_at);
    }
}
