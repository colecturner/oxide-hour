//! Not in retail: a read-only snapshot of the network's state for an
//! in-game overlay ([`Network::stats`]), and a stall counter fed from
//! successive snapshots ([`StallMeter`]).
//!
//! Everything here comes from getters; taking a snapshot changes nothing
//! the lockstep exchange or the logic sees. The figures are retail's own:
//! `FrameMetrics` (the display rate and the frame-info round trip),
//! `RunAheadMetrics` (what each player last reported to the packet
//! router), each `Connection`'s ack latency and `m_numRetries`, and the
//! `DisconnectManager`'s time stuck on the current logic frame.

use crate::command::{NetLocalStatus, MAX_SLOTS};
use crate::connection_manager::DisconnectState;
use crate::network::Network;
use crate::profile::NetProfile;

/// One player of the game, as the local client sees them.
#[derive(Clone, Debug, PartialEq)]
pub struct PeerStats {
    /// The game slot (`playerID`).
    pub slot: u32,
    /// `getPlayerName`.
    pub name: String,
    /// This client.
    pub local: bool,
    /// `isPlayerConnected`.
    pub connected: bool,
    /// The connection's ack round trip average (`m_averageLatency`), in
    /// milliseconds; `None` for ourselves.
    pub ack_latency_ms: Option<f32>,
    /// Enhanced profile: the smoothed ack round trip and its deviation,
    /// in milliseconds, once measured.
    pub round_trip_ms: Option<(f32, f32)>,
    /// Commands resent to this player in the current ten-second retry
    /// window (`m_numRetries`).
    pub resends: i32,
    /// Commands queued for this player, unacked or unsent.
    pub queued: usize,
    /// `getSlotAverageFPS`: the rate the player last reported, -1 when
    /// unknown (only the packet router hears everyone's).
    pub fps: i32,
    /// The latency the player last reported in `RunAheadMetrics`, in
    /// seconds (packet router only; 0 when unknown).
    pub reported_latency_s: f32,
}

/// The network's state at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct NetStats {
    pub profile: NetProfile,
    pub local_status: NetLocalStatus,
    pub local_slot: u32,
    pub packet_router_slot: u32,
    /// The logic frame of the last update.
    pub logic_frame: u32,
    /// `getRunAhead`, in frames.
    pub run_ahead: u32,
    /// `getFrameRate`: the frame rate the packet router set.
    pub frame_rate: u32,
    /// `FrameMetrics::getAverageFPS`: our display rate, as reported.
    pub average_fps: i32,
    /// `FrameMetrics::getAverageLatency`: the frame-info round trip, in
    /// seconds.
    pub frame_latency_s: f32,
    /// The enhanced profile's latency figure (round trip plus four
    /// deviations), in seconds.
    pub enhanced_latency_s: f32,
    /// `getMinimumCushion` (-1 when none since the window rolled over).
    pub minimum_cushion: i32,
    /// Milliseconds the logic has been held on the current frame
    /// (`DisconnectManager`'s `m_lastFrameTime`).
    pub waiting_ms: u32,
    /// The disconnect screen is up.
    pub disconnect_screen: bool,
    pub incoming_bytes_per_second: f32,
    pub outgoing_bytes_per_second: f32,
    pub incoming_packets_per_second: f32,
    pub outgoing_packets_per_second: f32,
    /// Every slot with a connection, and ours, by slot.
    pub peers: Vec<PeerStats>,
}

impl Network {
    /// A snapshot of the network's state, from getters only.
    pub fn stats(&self) -> NetStats {
        let cm = self.connection_manager();
        let core = cm.core();
        let metrics = core.frame_metrics();
        let local_slot = self.local_player_id();
        let last = cm.disconnect_manager().last_frame_time();
        let waiting_ms = if last < 0 {
            0
        } else {
            core.now().wrapping_sub(last as u32).min(i32::MAX as u32)
        };
        let peers = (0..MAX_SLOTS as u32)
            .filter_map(|slot| {
                let connection = core.connection_to(slot);
                let local = slot == local_slot;
                if connection.is_none() && !local {
                    return None;
                }
                Some(PeerStats {
                    slot,
                    name: String::from_utf16_lossy(&core.get_player_name(slot)),
                    local,
                    connected: self.is_player_connected(slot),
                    ack_latency_ms: connection.map(|c| c.average_latency()),
                    round_trip_ms: connection.and_then(|c| c.round_trip()),
                    resends: connection.map_or(0, |c| c.num_retries()),
                    queued: connection.map_or(0, |c| c.queue().len()),
                    fps: self.slot_average_fps(slot as i32),
                    reported_latency_s: core.slot_average_latency(slot),
                })
            })
            .collect();
        NetStats {
            profile: self.profile(),
            local_status: self.local_status(),
            local_slot,
            packet_router_slot: self.packet_router_slot(),
            logic_frame: core.logic_frame(),
            run_ahead: self.run_ahead(),
            frame_rate: self.frame_rate(),
            average_fps: metrics.average_fps(),
            frame_latency_s: metrics.average_latency(),
            enhanced_latency_s: metrics.enhanced_latency(),
            minimum_cushion: metrics.minimum_cushion(),
            waiting_ms,
            disconnect_screen: cm.disconnect_manager().state() == DisconnectState::ScreenOn,
            incoming_bytes_per_second: self.incoming_bytes_per_second(),
            outgoing_bytes_per_second: self.outgoing_bytes_per_second(),
            incoming_packets_per_second: self.incoming_packets_per_second(),
            outgoing_packets_per_second: self.outgoing_packets_per_second(),
            peers,
        }
    }
}

/// A wait on one logic frame of at least this long counts as a stall
/// (normal pacing holds a frame for 33 ms at 30 fps, 37 ms while
/// self-slugging).
pub const STALL_THRESHOLD_MS: u32 = 250;

/// Counts stalls from successive [`NetStats::waiting_ms`] readings: a
/// stall starts when the wait reaches the threshold and ends when the
/// logic moves on (the wait drops back under it), its length the longest
/// wait seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StallMeter {
    /// Finished stalls.
    pub count: u32,
    /// Their total length, in milliseconds.
    pub total_ms: u64,
    /// The longest, in milliseconds.
    pub longest_ms: u32,
    /// The stall in progress, in milliseconds (0 when none).
    pub current_ms: u32,
}

impl StallMeter {
    pub const fn new() -> Self {
        Self {
            count: 0,
            total_ms: 0,
            longest_ms: 0,
            current_ms: 0,
        }
    }

    /// Takes one reading of the wait on the current frame.
    pub fn observe(&mut self, waiting_ms: u32) {
        if waiting_ms >= STALL_THRESHOLD_MS {
            self.current_ms = self.current_ms.max(waiting_ms);
        } else if self.current_ms > 0 {
            self.count += 1;
            self.total_ms += u64::from(self.current_ms);
            self.longest_ms = self.longest_ms.max(self.current_ms);
            self.current_ms = 0;
        }
    }

    /// Stalls so far, the one in progress included.
    pub fn stalls(&self) -> u32 {
        self.count + u32::from(self.current_ms > 0)
    }

    /// Their total length so far, the one in progress included.
    pub fn stalled_ms(&self) -> u64 {
        self.total_ms + u64::from(self.current_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_counts_once_with_its_longest_wait() {
        let mut meter = StallMeter::new();
        for wait in [0, 33, 100, 249, 0] {
            meter.observe(wait);
        }
        assert_eq!(meter, StallMeter::new());
        for wait in [250, 400, 700] {
            meter.observe(wait);
        }
        assert_eq!((meter.count, meter.current_ms, meter.stalls()), (0, 700, 1));
        meter.observe(5);
        meter.observe(0);
        assert_eq!((meter.count, meter.total_ms, meter.current_ms), (1, 700, 0));
        meter.observe(300);
        meter.observe(10);
        assert_eq!(
            (meter.count, meter.total_ms, meter.longest_ms),
            (2, 1000, 700)
        );
        assert_eq!(meter.stalled_ms(), 1000);
    }

    #[test]
    fn a_fresh_network_reports_its_defaults() {
        let stats = Network::new().stats();
        assert_eq!(stats.run_ahead, 30);
        assert_eq!(stats.frame_rate, 30);
        assert_eq!(stats.local_status, NetLocalStatus::Pregame);
        assert!(stats.peers.iter().all(|p| p.local));
        assert!(!stats.disconnect_screen);
    }
}
