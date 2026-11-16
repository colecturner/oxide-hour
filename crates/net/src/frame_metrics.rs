//! A port of `FrameMetrics.cpp`: the per-peer history of display frame
//! rates, frame-info round-trip latencies and packet arrival cushions that
//! the packet router turns into a run-ahead and frame rate for the game.
//!
//! Retail reads `timeGetTime()`, `TheDisplay->getAverageFPS()` and
//! `TheGlobalData` directly; here the clock and the display rate are
//! parameters and the timing values live in [`NetworkTiming`].

use crate::frame_data::MAX_FRAMES_AHEAD;

/// A `timeGetTime()` reading: milliseconds on a monotonic clock, wrapping
/// at 2^32 like the Win32 DWORD. Retail stores these in a 32-bit signed
/// `time_t` and subtracts them, which [`elapsed_ms`] reproduces.
pub type NetMillis = u32;

/// `curTime - then` as retail computes it on two `time_t` values: a
/// wrapping 32-bit subtraction read back as signed.
pub fn elapsed_ms(now: NetMillis, then: NetMillis) -> i32 {
    now.wrapping_sub(then) as i32
}

/// The network timing fields of `TheGlobalData`.
///
/// [`NetworkTiming::RETAIL`] holds the values retail 1.04 actually runs
/// with: the `GameData` block of the shipped `Data\INI\GameData.ini`
/// (INIZH.big) overrides the `GlobalData::GlobalData()` defaults, and the
/// two differ in `NetworkRunAheadMetricsTime` (500 in the constructor,
/// 5000 in the INI) and `FramesPerSecondLimit` (0 in the constructor, 30
/// in the INI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkTiming {
    /// `NetworkFPSHistoryLength`: entries in the fps history.
    pub fps_history_length: i32,
    /// `NetworkLatencyHistoryLength`: entries in the latency history.
    pub latency_history_length: i32,
    /// `NetworkRunAheadMetricsTime`: milliseconds between run-ahead metric
    /// rounds.
    pub run_ahead_metrics_time: i32,
    /// `NetworkCushionHistoryLength`: cushion samples per minimum window.
    pub cushion_history_length: i32,
    /// `NetworkRunAheadSlack`: percent added to the computed run-ahead,
    /// and the cushion percentage below which a peer slows itself down.
    pub run_ahead_slack: i32,
    /// `NetworkKeepAliveDelay`: read by retail's debug log only.
    pub keep_alive_delay: i32,
    /// `NetworkDisconnectTime`: milliseconds stuck on a frame before the
    /// disconnect screen comes up.
    pub disconnect_time: i32,
    /// `NetworkPlayerTimeoutTime`: milliseconds without a keep-alive before
    /// a player counts as timed out.
    pub player_timeout_time: i32,
    /// `NetworkDisconnectScreenNotifyTime`: milliseconds of disconnect
    /// screen before peers exchange their current frames.
    pub disconnect_screen_notify_time: i32,
    /// `FramesPerSecondLimit`: the cap on the frame rate the packet router
    /// hands out.
    pub frames_per_second_limit: i32,
}

impl NetworkTiming {
    /// Retail 1.04's values from `Data\INI\GameData.ini`, lines
    /// `NetworkFPSHistoryLength = 30` through
    /// `NetworkDisconnectScreenNotifyTime = 15000` and
    /// `FramesPerSecondLimit = 30`.
    pub const RETAIL: NetworkTiming = NetworkTiming {
        fps_history_length: 30,
        latency_history_length: 200,
        run_ahead_metrics_time: 5000,
        cushion_history_length: 10,
        run_ahead_slack: 10,
        keep_alive_delay: 20,
        disconnect_time: 5000,
        player_timeout_time: 60000,
        disconnect_screen_notify_time: 15000,
        frames_per_second_limit: 30,
    };
}

impl Default for NetworkTiming {
    fn default() -> Self {
        Self::RETAIL
    }
}

/// `FrameMetrics`.
#[derive(Clone, Debug)]
pub struct FrameMetrics {
    timing: NetworkTiming,
    fps_list: Vec<f32>,
    last_fps_time_thing: NetMillis,
    fps_list_index: i32,
    average_fps: f32,
    latency_list: Vec<f32>,
    pending_latencies: [NetMillis; MAX_FRAMES_AHEAD as usize],
    average_latency: f32,
    cushion_index: u32,
    minimum_cushion: i32,
    /// Port addition for the enhanced profile: each recent second's
    /// largest clean frame-info round trip, as (second of the clock, ms),
    /// the oldest overwritten (see [`FrameMetrics::enhanced_latency`]).
    rtt_seconds: [(u32, u32); ENHANCED_RTT_SECONDS],
    /// Port addition: the clock at the last [`FrameMetrics::note_update`]
    /// and when we last came back from a stall of our own; a round trip
    /// that spans our stall measured us, not the network.
    last_update: Option<NetMillis>,
    stall_end: Option<NetMillis>,
    /// Port addition: the clock second of the latest enhanced sample.
    last_sample_second: Option<u32>,
}

/// Enhanced: the seconds of per-second round-trip maxima kept.
pub const ENHANCED_RTT_SECONDS: usize = 10;
/// Enhanced: which of the kept seconds' maxima is the latency, counting
/// from the largest (0). The two largest are ignored, so a spike lasting
/// up to two seconds (a hiccup, a dropout) leaves the run-ahead alone,
/// while delay that recurs every second or so (jitter, resends after
/// loss) sets it.
pub const ENHANCED_RTT_RANK: usize = 2;
/// Enhanced: the most milliseconds of jitter margin (the third largest
/// second's distance above the median second) added to the latency
/// figure. Uncapped, dropouts on several lossy links filled the window and
/// the margin doubled the run-ahead.
pub const ENHANCED_MAX_MARGIN_MS: u32 = 100;
/// Enhanced: a gap between network updates longer than this many
/// milliseconds is a stall of ours.
pub const ENHANCED_STALL_MS: i32 = 250;
/// Enhanced: the latency figure until a round trip is sampled, in
/// seconds: retail's starting average. (Retail's running average would
/// carry the start's late acks.)
pub const ENHANCED_START_LATENCY: f32 = 0.2;
/// Enhanced: the frames whose round trips are not sampled at the start,
/// while the players' first frame infos wait for the slowest to load.
pub const ENHANCED_WARMUP_FRAMES: u32 = 90;
/// Enhanced: a round trip longer than this many milliseconds measured an
/// outage (a dead player, a rejoin), which the disconnect screen
/// handles, not latency.
pub const ENHANCED_OUTAGE_MS: i32 = 2000;

impl FrameMetrics {
    /// `FrameMetrics::FrameMetrics`. Retail allocates the histories without
    /// filling them; [`FrameMetrics::init`] fills them before use.
    pub fn new(timing: NetworkTiming) -> Self {
        let mut metrics = FrameMetrics {
            timing,
            fps_list: vec![0.0; timing.fps_history_length.max(0) as usize],
            last_fps_time_thing: 0,
            fps_list_index: 0,
            average_fps: 0.0,
            latency_list: vec![0.0; timing.latency_history_length.max(0) as usize],
            pending_latencies: [0; MAX_FRAMES_AHEAD as usize],
            average_latency: 0.0,
            cushion_index: 0,
            minimum_cushion: 0,
            rtt_seconds: [(0, 0); ENHANCED_RTT_SECONDS],
            last_update: None,
            stall_end: None,
            last_sample_second: None,
        };
        metrics.init();
        metrics
    }

    /// `FrameMetrics::init`. `m_lastFpsTimeThing` and the pending
    /// latencies are left alone, as retail does.
    pub fn init(&mut self) {
        self.average_fps = 30.0;
        self.average_latency = 0.2;
        self.minimum_cushion = -1;
        self.fps_list.iter_mut().for_each(|v| *v = 30.0);
        self.fps_list_index = 0;
        self.latency_list.iter_mut().for_each(|v| *v = 0.2);
        self.cushion_index = 0;
    }

    /// `FrameMetrics::reset`.
    pub fn reset(&mut self) {
        self.init();
    }

    /// `FrameMetrics::doPerFrameMetrics`: called as each frame's command
    /// count goes out. `display_fps` stands in for
    /// `TheDisplay->getAverageFPS()`.
    pub fn do_per_frame_metrics(&mut self, frame: u32, now: NetMillis, display_fps: f32) {
        let len = self.timing.fps_history_length;
        if elapsed_ms(now, self.last_fps_time_thing) >= 1000 && len > 0 {
            let index = self.fps_list_index as usize;
            self.average_fps -= self.fps_list[index] / len as f32;
            self.fps_list[index] = display_fps;
            self.average_fps += self.fps_list[index] / len as f32;
            self.fps_list_index += 1;
            self.fps_list_index %= len;
            self.last_fps_time_thing = now;
        }
        self.pending_latencies[(frame % MAX_FRAMES_AHEAD) as usize] = now;
    }

    /// `FrameMetrics::processLatencyResponse`: a frame info for `frame`
    /// was acknowledged.
    pub fn process_latency_response(&mut self, frame: u32, now: NetMillis) {
        let len = self.timing.latency_history_length;
        if len <= 0 {
            return;
        }
        let pending = self.pending_latencies[(frame % MAX_FRAMES_AHEAD) as usize];
        let time_diff = elapsed_ms(now, pending);
        let index = (frame % len as u32) as usize;
        self.average_latency -= self.latency_list[index] / len as f32;
        self.latency_list[index] = time_diff as f32 / 1000.0;
        self.average_latency += self.latency_list[index] / len as f32;
    }

    /// Port addition for the enhanced profile: a player acknowledged our
    /// own frame info for `frame`. (Retail's average also takes the acks
    /// of other players' counts we relayed or resent, which were not sent
    /// when this frame's time was noted.) Left out, as not network
    /// latency: a round trip that spans a stall of ours, the first
    /// [`ENHANCED_WARMUP_FRAMES`] and one longer than
    /// [`ENHANCED_OUTAGE_MS`].
    pub fn process_enhanced_latency_response(&mut self, frame: u32, now: NetMillis) {
        let pending = self.pending_latencies[(frame % MAX_FRAMES_AHEAD) as usize];
        let elapsed = elapsed_ms(now, pending);
        if frame < ENHANCED_WARMUP_FRAMES
            || elapsed > ENHANCED_OUTAGE_MS
            || self
                .stall_end
                .is_some_and(|end| elapsed_ms(end, pending) > 0)
        {
            return;
        }
        let ms = elapsed.max(0) as u32;
        // Seconds of the clock; the slot for this second, restarted when it
        // last held an older second.
        let second = now / 1000;
        let slot = &mut self.rtt_seconds[second as usize % ENHANCED_RTT_SECONDS];
        if slot.0 != second || slot.1 == 0 {
            *slot = (second, ms.max(1));
        } else {
            slot.1 = slot.1.max(ms);
        }
        self.last_sample_second = Some(second);
    }

    /// Port addition: whether an enhanced round trip has been sampled.
    pub fn has_enhanced_sample(&self) -> bool {
        self.last_sample_second.is_some()
    }

    /// Port addition: a network update at `now`; a gap of
    /// [`ENHANCED_STALL_MS`] since the last one was a stall of ours.
    pub fn note_update(&mut self, now: NetMillis) {
        if self
            .last_update
            .is_some_and(|last| elapsed_ms(now, last) > ENHANCED_STALL_MS)
        {
            self.stall_end = Some(now);
        }
        self.last_update = Some(now);
    }

    /// The enhanced profile's latency figure, in seconds: of the largest
    /// clean frame-info round trip of each of the last
    /// [`ENHANCED_RTT_SECONDS`] seconds that had one, the
    /// [`ENHANCED_RTT_RANK`]th largest (the smallest when fewer seconds
    /// are known), plus its distance above their median as a jitter margin
    /// of up to [`ENHANCED_MAX_MARGIN_MS`]; [`ENHANCED_START_LATENCY`]
    /// until the first sample.
    pub fn enhanced_latency(&self) -> f32 {
        let Some(latest) = self.last_sample_second else {
            return ENHANCED_START_LATENCY;
        };
        let mut maxima: Vec<u32> = self
            .rtt_seconds
            .iter()
            .filter(|&&(second, ms)| {
                ms != 0 && latest.wrapping_sub(second) < ENHANCED_RTT_SECONDS as u32
            })
            .map(|&(_, ms)| ms)
            .collect();
        maxima.sort_unstable_by(|a, b| b.cmp(a));
        let pick = ENHANCED_RTT_RANK.min(maxima.len().saturating_sub(1));
        let (Some(&high), Some(&median)) = (maxima.get(pick), maxima.get(maxima.len() / 2)) else {
            return ENHANCED_START_LATENCY;
        };
        let margin = (high - median.min(high)).min(ENHANCED_MAX_MARGIN_MS);
        (high + margin) as f32 / 1000.0
    }

    /// `FrameMetrics::addCushion`.
    pub fn add_cushion(&mut self, cushion: i32) {
        let len = self.timing.cushion_history_length.max(1) as u32;
        self.cushion_index += 1;
        self.cushion_index %= len;
        if self.cushion_index == 0 {
            self.minimum_cushion = -1;
        }
        if cushion < self.minimum_cushion || self.minimum_cushion == -1 {
            self.minimum_cushion = cushion;
        }
    }

    /// `FrameMetrics::getAverageFPS`: truncates toward zero.
    pub fn average_fps(&self) -> i32 {
        self.average_fps as i32
    }

    /// `FrameMetrics::getAverageLatency`, in seconds.
    pub fn average_latency(&self) -> f32 {
        self.average_latency
    }

    /// `FrameMetrics::getMinimumCushion`; -1 when no cushion has been
    /// recorded since the window last rolled over.
    pub fn minimum_cushion(&self) -> i32 {
        self.minimum_cushion
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_at_thirty_fps_and_two_hundred_ms() {
        let metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        assert_eq!(metrics.average_fps(), 30);
        assert_eq!(metrics.average_latency(), 0.2);
        assert_eq!(metrics.minimum_cushion(), -1);
    }

    #[test]
    fn fps_sample_replaces_one_thirtieth() {
        let mut metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        // The first sample lands as soon as a second has passed since 0.
        metrics.do_per_frame_metrics(5, 1000, 0.0);
        // 30 - 30/30 + 0/30 = 29, computed in f32 as retail does.
        let expected = 30.0f32 - 30.0 / 30.0 + 0.0 / 30.0;
        assert_eq!(metrics.average_fps, expected);
        assert_eq!(metrics.average_fps(), 29);
        // Less than a second later: no new sample.
        metrics.do_per_frame_metrics(6, 1999, 0.0);
        assert_eq!(metrics.average_fps, expected);
    }

    /// Frame `f`'s frame info goes out at `sent` and is acked `rtt` ms on,
    /// the network updating every 100 ms meanwhile (no stall of ours).
    /// Frames count from 1000, past the warm-up.
    fn sample(metrics: &mut FrameMetrics, f: u32, sent: NetMillis, rtt: u32) {
        let f = f + 1000;
        metrics.note_update(sent);
        metrics.do_per_frame_metrics(f, sent, 30.0);
        for t in (sent..sent + rtt).step_by(100) {
            metrics.note_update(t);
        }
        metrics.note_update(sent + rtt);
        metrics.process_enhanced_latency_response(f, sent + rtt);
    }

    #[test]
    fn the_enhanced_latency_ignores_a_spike_of_a_second() {
        let mut metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        // Retail's starting average until anything is measured.
        assert_eq!(metrics.enhanced_latency(), 0.2);
        // Ten seconds of 80 ms round trips, with one of 120 ms each second.
        for f in 0..300u32 {
            let rtt = if f % 30 == 7 { 120 } else { 80 };
            sample(&mut metrics, f, 10_000 + f * 33, rtt);
        }
        assert_eq!(metrics.enhanced_latency(), 0.12);
        // A second of a peer's freeze or a dropout: 900 ms round trips,
        // acked across two seconds of the clock.
        for f in 300..330u32 {
            sample(&mut metrics, f, 10_000 + f * 33, 900);
        }
        assert_eq!(metrics.enhanced_latency(), 0.12);
        // Two more such seconds are no longer a spike: 900 ms, plus its
        // distance above the median second, capped.
        for f in 330..390u32 {
            sample(&mut metrics, f, 10_000 + f * 33, 900);
        }
        assert_eq!(metrics.enhanced_latency(), 1.0);
    }

    #[test]
    fn the_start_and_outages_are_not_sampled() {
        let mut metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        // The first frames wait for the slowest player to load.
        for f in 0..ENHANCED_WARMUP_FRAMES {
            metrics.note_update(1_000 + f * 33);
            metrics.do_per_frame_metrics(f, 1_000 + f * 33, 30.0);
            for t in (0..1_500).step_by(100) {
                metrics.note_update(1_000 + f * 33 + t);
            }
            metrics.process_enhanced_latency_response(f, 1_000 + f * 33 + 1_500);
        }
        assert_eq!(metrics.enhanced_latency(), 0.2);
        for f in 0..90u32 {
            sample(&mut metrics, f, 10_000 + f * 33, 40);
        }
        assert_eq!(metrics.enhanced_latency(), 0.04);
        // Three seconds of a dead player's acks, 3 s late after its rejoin.
        for f in 90..180u32 {
            sample(&mut metrics, f, 10_000 + f * 33, 3_000);
        }
        assert_eq!(metrics.enhanced_latency(), 0.04);
    }

    #[test]
    fn a_round_trip_across_our_own_stall_is_not_sampled() {
        let mut metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        for f in 0..90u32 {
            sample(&mut metrics, f, 1_000 + f * 33, 40);
        }
        assert_eq!(metrics.enhanced_latency(), 0.04);
        // We freeze for a second between sending frame 90's info and its
        // ack: 1040 ms measured our stall. Three such in a row change
        // nothing.
        for (i, f) in (1090..1093u32).enumerate() {
            let sent = 5_000 + i as u32 * 2_000;
            metrics.note_update(sent);
            metrics.do_per_frame_metrics(f, sent, 30.0);
            metrics.note_update(sent + 1_040);
            metrics.process_enhanced_latency_response(f, sent + 1_040);
        }
        assert_eq!(metrics.enhanced_latency(), 0.04);
    }

    #[test]
    fn latency_is_measured_from_the_frame_tick() {
        let mut metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        metrics.do_per_frame_metrics(3, 5000, 30.0);
        metrics.process_latency_response(3, 5100);
        let expected = 0.2f32 - 0.2 / 200.0 + 0.1 / 200.0;
        assert_eq!(metrics.average_latency(), expected);
    }

    #[test]
    fn cushion_minimum_resets_every_window() {
        let mut metrics = FrameMetrics::new(NetworkTiming::RETAIL);
        for c in [7, 5, 9, 8, 8, 8, 8, 8, 8] {
            metrics.add_cushion(c);
        }
        assert_eq!(metrics.minimum_cushion(), 5);
        // The tenth sample wraps the index to 0 and restarts the minimum.
        metrics.add_cushion(12);
        assert_eq!(metrics.minimum_cushion(), 12);
    }

    #[test]
    fn elapsed_wraps_like_time_t() {
        assert_eq!(elapsed_ms(5, u32::MAX - 4), 10);
        assert_eq!(elapsed_ms(0, 1), -1);
    }
}
