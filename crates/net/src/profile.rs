//! The network profile a game runs with, and the capability flags port
//! peers advertise to agree on it.
//!
//! [`NetProfile::Retail`] is retail 1.04's GameNetwork, byte for byte and
//! timer for timer. [`NetProfile::Enhanced`] keeps the same packets, the
//! same commands and the same frame each command executes on (so the logic
//! sees exactly what it would under retail), and only changes *when* things
//! are sent and how the frame clock is paced:
//!
//! - **Frame grouping** is capped at [`ENHANCED_MAX_FRAME_GROUPING_MS`]:
//!   retail holds packets back for half the run-ahead's duration (83 to
//!   166 ms at the usual run-ahead), which every command, count and ack
//!   then waits out on top of the network's own latency.
//! - **Adaptive resend**: an unacked command is resent after a TCP-style
//!   retransmission timeout from the measured ack round trip
//!   (`srtt + 4 * rttvar` plus the peer's grouping), clamped to
//!   [`ENHANCED_MIN_RETRY_MS`]..retail's 2000 ms, instead of always 2 s.
//! - **Redundant resend** (forward error correction by repetition): whenever
//!   a connection sends anyway (something new or something past its
//!   timeout), every unacked command sent more than
//!   [`ENHANCED_REDUNDANT_AFTER_MS`] ago goes out again with it, so one
//!   lost packet costs one send interval instead of a resend timeout.
//!   Duplicates are harmless on the wire: every receiver (retail too)
//!   drops a command it already holds (`NetCommandList::isEqualCommandMsg`),
//!   and stale ones fall to the execution-frame check.
//! - **Run-ahead** from the round trip that recurs, not retail's average
//!   plus 10 %: each peer reports the third largest of its last ten
//!   seconds' largest end-to-end frame-info round trips (to every other
//!   player through the router and back), leaving out those that span its
//!   own stall, the start and outages (`FrameMetrics::enhanced_latency`),
//!   so a hiccup or a dropout does not raise everyone's input delay. The
//!   router takes twice the largest in place of retail's sum of the two
//!   largest, raises the run-ahead at once and lowers it one frame per
//!   update ([`enhanced_run_ahead`]); on a short round trip its safety
//!   allowance shrinks with it, down to [`ENHANCED_MIN_RUN_AHEAD`]. It is still announced with retail's
//!   frame-synchronised `RUNAHEAD` command, so every peer switches on the
//!   same frame.
//! - **Pacing** slows the frame clock smoothly as the arrival cushion
//!   shrinks ([`EnhancedPacer`]) instead of retail's single 10 % step, so
//!   a late packet costs a slower second rather than a hard stall, and
//!   only by how far this peer runs ahead of the others: lateness past
//!   what the last 30 s show the network gives. A cushion that is short
//!   for every peer alike is network delay, which the run-ahead answers;
//!   slowing everyone for it only costs frames.
//! - **Abrupt quit** (`quitGame`, the disconnect screen's quit) no longer
//!   desyncs the players who stay. Retail's survivors drop the quitter's
//!   frame data the moment its `DisconnectPlayer` arrives, so one that is
//!   a few frames behind runs the quitter's last frames without commands
//!   the others ran with. The enhanced quitter sends its command counts up
//!   to its execution frame, names that frame in the `DisconnectPlayer`'s
//!   (otherwise unused) frame field and keeps resending its unacked
//!   commands while it drains; every survivor waits for its commands up to
//!   that frame and drops it on the next
//!   (`ConnectionCore::defer_leave`). The packet router still hands over
//!   at once.
//! - **Repeats keep their player**: retail packs an empty frame info (or
//!   an ack) as a one-byte `Z` repeat of the previous one without
//!   comparing the player, and the receiver gives it the previous player.
//!   A packet router relaying two players' empty frame infos for
//!   consecutive frames with consecutive IDs (the peers' ID generators
//!   advance in step) so books the second player's count under the first,
//!   whose real commands then trigger a resend nobody answers: a stall
//!   until the disconnect screen's frame exchange, about 160 s. The
//!   enhanced sender writes such a command in full
//!   (`NetPacket::set_strict_repeats`).
//!
//! None of this changes a byte of any packet's format, so a retail peer
//! could even play against an enhanced one. The profile is still
//! negotiated (both peers must advertise [`CAP_ENHANCED_NET`], see
//! [`Capabilities`]) so that a mixed lobby plays exactly retail.

/// How the lockstep layer sends and paces; chosen once at game start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NetProfile {
    /// Retail 1.04's behaviour, exactly.
    #[default]
    Retail,
    /// The lag-tolerant sender and pacer described in the module docs.
    Enhanced,
}

impl NetProfile {
    pub fn is_enhanced(self) -> bool {
        self == NetProfile::Enhanced
    }

    /// The profile a game with these per-human capabilities plays:
    /// enhanced only when every human advertised it.
    pub fn negotiate<I: IntoIterator<Item = Capabilities>>(humans: I) -> NetProfile {
        let mut any = false;
        for caps in humans {
            any = true;
            if !caps.has(CAP_ENHANCED_NET) {
                return NetProfile::Retail;
            }
        }
        if any {
            NetProfile::Enhanced
        } else {
            NetProfile::Retail
        }
    }
}

/// Enhanced: the most milliseconds a connection holds packets back.
pub const ENHANCED_MAX_FRAME_GROUPING_MS: i32 = 16;
/// Enhanced: the shortest resend timeout.
pub const ENHANCED_MIN_RETRY_MS: i32 = 40;
/// Enhanced: an unacked command rides along in outgoing packets once it
/// is this many milliseconds old.
pub const ENHANCED_REDUNDANT_AFTER_MS: i32 = 30;
/// Enhanced: the smallest run-ahead (retail's `MIN_RUNAHEAD` is 10). Two
/// frames leave a command one frame to arrive in, which even a loopback
/// LAN of two misses every few seconds.
pub const ENHANCED_MIN_RUN_AHEAD: i32 = 3;
/// Enhanced: the percentage of `NetworkDisconnectTime` (5 s) a frame may
/// stall before the disconnect screen comes up: 2.5 s.
pub const ENHANCED_DISCONNECT_TIME_PERCENT: i32 = 50;
/// Enhanced: the percentage of `NetworkDisconnectScreenNotifyTime` (15 s)
/// the disconnect screen is up before the players exchange their frames,
/// which repairs any frame a player is missing: 3 s.
pub const ENHANCED_DISCONNECT_NOTIFY_PERCENT: i32 = 20;
/// Enhanced: frames added to the computed run-ahead as a safety margin.
pub const ENHANCED_RUN_AHEAD_MARGIN: i32 = 2;
/// Enhanced: run-ahead rounds per retail `NetworkRunAheadMetricsTime`
/// (5 s), so the router decides once a second.
pub const ENHANCED_RUN_AHEAD_ROUNDS: i32 = 5;
/// Enhanced: rounds in a row the computed run-ahead must sit a frame off
/// the current one before the current one follows it by a frame.
pub const ENHANCED_HOLD_ROUNDS: u32 = 3;
/// Enhanced: the run-ahead a game starts with (retail's is 30). Every peer
/// of an Enhanced game uses it, so their first frames agree; the router
/// raises it within a second from the round trips it times in the game.
pub const ENHANCED_START_RUN_AHEAD: i32 = 8;

/// Enhanced hysteresis on the router's run-ahead figure.
///
/// A rise of two frames or more goes out at once. A figure a frame above
/// the current one (the margin covers that frame) or anywhere below it
/// must hold for [`ENHANCED_HOLD_ROUNDS`] rounds in a row, and then moves
/// the run-ahead one frame a round. A figure that wavers by a frame from
/// round to round so leaves the run-ahead alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunAheadHold {
    above: u32,
    below: u32,
}

impl RunAheadHold {
    /// The run-ahead to send this round, given the `computed` figure and
    /// the `current` run-ahead.
    pub fn next(&mut self, computed: i32, current: i32) -> i32 {
        if computed > current + 1 {
            *self = Self::default();
            computed
        } else if computed == current + 1 {
            self.below = 0;
            self.above += 1;
            if self.above >= ENHANCED_HOLD_ROUNDS {
                current + 1
            } else {
                current
            }
        } else if computed < current {
            self.above = 0;
            self.below += 1;
            if self.below >= ENHANCED_HOLD_ROUNDS {
                current - 1
            } else {
                current
            }
        } else {
            *self = Self::default();
            current
        }
    }
}

/// Enhanced run-ahead: frames needed for a command to cross the network
/// once (half of `latency_seconds`, the summed round trips the router
/// measured with their jitter allowance) plus an allowance, at `fps`. The
/// allowance is two send intervals and [`ENHANCED_RUN_AHEAD_MARGIN`], or,
/// when that is less, three quarters of the crossing again and at least a
/// frame: the measured round trip already holds both ends' send intervals,
/// and a short one (a LAN's) has little jitter to cover. From a crossing of
/// about 132 ms at 30 fps the first is less, as before.
pub fn enhanced_run_ahead(latency_seconds: f32, fps: i32, min: i32, max: i32) -> i32 {
    let fps = fps.max(1) as f32;
    let grouping = 2.0 * ENHANCED_MAX_FRAME_GROUPING_MS as f32 / 1000.0;
    let crossing = latency_seconds / 2.0;
    let full = ((crossing + grouping) * fps).ceil() as i32 + ENHANCED_RUN_AHEAD_MARGIN;
    let short = ((crossing * 1.75 * fps).ceil() as i32).max((crossing * fps).ceil() as i32 + 1);
    full.min(short).clamp(min, max)
}

/// Enhanced pacing: frames of lateness the pacer samples to learn what the
/// network alone costs, 30 seconds' worth.
pub const ENHANCED_PACE_WINDOW: usize = 900;
/// Enhanced pacing: the samples needed before the learned figure is used;
/// until then the pacer slows by the cushion's shortfall alone.
pub const ENHANCED_PACE_MIN_SAMPLES: usize = 300;
/// Enhanced pacing: the share of the window's frames, in percent, whose
/// lateness the learned figure covers.
pub const ENHANCED_PACE_QUANTILE: usize = 90;
/// Enhanced pacing: frames of lateness past the learned figure the pacer
/// leaves alone.
pub const ENHANCED_LEAD_DEAD_BAND: u32 = 1;
/// Enhanced pacing: a cushion under this many frames, or under a third of
/// the run-ahead when that is less, is about to stall, so the clock slows
/// by what it lacks of them whatever the lead. (At a run-ahead of 3 to 5 a
/// command a frame early is the network's norm, not a peer falling
/// behind.)
pub const ENHANCED_PACE_URGENT_CUSHION: u32 = 2;

/// The enhanced profile's frame-clock pacer.
///
/// A peer's arrival cushion is `run_ahead - 1 - lateness`: commands are
/// stamped up to `run_ahead - 1` frames ahead of their sender and arrive
/// `lateness` frames of ours later. That is the network's transit (with
/// its jitter and resends) plus however far we run ahead of the sender.
/// Slowing the clock helps only with the second part: slowing the peer
/// that is ahead lets the others catch up, while slowing every peer for a
/// network that is slow for all of them alike costs each the same frames
/// and gains nothing (the run-ahead answers that). So the pacer learns the
/// lateness the network alone gives, the [`ENHANCED_PACE_QUANTILE`]th
/// percentile of the last [`ENHANCED_PACE_WINDOW`] frames', and slows only
/// by the lateness beyond it (less [`ENHANCED_LEAD_DEAD_BAND`]), and only
/// while the cushion is under half the run-ahead: smoothly, up to twice as
/// slow. A cushion under [`ENHANCED_PACE_URGENT_CUSHION`] frames (fewer
/// at a short run-ahead), about to stall, is slowed by its lack whatever
/// the lead, as a slower frame or two costs less than a stall. A lead that persisted for most of the window
/// becomes the norm; leads come from stalls and freezes, and pacing closes
/// them in seconds.
#[derive(Clone, Debug)]
pub struct EnhancedPacer {
    /// The latest frames' lateness, a ring.
    ring: Vec<u8>,
    next: usize,
    /// How many of the ring's samples have each lateness.
    counts: [u16; 256],
    /// The frame last sampled: one sample per frame, however often the
    /// clock is asked.
    last_frame: Option<u32>,
    /// The run-ahead last applied, and after a rise, the frame until which
    /// the frames in flight were still scheduled under the lower run-ahead
    /// before it (with that run-ahead).
    run_ahead: Option<u32>,
    raised: Option<(u32, u32)>,
}

impl Default for EnhancedPacer {
    fn default() -> Self {
        EnhancedPacer {
            ring: Vec::with_capacity(ENHANCED_PACE_WINDOW),
            next: 0,
            counts: [0; 256],
            last_frame: None,
            run_ahead: None,
            raised: None,
        }
    }
}

impl EnhancedPacer {
    /// The game's run-ahead becomes `run_ahead` at `frame`. After a rise,
    /// the next `run_ahead` frames' commands went out under the lower one,
    /// so their arrival cushion is measured against it: a rise is not a
    /// player falling behind.
    pub fn note_run_ahead(&mut self, frame: u32, run_ahead: u32) {
        match self.run_ahead {
            Some(old) if run_ahead > old => {
                let lower = match self.raised {
                    Some((until, earlier)) if frame < until => earlier.min(old),
                    _ => old,
                };
                self.raised = Some((frame.saturating_add(run_ahead), lower));
            }
            _ => self.raised = None,
        }
        self.run_ahead = Some(run_ahead);
    }

    /// The run-ahead to pace `frame` against: the current one, or the lower
    /// one its commands were scheduled under ([`Self::note_run_ahead`]).
    fn pacing_run_ahead(&self, frame: u32, run_ahead: u32) -> u32 {
        match self.raised {
            Some((until, lower)) if frame < until => lower.min(run_ahead),
            _ => run_ahead,
        }
    }

    /// The delay to the next frame, in clock counts, given the nominal
    /// `frame_delay`, the `frame` the clock waits to release, the minimum
    /// arrival `cushion` in frames (`u32::MAX` when none was measured) and
    /// the `run_ahead`. Returns the delay and whether it slowed (retail's
    /// `didSelfSlug`).
    pub fn frame_delay(
        &mut self,
        frame_delay: i64,
        frame: u32,
        cushion: u32,
        run_ahead: u32,
    ) -> (i64, bool) {
        if cushion == u32::MAX {
            return (frame_delay, false);
        }
        let run_ahead = self.pacing_run_ahead(frame, run_ahead);
        let lateness = run_ahead.saturating_sub(1).saturating_sub(cushion).min(255);
        if self.last_frame != Some(frame) {
            self.last_frame = Some(frame);
            self.sample(lateness as u8);
        }
        let target = (run_ahead / 2).max(1);
        if cushion >= target {
            return (frame_delay, false);
        }
        let shortfall = target - cushion;
        let mut short = shortfall;
        if let Some(norm) = self.norm() {
            let lead = lateness.saturating_sub(norm);
            let urgent = ENHANCED_PACE_URGENT_CUSHION
                .min(run_ahead / 3)
                .saturating_sub(cushion);
            short = lead
                .saturating_sub(ENHANCED_LEAD_DEAD_BAND)
                .max(urgent)
                .min(shortfall);
        }
        if short == 0 {
            return (frame_delay, false);
        }
        let short = i64::from(short);
        (frame_delay + frame_delay * short / i64::from(target), true)
    }

    fn sample(&mut self, lateness: u8) {
        if self.ring.len() < ENHANCED_PACE_WINDOW {
            self.ring.push(lateness);
        } else {
            let old = std::mem::replace(&mut self.ring[self.next], lateness);
            self.counts[old as usize] -= 1;
            self.next = (self.next + 1) % ENHANCED_PACE_WINDOW;
        }
        self.counts[lateness as usize] += 1;
    }

    /// The learned lateness: the smallest that at least
    /// [`ENHANCED_PACE_QUANTILE`] percent of the samples do not exceed;
    /// `None` until [`ENHANCED_PACE_MIN_SAMPLES`] were taken.
    fn norm(&self) -> Option<u32> {
        let n = self.ring.len();
        if n < ENHANCED_PACE_MIN_SAMPLES {
            return None;
        }
        let need = (n * ENHANCED_PACE_QUANTILE).div_ceil(100);
        let mut seen = 0usize;
        for (lateness, &count) in self.counts.iter().enumerate() {
            seen += usize::from(count);
            if seen >= need {
                return Some(lateness as u32);
            }
        }
        Some(255)
    }
}

/// Capability bit: the peer can play [`NetProfile::Enhanced`].
pub const CAP_ENHANCED_NET: u32 = 1 << 0;
/// Capability bit: the peer can serve and perform a mid-game rejoin
/// ([`crate::rejoin`]).
pub const CAP_REJOIN: u32 = 1 << 1;
/// Capability bit: the peer speaks the desync-recovery protocol
/// ([`crate::recovery`]). Recovery packets go only to peers in a game
/// where every human advertised it, so a retail peer never sees one.
pub const CAP_RECOVERY: u32 = 1 << 2;
/// Capability bit: the peer sends its synchronised commands straight to
/// every other peer as well as through the packet router when needed
/// (the Enhanced mesh, see `ConnectionCore::send_local_command`). Played
/// only when every human advertised it; otherwise the star, unchanged.
pub const CAP_MESH: u32 = 1 << 3;

/// The mesh pays off only for three or four humans: two have one link
/// either way, and from five on its N(N-1) streams cost more than the one
/// router crossing saves (soaks: no gain for eight on `vpn` or `lan`, and
/// more loss events for a lossy peer).
pub const MESH_HUMANS: std::ops::RangeInclusive<usize> = 3..=4;

/// Whether a game of `humans` that all advertised [`CAP_MESH`] plays the
/// mesh, unless a soak forces it.
pub fn mesh_suits(humans: usize) -> bool {
    MESH_HUMANS.contains(&humans)
}
/// Capability bit: the peer can play the port's secret unit, content
/// version 3 (`iron_dunes_logic::kaiju`: a creature with its own commands).
/// A game offers its summon only when every human advertised it, so a
/// retail peer, or a port build with other unit stats, never sees one. Any
/// later change to what the logic reads of the unit takes a new bit. Bit 4
/// was content version 1 (c123) and bit 5 version 2; both stay unused.
pub const CAP_KAIJU: u32 = 1 << 6;

/// Every capability this build has.
pub const LOCAL_CAPABILITIES: u32 =
    CAP_ENHANCED_NET | CAP_REJOIN | CAP_RECOVERY | CAP_MESH | CAP_KAIJU;

/// The marker in front of the capability word in a lobby message's spare
/// bytes. Retail leaves those bytes as stack garbage (the port zeroes
/// them), so the marker is long enough that garbage never passes for it.
pub const CAPABILITY_MAGIC: [u8; 8] = *b"IrnDnsCp";
/// Bytes a [`Capabilities`] block takes: the magic and a little-endian
/// `u32` of flags.
pub const CAPABILITY_BLOCK_LEN: usize = CAPABILITY_MAGIC.len() + 4;

/// A peer's advertised capability flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Capabilities(pub u32);

impl Capabilities {
    /// What this build advertises.
    pub const LOCAL: Capabilities = Capabilities(LOCAL_CAPABILITIES);

    pub fn has(self, flag: u32) -> bool {
        self.0 & flag == flag
    }

    /// The block written into spare lobby-message bytes.
    pub fn encode(self) -> [u8; CAPABILITY_BLOCK_LEN] {
        let mut out = [0u8; CAPABILITY_BLOCK_LEN];
        out[..8].copy_from_slice(&CAPABILITY_MAGIC);
        out[8..].copy_from_slice(&self.0.to_le_bytes());
        out
    }

    /// Reads a block; `None` (a retail peer, or none advertised) unless
    /// the magic is there.
    pub fn decode(bytes: &[u8]) -> Option<Capabilities> {
        if bytes.len() < CAPABILITY_BLOCK_LEN || bytes[..8] != CAPABILITY_MAGIC {
            return None;
        }
        let word = [bytes[8], bytes[9], bytes[10], bytes[11]];
        Some(Capabilities(u32::from_le_bytes(word)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_needs_every_human() {
        let local = Capabilities::LOCAL;
        assert_eq!(NetProfile::negotiate([local, local]), NetProfile::Enhanced);
        assert_eq!(
            NetProfile::negotiate([local, Capabilities::default()]),
            NetProfile::Retail
        );
        assert_eq!(NetProfile::negotiate([]), NetProfile::Retail);
    }

    #[test]
    fn capability_block_round_trips_and_rejects_garbage() {
        let block = Capabilities::LOCAL.encode();
        assert_eq!(Capabilities::decode(&block), Some(Capabilities::LOCAL));
        assert_eq!(Capabilities::decode(&[0u8; 12]), None);
        assert_eq!(Capabilities::decode(&block[..11]), None);
    }

    #[test]
    fn pacing_slows_smoothly_until_the_network_is_learned() {
        let delay = 33_333_333;
        let mut pacer = EnhancedPacer::default();
        assert_eq!(pacer.frame_delay(delay, 1, u32::MAX, 10), (delay, false));
        assert_eq!(pacer.frame_delay(delay, 2, 5, 10), (delay, false));
        let (slower, slugged) = pacer.frame_delay(delay, 3, 4, 10);
        assert!(slugged && slower > delay && slower < delay * 2);
        assert_eq!(pacer.frame_delay(delay, 4, 0, 10).0, delay * 2);
    }

    #[test]
    fn pacing_slows_only_the_peer_that_is_ahead() {
        let delay = 33_333_333;
        let mut pacer = EnhancedPacer::default();
        // Run-ahead 14 over a network that gives every peer a lateness of
        // 7 or 8 frames (a cushion of 6 or 5) for the whole window.
        for frame in 0..ENHANCED_PACE_WINDOW as u32 {
            let cushion = if frame % 3 == 0 { 5 } else { 6 };
            pacer.frame_delay(delay, frame, cushion, 14);
        }
        let mut frame = ENHANCED_PACE_WINDOW as u32;
        let mut next = |pacer: &mut EnhancedPacer, cushion| {
            frame += 1;
            pacer.frame_delay(delay, frame, cushion, 14)
        };
        // That network's cushion, although under half the run-ahead, is
        // not slowed, nor one frame later (the dead band).
        assert_eq!(next(&mut pacer, 5), (delay, false));
        assert_eq!(next(&mut pacer, 4), (delay, false));
        // Four frames ahead of the norm (cushion 1): slowed by the lead
        // past the dead band, 3 of the 7-frame target.
        assert_eq!(next(&mut pacer, 1), (delay + delay * 3 / 7, true));
        // A comfortable cushion never slows.
        assert_eq!(next(&mut pacer, 7), (delay, false));
    }

    #[test]
    fn a_cushion_about_to_stall_slows_whatever_the_lead() {
        let delay = 33_333_333;
        let mut pacer = EnhancedPacer::default();
        // A network that leaves a cushion of a frame or two at run-ahead 14.
        for frame in 0..ENHANCED_PACE_WINDOW as u32 {
            pacer.frame_delay(delay, frame, 1 + frame % 2, 14);
        }
        let frame = ENHANCED_PACE_WINDOW as u32;
        assert_eq!(pacer.frame_delay(delay, frame, 2, 14), (delay, false));
        assert_eq!(
            pacer.frame_delay(delay, frame + 1, 1, 14),
            (delay + delay / 7, true)
        );
        assert_eq!(
            pacer.frame_delay(delay, frame + 2, 0, 14),
            (delay + delay * 2 / 7, true)
        );
    }

    #[test]
    fn the_pacer_samples_each_frame_once() {
        let mut pacer = EnhancedPacer::default();
        for _ in 0..ENHANCED_PACE_MIN_SAMPLES {
            pacer.frame_delay(1, 7, 3, 10);
        }
        assert_eq!(pacer.ring.len(), 1);
        assert_eq!(pacer.norm(), None);
    }

    #[test]
    fn a_run_ahead_rise_is_not_a_player_falling_behind() {
        let mut pacer = EnhancedPacer::default();
        for frame in 0..400 {
            pacer.note_run_ahead(frame, 10);
            pacer.frame_delay(1000, frame, 8, 10);
        }
        // Raised from 10 to 14 at 400: the frames in flight were sent under
        // 10 and arrive with the same cushion, which is no lateness.
        pacer.note_run_ahead(400, 14);
        for frame in 400..414 {
            assert_eq!(pacer.frame_delay(1000, frame, 8, 14), (1000, false));
        }
        // Once the frames scheduled under 14 are due, it paces against 14.
        assert_eq!(pacer.pacing_run_ahead(414, 14), 14);
        // A second rise within the first keeps the lowest run-ahead.
        pacer.note_run_ahead(420, 16);
        pacer.note_run_ahead(425, 20);
        assert_eq!(pacer.pacing_run_ahead(430, 20), 14);
        // A fall paces against the new, lower one at once.
        pacer.note_run_ahead(440, 12);
        assert_eq!(pacer.pacing_run_ahead(441, 12), 12);
    }

    #[test]
    fn the_run_ahead_rises_at_once_and_follows_a_frame_after_a_hold() {
        let mut hold = RunAheadHold::default();
        // Two frames up or more: at once.
        assert_eq!(hold.next(16, 14), 16);
        // A frame up, or any way down, must hold three rounds, then moves
        // a frame a round.
        assert_eq!(hold.next(17, 16), 16);
        assert_eq!(hold.next(17, 16), 16);
        assert_eq!(hold.next(17, 16), 17);
        assert_eq!(hold.next(10, 17), 17);
        assert_eq!(hold.next(10, 17), 17);
        assert_eq!(hold.next(10, 17), 16);
        assert_eq!(hold.next(10, 16), 15);
        // A figure that wavers by a frame leaves it alone.
        let mut hold = RunAheadHold::default();
        for computed in [15, 14, 15, 13, 14, 15, 14, 14, 15] {
            assert_eq!(hold.next(computed, 14), 14);
        }
    }

    #[test]
    fn run_ahead_covers_one_way_trip_and_grouping() {
        // 10 ms of summed round trips at 30 fps: 5 ms + 32 ms -> 2 frames,
        // plus the margin, then retail's minimum of 10.
        assert_eq!(enhanced_run_ahead(0.010, 30, 10, 64), 10);
        // 400 ms: 200 + 32 ms -> 7 frames + 2 = 9 -> 10.
        assert_eq!(enhanced_run_ahead(0.4, 30, 3, 64), 9);
        assert_eq!(enhanced_run_ahead(10.0, 30, 3, 64), 64);
    }

    #[test]
    fn a_short_round_trip_shrinks_the_run_ahead_allowance() {
        // Round trips the loopback soak's router measures (`latency_seconds`
        // is twice the largest): 2 LAN peers 42 ms, 4 peers 75 ms, 8 peers
        // 85 ms. Before: 5, 6 and 6 frames.
        assert_eq!(enhanced_run_ahead(0.084, 30, ENHANCED_MIN_RUN_AHEAD, 64), 3);
        assert_eq!(enhanced_run_ahead(0.150, 30, ENHANCED_MIN_RUN_AHEAD, 64), 4);
        assert_eq!(enhanced_run_ahead(0.170, 30, ENHANCED_MIN_RUN_AHEAD, 64), 5);
        // Under a frame: the floor.
        assert_eq!(enhanced_run_ahead(0.010, 30, ENHANCED_MIN_RUN_AHEAD, 64), 3);
        // From a 132 ms crossing the allowance is two send intervals and two
        // frames, as before: a VPN's and a bad link's run-ahead stand.
        for latency in [0.40_f32, 0.5, 0.8, 1.2, 2.0] {
            let fps = 30.0;
            let old = ((latency / 2.0 + 0.032) * fps).ceil() as i32 + 2;
            assert_eq!(enhanced_run_ahead(latency, 30, 3, 64), old.clamp(3, 64));
        }
    }

    #[test]
    fn a_short_run_ahead_is_not_urgent_at_a_frame_of_cushion() {
        // Run-ahead 4: a cushion of one frame is the network's norm.
        let mut pacer = EnhancedPacer::default();
        for frame in 0..ENHANCED_PACE_MIN_SAMPLES as u32 {
            pacer.frame_delay(1000, frame, 1, 4);
        }
        let start = ENHANCED_PACE_MIN_SAMPLES as u32;
        assert_eq!(pacer.frame_delay(1000, start, 1, 4), (1000, false));
        // An empty cushion still slows it.
        assert!(pacer.frame_delay(1000, start + 1, 0, 4).1);
        // At a run-ahead of 6 and more, two frames stay urgent.
        let mut pacer = EnhancedPacer::default();
        for frame in 0..ENHANCED_PACE_MIN_SAMPLES as u32 {
            pacer.frame_delay(1000, frame, 1, 6);
        }
        assert!(pacer.frame_delay(1000, start, 1, 6).1);
    }
}
