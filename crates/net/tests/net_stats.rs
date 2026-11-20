//! `Network::stats` after a short two-peer game over loopback UDP (the
//! peers of `lockstep.rs`, on a fake clock): both see each other connected
//! with a measured latency, the run-ahead and frame rate the packet router
//! set, and no stall while nothing is lost.

use std::time::Duration;

use oxide_hour_formats::game_info::{GameInfo, SlotState};
use oxide_hour_net::command::NetLocalStatus;
use oxide_hour_net::network::{Network, MSG_FRAME_TICK};
use oxide_hour_net::profile::NetProfile;
use oxide_hour_net::stats::StallMeter;
use oxide_hour_net::transport::Transport;

const LOCALHOST: u32 = 0x7f00_0001;

struct Peer {
    net: Network,
    frame: u32,
    stalls: StallMeter,
}

impl Peer {
    fn new(profile: NetProfile) -> (Self, u16) {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, 0).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::with_profile(Default::default(), profile);
        net.set_local_address(LOCALHOST, port);
        net.attach_transport(transport);
        for s in 0..2 {
            net.set_slot_player_index(s, Some(s as i32 + 1));
        }
        let peer = Self {
            net,
            frame: 0,
            stalls: StallMeter::new(),
        };
        (peer, port)
    }

    fn step(&mut self, now: Duration) {
        let mut local = vec![oxide_hour_net::command::GameMessage::new(MSG_FRAME_TICK)];
        self.net.update(self.frame, &mut local, now);
        if self.net.is_frame_data_ready() {
            let _ = self.net.take_frame_commands();
            self.frame += 1;
        }
        let _ = self.net.take_events();
        self.stalls.observe(self.net.stats().waiting_ms);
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

fn run(profile: NetProfile) -> [Peer; 2] {
    let (mut a, port_a) = Peer::new(profile);
    let (mut b, port_b) = Peer::new(profile);
    let info = two_player_game([port_a, port_b]);
    a.net.parse_user_list(&info, 0);
    b.net.parse_user_list(&info, 1);
    let start = Duration::from_secs(10);
    let mut now = start;
    // Twelve fake seconds: two run-ahead updates (every five).
    while now < start + Duration::from_secs(12) {
        a.net.set_display_fps(30.0);
        b.net.set_display_fps(30.0);
        a.step(now);
        b.step(now);
        now += Duration::from_millis(1);
    }
    [a, b]
}

#[test]
fn stats_report_a_two_peer_game() {
    for profile in [NetProfile::Retail, NetProfile::Enhanced] {
        let peers = run(profile);
        for (local, peer) in peers.iter().enumerate() {
            let stats = peer.net.stats();
            let other = 1 - local;
            assert!(peer.frame > 250, "{profile:?}: only {} frames", peer.frame);
            assert_eq!(stats.profile, profile);
            assert_eq!(stats.local_status, NetLocalStatus::Ingame);
            assert_eq!(stats.local_slot, local as u32);
            assert_eq!(stats.packet_router_slot, 0);
            assert_eq!(stats.logic_frame, peer.frame);
            // The router's update replaced the starting run-ahead of 30
            // with one for a loopback link.
            assert!(
                (1..30).contains(&stats.run_ahead),
                "{profile:?}: run-ahead {}",
                stats.run_ahead
            );
            assert_eq!(stats.frame_rate, 30);
            assert_eq!(stats.average_fps, 30);
            assert!((0.0..0.2).contains(&stats.frame_latency_s));
            assert!(stats.waiting_ms < 100, "waiting {}", stats.waiting_ms);
            assert!(!stats.disconnect_screen);
            assert_eq!(peer.stalls.stalls(), 0, "{profile:?}: {:?}", peer.stalls);

            assert_eq!(stats.peers.len(), 2, "{:?}", stats.peers);
            let me = &stats.peers[local];
            assert!(me.local && me.connected);
            assert_eq!(me.slot, local as u32);
            assert_eq!(me.ack_latency_ms, None);
            let them = &stats.peers[other];
            assert!(!them.local && them.connected);
            assert_eq!(them.name, format!("Player{other}"));
            let latency = them.ack_latency_ms.expect("a connection");
            assert!((0.0..200.0).contains(&latency), "ack latency {latency}");
            assert_eq!(them.resends, 0);
            assert_eq!(them.round_trip_ms.is_some(), profile.is_enhanced());
            if local == 0 {
                // The packet router hears everyone's metrics.
                assert_eq!(them.fps, 30);
            }
        }
    }
}
