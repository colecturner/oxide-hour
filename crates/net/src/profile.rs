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
//!   update ([`enhanced_run_ahead`]). It is still announced with retail's
//!   frame-synchronised `RUNAHEAD` command, so every peer switches on the
//!   same frame.
//! - **Pacing** slows the frame clock smoothly as the arrival cushion
//!   shrinks ([`enhanced_frame_delay`]) instead of retail's single 10 %
//!   step, so a late packet costs a slower second rather than a hard stall.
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
/// Enhanced: the smallest run-ahead (retail's `MIN_RUNAHEAD` is 10).
pub const ENHANCED_MIN_RUN_AHEAD: i32 = 6;
/// Enhanced: the percentage of `NetworkDisconnectTime` (5 s) a frame may
/// stall before the disconnect screen comes up: 2.5 s.
pub const ENHANCED_DISCONNECT_TIME_PERCENT: i32 = 50;
/// Enhanced: the percentage of `NetworkDisconnectScreenNotifyTime` (15 s)
/// the disconnect screen is up before the players exchange their frames,
/// which repairs any frame a player is missing: 3 s.
pub const ENHANCED_DISCONNECT_NOTIFY_PERCENT: i32 = 20;
/// Enhanced: frames added to the computed run-ahead as a safety margin.
pub const ENHANCED_RUN_AHEAD_MARGIN: i32 = 2;

/// Enhanced run-ahead: frames needed for a command to cross the network
/// once (half of `latency_seconds`, the summed round trips the router
/// measured with their jitter allowance), plus two send intervals and
/// [`ENHANCED_RUN_AHEAD_MARGIN`], at `fps`.
pub fn enhanced_run_ahead(latency_seconds: f32, fps: i32, min: i32, max: i32) -> i32 {
    let fps = fps.max(1) as f32;
    let grouping = 2.0 * ENHANCED_MAX_FRAME_GROUPING_MS as f32 / 1000.0;
    let frames = ((latency_seconds / 2.0 + grouping) * fps).ceil() as i32;
    (frames + ENHANCED_RUN_AHEAD_MARGIN).clamp(min, max)
}

/// Enhanced pacing: the delay to the next frame, in clock counts, given
/// the nominal `frame_delay`, the minimum arrival `cushion` in frames
/// (`u32::MAX` when none was measured) and the `run_ahead`. Full speed
/// while the cushion is at least half the run-ahead, then up to twice as
/// slow, linearly, as it reaches zero. Returns the delay and whether it
/// slowed (retail's `didSelfSlug`).
pub fn enhanced_frame_delay(frame_delay: i64, cushion: u32, run_ahead: u32) -> (i64, bool) {
    let target = (run_ahead / 2).max(1);
    if cushion >= target {
        return (frame_delay, false);
    }
    let short = i64::from(target - cushion);
    (frame_delay + frame_delay * short / i64::from(target), true)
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
/// Every capability this build has.
pub const LOCAL_CAPABILITIES: u32 = CAP_ENHANCED_NET | CAP_REJOIN | CAP_RECOVERY;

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
    fn pacing_slows_smoothly() {
        let delay = 33_333_333;
        assert_eq!(enhanced_frame_delay(delay, u32::MAX, 10), (delay, false));
        assert_eq!(enhanced_frame_delay(delay, 5, 10), (delay, false));
        let (slower, slugged) = enhanced_frame_delay(delay, 4, 10);
        assert!(slugged && slower > delay && slower < delay * 2);
        assert_eq!(enhanced_frame_delay(delay, 0, 10).0, delay * 2);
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
}
