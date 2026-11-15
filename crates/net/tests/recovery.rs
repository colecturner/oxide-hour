//! Desync recovery ([`iron_dunes_net::recovery`]) between two networks on
//! loopback, with a fake logic whose whole state is a byte vector, on a
//! fake 1 ms clock:
//!
//! - a divergence injected on one peer is found by the CRC exchange, both
//!   peers freeze at the same barrier, the host's state replaces the
//!   client's, and the CRCs then agree for thousands of frames;
//! - a state of several megabytes crosses a lossy, jittery link with
//!   outages;
//! - the failure paths: a lossy restore (CRC still mismatched), a peer
//!   dying mid-transfer on either side, and a transfer that never starts.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iron_dunes_formats::game_info::{GameInfo, SlotState};
use iron_dunes_formats::replay::ReplayArgument;
use iron_dunes_net::command::GameMessage;
use iron_dunes_net::frame_metrics::NetworkTiming;
use iron_dunes_net::link_sim::{link_filter, LinkSpec};
use iron_dunes_net::network::{Network, MSG_FRAME_TICK, MSG_LOGIC_CRC};
use iron_dunes_net::profile::NetProfile;
use iron_dunes_net::recovery::{
    is_recovery_packet, Recovery, RecoveryConfig, RecoveryEvent, RecoveryFailure, RecoveryRole,
    StateSnapshot,
};
use iron_dunes_net::transport::{Transport, TransportMessage};

const LOCALHOST: u32 = 0x7f00_0001;
const MSG_TEST_COMMAND: i32 = 1001;
/// Frames between logic CRCs.
const CRC_INTERVAL: u32 = 100;
/// The frame (counter value) at which the diverging peer's state is hit.
const DIVERGE_AT: u32 = 300;

fn fnv32(seed: u32, bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32 ^ seed;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// The fake logic: a frame counter and a byte vector that every frame and
/// every command stirs deterministically.
struct FakeLogic {
    frame: u32,
    state: Vec<u8>,
    /// A broken save/load: the restore flips a byte.
    lossy_restore: bool,
}

impl FakeLogic {
    fn new(len: usize) -> Self {
        let state = (0..len).map(|i| (i * 31 + 7) as u8).collect();
        Self {
            frame: 0,
            state,
            lossy_restore: false,
        }
    }

    fn run_frame(&mut self, commands: &[GameMessage]) {
        let n = self.state.len();
        let mut h = u64::from(self.frame).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        for command in commands {
            h = h.wrapping_mul(31) ^ command.message_type as u64;
            h = h.wrapping_mul(31) ^ command.player_index as u64;
            for argument in &command.arguments {
                if let ReplayArgument::Integer(v) = argument {
                    h = h.wrapping_mul(0x100_0000_01b3) ^ (*v as u32 as u64);
                }
            }
        }
        for i in 0..16usize {
            h ^= h >> 29;
            h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let at = (h as usize) % n;
            let from = (at * 7 + i + 1) % n;
            self.state[at] = self.state[at]
                .wrapping_add(self.state[from])
                .wrapping_add(h as u8);
        }
        self.frame += 1;
    }
}

impl StateSnapshot for FakeLogic {
    fn capture(&mut self, frame: u32) -> Vec<u8> {
        assert_eq!(frame, self.frame, "captured at the barrier");
        let mut bytes = self.frame.to_le_bytes().to_vec();
        bytes.extend_from_slice(&self.state);
        bytes
    }

    fn restore(&mut self, frame: u32, bytes: &[u8]) -> io::Result<()> {
        let saved = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        if saved != frame || frame != self.frame {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "wrong frame"));
        }
        self.state = bytes[4..].to_vec();
        if self.lossy_restore {
            self.state[0] ^= 1;
        }
        Ok(())
    }

    fn crc(&self) -> u32 {
        fnv32(self.frame, &self.state)
    }
}

struct Peer {
    slot: usize,
    net: Network,
    logic: FakeLogic,
    recovery: Recovery,
    /// Our CRC waiting to go out: (crc frame, value).
    pending_crc: Option<(u32, u32)>,
    /// Received CRCs by crc frame: (player, value).
    crc_cache: Vec<(u32, Vec<(i32, u32)>)>,
    issued: u32,
    last_issue_frame: u32,
    diverge: bool,
    /// Further frames at which this peer's state is hit.
    diverge_again: Vec<u32>,
    /// Record the state CRC every this many frames.
    record_every: u32,
    /// (frame counter, CRC of the state) as recorded.
    history: Vec<(u32, u32)>,
    /// Execution frames whose CRC comparison failed.
    mismatches: Vec<u32>,
    events: Vec<RecoveryEvent>,
}

impl Peer {
    fn new(slot: usize, state_len: usize, profile: NetProfile, config: RecoveryConfig) -> Self {
        let mut transport = Transport::new();
        transport.init(LOCALHOST, 0).expect("bind loopback");
        let port = transport.local_port().expect("bound port");
        let mut net = Network::with_profile(NetworkTiming::RETAIL, profile);
        net.set_local_address(LOCALHOST, port);
        net.attach_transport(transport);
        for s in 0..2 {
            net.set_slot_player_index(s, Some(s as i32 + 1));
        }
        Self {
            slot,
            net,
            logic: FakeLogic::new(state_len),
            recovery: Recovery::new(config),
            pending_crc: None,
            crc_cache: Vec::new(),
            issued: 0,
            last_issue_frame: u32::MAX,
            diverge: false,
            diverge_again: Vec::new(),
            record_every: 1,
            history: Vec::new(),
            mismatches: Vec::new(),
            events: Vec::new(),
        }
    }

    fn port(&self) -> u16 {
        self.net
            .connection_manager()
            .transport()
            .and_then(Transport::local_port)
            .expect("port")
    }

    fn frame(&self) -> u32 {
        self.logic.frame
    }

    fn step(&mut self, now: u64) {
        let t = Duration::from_millis(now);
        if self.recovery.is_frozen() {
            self.net.liteupdate(self.logic.frame, t);
            self.recovery.poll(&mut self.net, &mut self.logic, now);
            self.events.extend(self.recovery.take_events());
            return;
        }
        let mut local = Vec::new();
        if let Some((crc_frame, value)) = self.pending_crc.take() {
            let mut msg = GameMessage::new(MSG_LOGIC_CRC);
            msg.arguments.push(ReplayArgument::Integer(value as i32));
            msg.arguments
                .push(ReplayArgument::Integer(crc_frame as i32));
            local.push(msg);
        }
        local.push(GameMessage::new(MSG_FRAME_TICK));
        let frame = self.logic.frame;
        let every = 3 + self.slot as u32;
        if frame >= 1 && frame.is_multiple_of(every) && self.last_issue_frame != frame {
            self.last_issue_frame = frame;
            let mut msg = GameMessage::new(MSG_TEST_COMMAND);
            msg.arguments
                .push(ReplayArgument::Integer(self.slot as i32));
            msg.arguments
                .push(ReplayArgument::Integer(self.issued as i32));
            local.push(msg);
            self.issued += 1;
        }
        self.net.update(frame, &mut local, t);
        self.recovery.poll(&mut self.net, &mut self.logic, now);
        self.events.extend(self.recovery.take_events());
        if !self.net.is_frame_data_ready() {
            return;
        }
        let commands = self.net.take_frame_commands();
        let executing = self.logic.frame;
        // `GameLogic::processCommandList`: cache the CRCs, compare once
        // every player's CRC for a frame is in.
        let mut mismatch = false;
        for command in commands.iter().filter(|c| c.message_type == MSG_LOGIC_CRC) {
            let (ReplayArgument::Integer(value), ReplayArgument::Integer(crc_frame)) =
                (&command.arguments[0], &command.arguments[1])
            else {
                panic!("bad CRC message");
            };
            let crc_frame = *crc_frame as u32;
            let index = match self.crc_cache.iter().position(|(f, _)| *f == crc_frame) {
                Some(index) => index,
                None => {
                    self.crc_cache.push((crc_frame, Vec::new()));
                    self.crc_cache.len() - 1
                }
            };
            let entry = &mut self.crc_cache[index].1;
            entry.push((command.player_index, *value as u32));
            if entry.len() == 2 {
                if entry[0].1 != entry[1].1 && self.recovery.crc_check_armed(executing) {
                    mismatch = true;
                }
                self.crc_cache.remove(index);
            }
        }
        self.logic.run_frame(&commands);
        if (self.diverge && self.logic.frame == DIVERGE_AT)
            || self.diverge_again.contains(&self.logic.frame)
        {
            let at = self.logic.state.len() / 3;
            self.logic.state[at] ^= 0x5a;
        }
        if self.logic.frame.is_multiple_of(CRC_INTERVAL) {
            self.pending_crc = Some((self.logic.frame, self.logic.crc()));
        }
        if self.logic.frame.is_multiple_of(self.record_every) {
            self.history.push((self.logic.frame, self.logic.crc()));
        }
        if mismatch {
            self.mismatches.push(executing);
            // Every peer compares on the same frame: freeze before the next.
            self.recovery.begin(&self.net, self.logic.frame, now);
            self.events.extend(self.recovery.take_events());
        }
    }

    fn done_frame(&self) -> Option<u32> {
        self.events.iter().find_map(|e| match e {
            RecoveryEvent::Done { frame, .. } => Some(*frame),
            _ => None,
        })
    }

    fn failures(&self) -> Vec<RecoveryFailure> {
        self.events
            .iter()
            .filter_map(|e| match e {
                RecoveryEvent::Failed { failure, .. } => Some(*failure),
                _ => None,
            })
            .collect()
    }

    fn progress_seen(&self) -> bool {
        self.events
            .iter()
            .any(|e| matches!(e, RecoveryEvent::Progress { chunks, total, .. } if *chunks > 0 && chunks < total))
    }
}

struct Setup {
    profile: NetProfile,
    state_len: usize,
    diverging_slot: usize,
    link: Option<LinkSpec>,
    config: RecoveryConfig,
    record_every: u32,
    lossy_restore: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            profile: NetProfile::Enhanced,
            state_len: 64 * 1024,
            diverging_slot: 1,
            link: None,
            config: RecoveryConfig::default(),
            record_every: 1,
            lossy_restore: false,
        }
    }
}

struct Game {
    peers: [Option<Peer>; 2],
    clock: Arc<AtomicU64>,
    now: u64,
}

impl Game {
    fn new(setup: &Setup) -> Self {
        let mut a = Peer::new(0, setup.state_len, setup.profile, setup.config);
        let mut b = Peer::new(1, setup.state_len, setup.profile, setup.config);
        let mut info = GameInfo::default();
        for (slot, port) in [a.port(), b.port()].into_iter().enumerate() {
            let s = &mut info.slots[slot];
            s.state = SlotState::Player;
            s.name = format!("Player{slot}").encode_utf16().collect();
            s.ip = LOCALHOST;
            s.port = port;
        }
        a.net.parse_user_list(&info, 0);
        b.net.parse_user_list(&info, 1);
        let clock = Arc::new(AtomicU64::new(0));
        for (seed, peer) in [&mut a, &mut b].into_iter().enumerate() {
            peer.record_every = setup.record_every;
            if let Some(spec) = setup.link {
                let c = clock.clone();
                peer.net.set_incoming_filter(Some(link_filter(
                    spec,
                    Arc::new(move || c.load(Ordering::Relaxed)),
                    0x5eed + seed as u64,
                )));
            }
        }
        [&mut a, &mut b][setup.diverging_slot].diverge = true;
        b.logic.lossy_restore = setup.lossy_restore;
        Self {
            peers: [Some(a), Some(b)],
            clock,
            now: 10_000,
        }
    }

    fn tick(&mut self) {
        self.clock.store(self.now, Ordering::Relaxed);
        for peer in self.peers.iter_mut().flatten() {
            peer.step(self.now);
        }
        self.now += 1;
    }

    /// Ticks until `done` or the fake-time limit; true when `done`.
    fn run_until(&mut self, limit_ms: u64, mut done: impl FnMut(&Game) -> bool) -> bool {
        let end = self.now + limit_ms;
        while self.now < end {
            if done(self) {
                return true;
            }
            self.tick();
        }
        done(self)
    }

    fn peer(&self, slot: usize) -> &Peer {
        self.peers[slot].as_ref().expect("alive")
    }
}

/// Both peers' recorded CRCs agree on every frame both recorded from
/// `from` on; returns how many were compared.
fn assert_histories_agree(a: &Peer, b: &Peer, from: u32) -> usize {
    let theirs: std::collections::HashMap<u32, u32> = b.history.iter().copied().collect();
    let mut compared = 0;
    for &(frame, crc) in a.history.iter().filter(|(f, _)| *f >= from) {
        if let Some(&other) = theirs.get(&frame) {
            assert_eq!(crc, other, "state differs after frame {frame}");
            compared += 1;
        }
    }
    compared
}

/// The happy path: one divergence, one recovery, then 2000+ frames in
/// agreement. Returns the barrier frame.
fn recover_and_play_on(setup: &Setup, frames_after: u32) -> u32 {
    let mut game = Game::new(setup);
    let recovered = game.run_until(120_000, |g| {
        g.peer(0).done_frame().is_some() && g.peer(1).done_frame().is_some()
    });
    let (a, b) = (game.peer(0), game.peer(1));
    assert!(
        recovered,
        "no recovery: frames {} {}, events {:?} / {:?}",
        a.frame(),
        b.frame(),
        a.events,
        b.events
    );
    let barrier = a.done_frame().unwrap();
    assert_eq!(b.done_frame(), Some(barrier), "same barrier on both");
    assert_eq!(a.mismatches.len(), 1, "{:?}", a.mismatches);
    assert_eq!(b.mismatches, a.mismatches, "same detection frame");
    assert_eq!(barrier, a.mismatches[0] + 1);
    assert!(a.events.contains(&RecoveryEvent::Started {
        frame: barrier,
        role: RecoveryRole::Host
    }));
    assert!(b.events.contains(&RecoveryEvent::Started {
        frame: barrier,
        role: RecoveryRole::Client
    }));
    assert!(b.progress_seen() || setup.state_len < 50 * 1024);

    let target = barrier + frames_after;
    let ran = game.run_until(frames_after as u64 * 80 + 60_000, |g| {
        g.peer(0).frame() >= target && g.peer(1).frame() >= target
    });
    let (a, b) = (game.peer(0), game.peer(1));
    assert!(ran, "stalled after recovery at {} {}", a.frame(), b.frame());
    assert_eq!(a.mismatches.len(), 1, "no desync after recovery");
    assert_eq!(b.mismatches.len(), 1, "no desync after recovery");
    assert!(a.failures().is_empty() && b.failures().is_empty());
    let compared = assert_histories_agree(a, b, barrier + 1);
    assert!(
        compared as u32 >= frames_after / setup.record_every,
        "{compared}"
    );
    // Before the barrier the diverged peer really was different.
    let before = a
        .history
        .iter()
        .zip(&b.history)
        .filter(|((fa, ca), (fb, cb))| fa == fb && *fa >= DIVERGE_AT && *fa <= barrier && ca != cb)
        .count();
    assert!(before > 0, "the divergence showed before the barrier");
    eprintln!(
        "{:?} {} bytes, diverged slot {}: barrier {barrier}, then {} and {} frames, {compared} CRCs agree",
        setup.profile,
        setup.state_len,
        setup.diverging_slot,
        a.frame(),
        b.frame()
    );
    barrier
}

#[test]
fn a_diverged_client_takes_the_hosts_state_and_stays_in_step() {
    for profile in [NetProfile::Enhanced, NetProfile::Retail] {
        recover_and_play_on(
            &Setup {
                profile,
                ..Setup::default()
            },
            2100,
        );
    }
}

#[test]
fn a_diverged_host_overwrites_the_client_and_both_stay_in_step() {
    recover_and_play_on(
        &Setup {
            diverging_slot: 0,
            ..Setup::default()
        },
        2100,
    );
}

#[test]
fn a_four_megabyte_state_crosses_a_lossy_link() {
    recover_and_play_on(
        &Setup {
            state_len: 4 << 20,
            link: Some(LinkSpec {
                delay_ms: 10,
                jitter_ms: 15,
                loss_permille: 50,
                outage: Some((1500, 120)),
                bursts: None,
                ..LinkSpec::clean(0)
            }),
            record_every: CRC_INTERVAL,
            ..Setup::default()
        },
        2100,
    );
}

#[test]
fn a_lossy_restore_is_reported_and_the_game_goes_on_until_recovery_gives_up() {
    let setup = Setup {
        lossy_restore: true,
        ..Setup::default()
    };
    let mut game = Game::new(&setup);
    let gave_up = game.run_until(400_000, |g| {
        g.peer(0).recovery.gave_up() && g.peer(1).recovery.gave_up()
    });
    let (a, b) = (game.peer(0), game.peer(1));
    assert!(gave_up, "{:?} / {:?}", a.events, b.events);
    let attempts = RecoveryConfig::default().max_attempts as usize;
    for peer in [a, b] {
        let failures = peer.failures();
        assert_eq!(failures.len(), attempts, "{:?}", peer.events);
        for failure in failures {
            assert!(
                matches!(failure, RecoveryFailure::RestoredCrcMismatch { expected, got } if expected != got),
                "{failure:?}"
            );
        }
        assert!(peer.done_frame().is_none());
        assert!(!peer.recovery.is_frozen());
        assert!(peer.events.contains(&RecoveryEvent::GaveUp));
    }
    // Both peers saw the same desyncs and kept playing.
    assert_eq!(a.mismatches, b.mismatches);
    assert!(a.mismatches.len() > attempts);
    let last = *a.mismatches.last().unwrap();
    assert!(game.run_until(30_000, |g| g.peer(0).frame() > last + 300
        && g.peer(1).frame() > last + 300));
}

/// A peer dies while the state is on its way: the other gives up after
/// the stall timeout and plays on.
fn peer_dies_mid_transfer(dead: usize) {
    let config = RecoveryConfig {
        window: 8,
        burst: 4,
        stall_timeout_ms: 3000,
        ..RecoveryConfig::default()
    };
    let setup = Setup {
        state_len: 2 << 20,
        config,
        record_every: CRC_INTERVAL,
        ..Setup::default()
    };
    let mut game = Game::new(&setup);
    // Wait until the client has some of the state but not all.
    let midway = game.run_until(120_000, |g| g.peer(1).progress_seen());
    assert!(midway, "{:?}", game.peer(1).events);
    assert!(game.peer(0).recovery.is_frozen() && game.peer(1).recovery.is_frozen());
    game.peers[dead] = None;
    let survivor = 1 - dead;
    let died_at = game.now;
    let gave_up = game.run_until(10_000, |g| !g.peer(survivor).recovery.is_frozen());
    let s = game.peer(survivor);
    assert!(gave_up, "still frozen: {:?}", s.events);
    let failures = s.failures();
    assert_eq!(failures.len(), 1, "{:?}", s.events);
    assert!(
        matches!(
            failures[0],
            RecoveryFailure::Timeout | RecoveryFailure::PeerLost { .. }
        ),
        "{failures:?}"
    );
    assert!(
        game.now - died_at <= 3000 + 200,
        "{} ms",
        game.now - died_at
    );
    assert!(s.done_frame().is_none());
}

#[test]
fn the_host_dies_mid_transfer() {
    peer_dies_mid_transfer(0);
}

#[test]
fn the_client_dies_mid_transfer() {
    peer_dies_mid_transfer(1);
}

/// The client never hears the host (every recovery packet to it is lost):
/// both sides time out, unfreeze and play on diverged.
#[test]
fn a_transfer_that_never_starts_times_out_on_both_sides() {
    let config = RecoveryConfig {
        stall_timeout_ms: 2000,
        max_attempts: 1,
        ..RecoveryConfig::default()
    };
    let setup = Setup {
        config,
        ..Setup::default()
    };
    let mut game = Game::new(&setup);
    let b = game.peers[1].as_mut().unwrap();
    b.net
        .set_incoming_filter(Some(Box::new(|incoming: Vec<TransportMessage>| {
            incoming
                .into_iter()
                .filter(|m| !is_recovery_packet(&m.data))
                .collect()
        })));
    let failed = game.run_until(120_000, |g| {
        !g.peer(0).failures().is_empty() && !g.peer(1).failures().is_empty()
    });
    let (a, b) = (game.peer(0), game.peer(1));
    assert!(failed, "{:?} / {:?}", a.events, b.events);
    assert_eq!(a.failures(), vec![RecoveryFailure::Timeout]);
    assert_eq!(b.failures(), vec![RecoveryFailure::Timeout]);
    let frame = a.frame().max(b.frame());
    assert!(game.run_until(30_000, |g| g.peer(0).frame() > frame + 300
        && g.peer(1).frame() > frame + 300));
    // max_attempts is 1: the next desync gives up instead of freezing.
    assert!(game.peer(0).recovery.gave_up() || game.peer(0).mismatches.len() == 1);
}

/// More desyncs than `max_attempts`, on either peer: each one recovers,
/// because only failures in a row count towards giving up.
#[test]
fn every_one_of_many_desyncs_recovers() {
    let setup = Setup::default();
    let mut game = Game::new(&setup);
    game.peers[1].as_mut().unwrap().diverge_again = vec![1100, 2700];
    game.peers[0].as_mut().unwrap().diverge_again = vec![1900];
    let dones = |p: &Peer| {
        p.events
            .iter()
            .filter(|e| matches!(e, RecoveryEvent::Done { .. }))
            .count()
    };
    let all = game.run_until(400_000, |g| dones(g.peer(0)) == 4 && dones(g.peer(1)) == 4);
    let (a, b) = (game.peer(0), game.peer(1));
    assert!(all, "{:?} / {:?}", a.events, b.events);
    assert!(a.failures().is_empty() && b.failures().is_empty());
    assert!(!a.recovery.gave_up() && !b.recovery.gave_up());
    assert_eq!(a.mismatches, b.mismatches);
    assert_eq!(a.mismatches.len(), 4);
    let last = *a.mismatches.last().unwrap() + 1;
    assert!(game.run_until(60_000, |g| g.peer(0).frame() > last + 600
        && g.peer(1).frame() > last + 600));
    let (a, b) = (game.peer(0), game.peer(1));
    assert_eq!(a.mismatches.len(), 4, "no desync after the last recovery");
    assert!(assert_histories_agree(a, b, last + 1) >= 600);
}
