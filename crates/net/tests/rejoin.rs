//! Reconnect at the network layer, with a fake logic on a fake 1 ms clock:
//!
//! - a peer whose network drops for 20 s comes back by itself (retail's
//!   resends; the 60 s disconnect timeout never fires);
//! - a peer whose process dies is replaced by a new process that rejoins
//!   ([`Network::begin_rejoin`], [`Network::resume_at`],
//!   [`Network::finish_rejoin`]) and both then execute identical commands
//!   for thousands more frames, whichever slot died and under either
//!   profile.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use oxide_hour_formats::game_info::{GameInfo, SlotState};
use oxide_hour_formats::replay::ReplayArgument;
use oxide_hour_net::command::GameMessage;
use oxide_hour_net::connection_manager::NetEvent;
use oxide_hour_net::frame_metrics::NetworkTiming;
use oxide_hour_net::network::{Network, MSG_FRAME_TICK};
use oxide_hour_net::profile::NetProfile;
use oxide_hour_net::transport::{Transport, TransportMessage};

const LOCALHOST: u32 = 0x7f00_0001;
const MSG_TEST_COMMAND: i32 = 1001;

struct Peer {
    slot: usize,
    net: Network,
    frame: u32,
    executed: Vec<Vec<GameMessage>>,
    issued: u32,
    last_issue_frame: u32,
    screens: u32,
}

impl Peer {
    fn new(slot: usize, port: u16, profile: NetProfile) -> (Self, u16) {
        Self::with_timing(slot, port, profile, NetworkTiming::RETAIL)
    }

    fn with_timing(
        slot: usize,
        port: u16,
        profile: NetProfile,
        timing: NetworkTiming,
    ) -> (Self, u16) {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, port).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::with_profile(timing, profile);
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
                screens: 0,
            },
            port,
        )
    }

    fn step(&mut self, now_ms: u64) {
        let mut local = vec![GameMessage::new(MSG_FRAME_TICK)];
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
        if self.net.is_frame_data_ready() {
            self.executed.push(self.net.take_frame_commands());
            self.frame += 1;
        }
        for event in self.net.take_events() {
            if event == NetEvent::DisconnectScreenOn {
                self.screens += 1;
            }
        }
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

fn assert_same(a: &Peer, b: &Peer, min_frames: usize) {
    let frames = a.executed.len().min(b.executed.len());
    assert!(frames >= min_frames, "only {frames} frames ran");
    for frame in 0..frames {
        assert_eq!(
            a.executed[frame], b.executed[frame],
            "frame {frame} commands differ"
        );
    }
}

/// Each slot's command indices in execution order: no gaps, no repeats.
fn assert_commands_contiguous(peer: &Peer) {
    for slot in 0..2 {
        let seen: Vec<i32> = peer
            .executed
            .iter()
            .flatten()
            .filter(|m| m.arguments.first() == Some(&ReplayArgument::Integer(slot)))
            .map(|m| match m.arguments[1] {
                ReplayArgument::Integer(i) => i,
                _ => panic!("bad argument"),
            })
            .collect();
        let expected: Vec<i32> = (0..seen.len() as i32).collect();
        assert_eq!(seen, expected, "slot {slot} commands");
    }
}

#[test]
fn a_twenty_second_network_drop_recovers_by_itself() {
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let (mut a, port_a) = Peer::new(0, 0, profile);
        let (mut b, port_b) = Peer::new(1, 0, profile);
        let info = two_player_game([port_a, port_b]);
        a.net.parse_user_list(&info, 0);
        b.net.parse_user_list(&info, 1);
        let clock = Arc::new(AtomicU64::new(0));
        for peer in [&mut a, &mut b] {
            let clock = clock.clone();
            peer.net
                .set_incoming_filter(Some(Box::new(move |incoming: Vec<TransportMessage>| {
                    let now = clock.load(Ordering::Relaxed);
                    if (40_000..60_000).contains(&now) {
                        Vec::new()
                    } else {
                        incoming
                    }
                })));
        }
        for now in 10_000..160_000u64 {
            clock.store(now, Ordering::Relaxed);
            a.step(now);
            b.step(now);
        }
        eprintln!(
            "{profile:?}: {} and {} frames, screens {} {}",
            a.frame, b.frame, a.screens, b.screens
        );
        assert!(a.screens >= 1, "the disconnect screen came up");
        // 150 s at 30 fps less the 20 s drop and the resend catch-up.
        assert!(a.frame > 3500, "{}", a.frame);
        assert!(a.net.is_player_connected(1) && b.net.is_player_connected(0));
        assert_same(&a, &b, 3500);
        assert_commands_contiguous(&a);
    }
}

/// Peer `dead` (0 or 1) dies at fake second 40; a new process takes its
/// address 3 s later and rejoins.
fn kill_and_rejoin(profile: NetProfile, dead: usize) {
    let (mut a, port_a) = Peer::new(0, 0, profile);
    let (mut b, port_b) = Peer::new(1, 0, profile);
    let info = two_player_game([port_a, port_b]);
    a.net.parse_user_list(&info, 0);
    b.net.parse_user_list(&info, 1);
    let mut peers = [Some(a), Some(b)];
    let ports = [port_a, port_b];
    let survivor = 1 - dead;
    let mut now = 10_000u64;
    while now < 40_000 {
        for peer in peers.iter_mut().flatten() {
            peer.step(now);
        }
        now += 1;
    }
    let died_at = peers[dead].as_ref().unwrap().frame;
    // The process dies: its socket closes, nothing is said.
    peers[dead] = None;
    while now < 43_000 {
        peers[survivor].as_mut().unwrap().step(now);
        now += 1;
    }

    // The survivor holds the game at the frame it is stuck on.
    let s = peers[survivor].as_mut().unwrap();
    let point = s
        .net
        .begin_rejoin(dead as u32, s.frame)
        .expect("rejoin point");
    assert_eq!(point.frame, s.frame);
    let log: Vec<Vec<GameMessage>> = s.executed.clone();
    assert!(point.frame as usize == log.len());

    // The new process: same address, re-simulates from the log, resumes.
    let (mut r, _) = Peer::new(dead, ports[dead], profile);
    r.net.parse_user_list(&info, dead);
    r.executed = log;
    r.frame = point.frame;
    r.issued = r
        .executed
        .iter()
        .flatten()
        .filter(|m| m.arguments.first() == Some(&ReplayArgument::Integer(dead as i32)))
        .count() as u32;
    r.net.resume_at(point);
    peers[dead] = Some(r);
    peers[survivor].as_mut().unwrap().net.finish_rejoin();

    let end = now + 120_000;
    while now < end {
        for peer in peers.iter_mut().flatten() {
            peer.step(now);
        }
        now += 1;
    }
    let [Some(a), Some(b)] = &peers else {
        unreachable!()
    };
    eprintln!(
        "{profile:?} slot {dead} died at {died_at}, rejoined at {}; now {} and {}",
        point.frame, a.frame, b.frame
    );
    assert!(a.frame >= point.frame + 3000, "{}", a.frame);
    assert_same(a, b, point.frame as usize + 3000);
    assert_commands_contiguous(a);
    for peer in [a, b] {
        assert!(peer.net.is_player_connected(0) && peer.net.is_player_connected(1));
    }
}

#[test]
fn a_dead_non_router_process_rejoins() {
    kill_and_rejoin(NetProfile::Retail, 1);
    kill_and_rejoin(NetProfile::Enhanced, 1);
}

#[test]
fn a_dead_packet_router_process_rejoins() {
    kill_and_rejoin(NetProfile::Retail, 0);
    kill_and_rejoin(NetProfile::Enhanced, 0);
}

/// A peer that goes silent brings up the survivor's disconnect screen
/// `NetworkDisconnectTime` after the survivor's last frame, under either
/// profile and with the timeouts scaled for a faster clock (as the viewer's
/// `--lan-speed` scales them).
#[test]
fn the_disconnect_screen_comes_up_on_time() {
    for scale in [1u64, 4] {
        for profile in [NetProfile::Retail, NetProfile::Enhanced] {
            let timing = NetworkTiming {
                disconnect_time: NetworkTiming::RETAIL.disconnect_time * scale as i32,
                player_timeout_time: NetworkTiming::RETAIL.player_timeout_time * scale as i32,
                disconnect_screen_notify_time: NetworkTiming::RETAIL.disconnect_screen_notify_time
                    * scale as i32,
                ..NetworkTiming::RETAIL
            };
            let (mut a, port_a) = Peer::with_timing(0, 0, profile, timing);
            let (mut b, port_b) = Peer::with_timing(1, 0, profile, timing);
            let info = two_player_game([port_a, port_b]);
            a.net.parse_user_list(&info, 0);
            b.net.parse_user_list(&info, 1);
            let mut now = 10_000u64;
            while now < 30_000 {
                a.step(now);
                b.step(now);
                now += 1;
            }
            drop(b);
            let mut last_frame_at = now;
            let mut frame = a.frame;
            let mut screen_at = None;
            while now < 30_000 + 10_000 * scale {
                a.step(now);
                if a.frame != frame {
                    frame = a.frame;
                    last_frame_at = now;
                }
                if a.screens > 0 && screen_at.is_none() {
                    screen_at = Some(now);
                }
                now += 1;
            }
            let screen_at = screen_at.unwrap_or_else(|| panic!("{profile:?} x{scale}: no screen"));
            let after = screen_at - last_frame_at;
            eprintln!("{profile:?} x{scale}: screen {after} ms after the last frame");
            // Retail's `NetworkDisconnectTime`; the enhanced profile shows
            // the screen sooner.
            let expected = match profile {
                NetProfile::Retail => 5000 * scale,
                NetProfile::Enhanced => {
                    5000 * scale * oxide_hour_net::profile::ENHANCED_DISCONNECT_TIME_PERCENT as u64
                        / 100
                }
            };
            assert!(
                (expected..expected + 100).contains(&after),
                "{profile:?} x{scale}: {after} ms"
            );
        }
    }
}

/// Two retail peers play, then `b`'s process dies for good. Returns the
/// survivor, the clock when `b` died, and the clock now.
fn survivor_of_a_dead_peer() -> (Peer, u64) {
    let (mut a, port_a) = Peer::new(0, 0, NetProfile::Retail);
    let (mut b, port_b) = Peer::new(1, 0, NetProfile::Retail);
    let info = two_player_game([port_a, port_b]);
    a.net.parse_user_list(&info, 0);
    b.net.parse_user_list(&info, 1);
    let mut now = 10_000u64;
    while now < 20_000 {
        a.step(now);
        b.step(now);
        now += 1;
    }
    drop(b);
    (a, now)
}

/// Steps `a` from `now` until it removes slot 1 or `until`; returns the
/// clock at the removal and when the disconnect screen last came up.
fn step_until_removed(a: &mut Peer, mut now: u64, until: u64) -> Option<(u64, Option<u64>)> {
    let mut screen_at = None;
    while now < until {
        a.net.update(
            a.frame,
            &mut vec![GameMessage::new(MSG_FRAME_TICK)],
            Duration::from_millis(now),
        );
        if a.net.is_frame_data_ready() {
            a.executed.push(a.net.take_frame_commands());
            a.frame += 1;
        }
        for event in a.net.take_events() {
            if event == NetEvent::DisconnectScreenOn {
                a.screens += 1;
                screen_at = Some(now);
            }
            if event == (NetEvent::SlotDisconnected { slot: 1 }) {
                return Some((now, screen_at));
            }
        }
        now += 1;
    }
    None
}

/// `DisconnectManager::updateDisconnectStatus`: a peer that never comes
/// back is dropped `NetworkPlayerTimeoutTime` (60 s) after the screen came
/// up (`turnOnScreen` resets every player's timeout), and the survivor's
/// game goes on without it.
#[test]
fn a_dead_peer_times_out_after_the_player_timeout_and_the_game_goes_on() {
    let (mut a, died) = survivor_of_a_dead_peer();
    let (removed, screen_at) =
        step_until_removed(&mut a, died, died + 80_000).expect("never timed out");
    assert_eq!(a.screens, 1);
    let screen_at = screen_at.expect("no disconnect screen");
    // The screen comes up 5 s after the survivor's last frame (the frames
    // already run ahead still run after the death)...
    assert!(
        (5_000..6_000).contains(&(screen_at - died)),
        "screen {} ms after the death",
        screen_at - died
    );
    // ...and the 60 s timeout runs from the screen.
    let after = removed - screen_at;
    assert!(
        (60_000..60_050).contains(&after),
        "removed {after} ms after the screen"
    );
    let frame = a.frame;
    let mut now = removed + 1;
    while now < removed + 2_000 {
        a.step(now);
        now += 1;
    }
    assert!(a.frame > frame + 30, "the survivor stopped at {}", a.frame);
}

/// `voteForPlayerDisconnect`: with two players the survivor's own vote is
/// every vote needed (`getNumPlayers() - 1`), so the dead peer goes at once
/// rather than after the timeout.
#[test]
fn a_vote_drops_a_dead_peer_before_its_timeout() {
    let (mut a, died) = survivor_of_a_dead_peer();
    // Wait for the screen, then vote for menu position 0 (slot 1).
    let mut now = died;
    while a.screens == 0 && now < died + 10_000 {
        a.step(now);
        now += 1;
    }
    assert_eq!(a.screens, 1, "no disconnect screen");
    a.net.vote_for_player_disconnect(0);
    let (removed, _) =
        step_until_removed(&mut a, now, now + 5_000).expect("the vote dropped no one");
    assert!(
        removed - died < 10_000,
        "removed {} ms after the death",
        removed - died
    );
}
