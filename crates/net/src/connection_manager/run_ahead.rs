//! Run-ahead: the packet router's `updateRunAhead` from the players'
//! latency and frame-rate reports (`RunAheadMetrics`), and the Enhanced
//! profile's variant of it.

use super::{bit, ConnectionCore, MESH_RUN_AHEAD_MARGIN};
use crate::command::{NetCommandBody, NetCommandMsg, MAX_SLOTS};
use crate::connection::Connection;
use crate::frame_data::{MAX_FRAMES_AHEAD, MIN_RUNAHEAD};
use crate::profile::{enhanced_run_ahead, ENHANCED_MIN_RUN_AHEAD, ENHANCED_RUN_AHEAD_ROUNDS};

impl ConnectionCore {
    /// `processRunAheadMetrics`: fps reports are capped at 100.
    pub(super) fn process_run_ahead_metrics(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::RunAheadMetrics {
            average_latency,
            average_fps,
        } = msg.body
        else {
            return;
        };
        let player = msg.player_id;
        if (player as usize) < MAX_SLOTS && self.is_player_connected(player) {
            self.latency_averages[player as usize] = average_latency;
            self.fps_averages[player as usize] = average_fps.min(100);
        }
    }

    /// `updateRunAhead`: every `NetworkRunAheadMetricsTime` the packet
    /// router turns the players' latencies and frame rates into a new
    /// run-ahead and frame rate (the slowest player gets ten percent
    /// more), and everyone else reports their metrics to the router.
    pub fn update_run_ahead(
        &mut self,
        old_run_ahead: i32,
        frame_rate: i32,
        _did_self_slug: bool,
        next_execution_frame: i32,
    ) {
        let cur_time = self.now as i32;
        let last = self.run_ahead_last_time_sent;
        // Enhanced: a round a second rather than every five.
        let interval = if self.profile.is_enhanced() {
            self.timing.run_ahead_metrics_time / ENHANCED_RUN_AHEAD_ROUNDS
        } else {
            self.timing.run_ahead_metrics_time
        };
        if last != 0 && cur_time.wrapping_sub(last) <= interval {
            return;
        }
        // Enhanced: no round while the game stands still (a stall, the
        // disconnect screen): nothing new was timed, and held rounds would
        // let the run-ahead fall on old figures.
        if self.profile.is_enhanced()
            && last != 0
            && self.enhanced_round_frame == Some(self.logic_frame)
        {
            return;
        }
        self.enhanced_round_frame = Some(self.logic_frame);
        if last == 0 && self.profile.is_enhanced() {
            // The game's first round: the links are timed from here on.
            for connection in self.connections.iter_mut().flatten() {
                connection.time_game_from(cur_time);
            }
        }
        if self.local_slot == self.packet_router_slot {
            let local = self.local_slot as usize;
            if local < MAX_SLOTS {
                self.latency_averages[local] = self.metrics_latency();
                self.fps_averages[local] = self.frame_metrics.average_fps();
            }
            let (mut min_fps, min_fps_player) = self.get_minimum_fps();
            if min_fps >= (frame_rate * 9) / 10 && min_fps < frame_rate {
                min_fps = frame_rate;
            }
            if min_fps < 5 {
                min_fps = 5;
            }
            if min_fps > self.timing.frames_per_second_limit {
                min_fps = self.timing.frames_per_second_limit;
            }
            // `(getMaximumLatency() / 2.0) * (Real)minFps`: the double
            // literal makes this a double expression.
            let mut new_run_ahead =
                ((f64::from(self.get_maximum_latency()) / 2.0) * f64::from(min_fps as f32)) as i32;
            new_run_ahead += (new_run_ahead * self.timing.run_ahead_slack) / 100;
            if new_run_ahead < MIN_RUNAHEAD as i32 {
                new_run_ahead = MIN_RUNAHEAD as i32;
            }
            if new_run_ahead > (MAX_FRAMES_AHEAD / 2) as i32 {
                new_run_ahead = (MAX_FRAMES_AHEAD / 2) as i32;
            }
            if self.profile.is_enhanced() {
                // Each player's latency is its recurring end-to-end round
                // trip, its stalls and rare spikes left out
                // (`FrameMetrics::enhanced_latency`).
                let current = self.enhanced_run_ahead_sent.unwrap_or(old_run_ahead);
                if self.frame_metrics.has_enhanced_sample() {
                    // The mesh times single crossings, with no router hop
                    // to absorb a late one: a frame more.
                    let margin = if self.mesh { MESH_RUN_AHEAD_MARGIN } else { 0 };
                    let computed = (enhanced_run_ahead(
                        self.get_largest_latency(),
                        min_fps,
                        ENHANCED_MIN_RUN_AHEAD,
                        (MAX_FRAMES_AHEAD / 2) as i32,
                    ) + margin)
                        .min((MAX_FRAMES_AHEAD / 2) as i32);
                    // Up at once, down a frame a round after a few clean
                    // rounds, so a quiet spell does not drop the margin a
                    // jittery link needs ([`RunAheadHold`]).
                    new_run_ahead = self.enhanced_hold.next(computed, current);
                    self.enhanced_run_ahead_sent = Some(new_run_ahead);
                } else {
                    // A router that has timed no frame yet (a game's first
                    // seconds, a rejoined or new router) only raises it,
                    // from the ack round trips of its own connections.
                    let computed = enhanced_run_ahead(
                        self.connection_latency(),
                        min_fps,
                        ENHANCED_MIN_RUN_AHEAD,
                        (MAX_FRAMES_AHEAD / 2) as i32,
                    );
                    new_run_ahead = computed.max(current);
                    self.enhanced_run_ahead_sent = Some(new_run_ahead);
                }
            }

            // Enhanced: a round that changes nothing sends nothing (retail
            // sends every round, every five seconds).
            if self.profile.is_enhanced() {
                let decision = (new_run_ahead, min_fps, min_fps_player);
                if self.enhanced_last_decision == Some(decision) {
                    self.run_ahead_last_time_sent = cur_time;
                    return;
                }
                self.enhanced_last_decision = Some(decision);
            }

            // At least the old run-ahead past now, so frames whose counts
            // already went out under the old run-ahead get no extra command.
            let floor = self.logic_frame.wrapping_add(old_run_ahead as u32);
            let execution_frame = if (next_execution_frame as u32) > floor {
                next_execution_frame as u32
            } else {
                floor
            };

            let mut msg = self.local_msg(NetCommandBody::RunAhead {
                run_ahead: new_run_ahead as u16,
                frame_rate: min_fps as u8,
            });
            msg.execution_frame = execution_frame;
            let id = msg.id;
            let min_bit = bit(min_fps_player as u32);
            self.send_local_command(&msg.shared(), 0xff ^ min_bit);

            let mut new_min_fps = (min_fps * 11) / 10;
            if new_min_fps == min_fps {
                new_min_fps = min_fps + 1;
            }
            if new_min_fps > 30 {
                new_min_fps = 30;
            }
            // Both copies share one command ID so that frame data copied
            // between players by the disconnect screen stays consistent.
            let mut msg2 = NetCommandMsg::new(NetCommandBody::RunAhead {
                run_ahead: new_run_ahead as u16,
                frame_rate: new_min_fps as u8,
            });
            msg2.player_id = self.local_slot;
            msg2.id = id;
            msg2.execution_frame = execution_frame;
            self.send_local_command(&msg2.shared(), min_bit);
        } else {
            let msg = self.local_msg(NetCommandBody::RunAheadMetrics {
                average_latency: self.metrics_latency(),
                average_fps: self.frame_metrics.average_fps(),
            });
            let router = self.packet_router_slot;
            if let Some(connection) = self
                .connections
                .get_mut(router as usize)
                .and_then(Option::as_mut)
            {
                connection.send_net_command_msg(&msg.shared(), bit(router), &mut self.ids);
            }
        }
        self.run_ahead_last_time_sent = cur_time;
    }

    /// The latency this peer reports for the run-ahead: retail's average,
    /// or under the enhanced profile the round trip plus its jitter
    /// allowance (same field, same units).
    fn metrics_latency(&self) -> f32 {
        if self.profile.is_enhanced() {
            self.frame_metrics.enhanced_latency()
        } else {
            self.frame_metrics.average_latency()
        }
    }

    /// Enhanced: twice the largest latency, in place of retail's sum of the
    /// two largest. Each player's figure times its frame info's whole
    /// delivery (through the router to every other player and the ack
    /// back), so it already spans the relayed path that retail's sum of two
    /// links stands for. Doubled as retail's sum is, so the run-ahead is
    /// one such round trip and the pacer's half of it covers the delivery.
    /// Enhanced, before any frame is timed: [`Self::get_largest_latency`]'s
    /// figure from this router's own ack round trips since the game's
    /// first round ([`Connection::game_round_trip`]). A command between two
    /// other players crosses both their links, so the longest relayed round
    /// trip is the two longest links' round trips together; each is its
    /// smoothed figure plus its deviation, up to 100 ms more. Zero when no
    /// link has been timed.
    fn connection_latency(&self) -> f32 {
        let mut trips: Vec<f32> = self
            .connections
            .iter()
            .flatten()
            .filter_map(Connection::game_round_trip)
            .map(|(srtt, rttvar)| srtt + rttvar.min(100.0))
            .collect();
        trips.sort_unstable_by(|a, b| b.total_cmp(a));
        let relayed: f32 = trips.iter().take(2).sum();
        2.0 * relayed / 1000.0
    }

    fn get_largest_latency(&self) -> f32 {
        2.0 * (0..MAX_SLOTS)
            .filter(|&slot| self.is_player_connected(slot as u32))
            .map(|slot| self.latency_averages[slot])
            .fold(0.0, f32::max)
    }

    /// `getMaximumLatency`: the sum of the two largest latencies.
    fn get_maximum_latency(&self) -> f32 {
        let mut lat1: f32 = 0.0;
        let mut lat2: f32 = 0.0;
        for slot in 0..MAX_SLOTS {
            if self.is_player_connected(slot as u32) {
                let latency = self.latency_averages[slot];
                if latency != 0.0 {
                    if latency > lat1 {
                        lat2 = lat1;
                        lat1 = latency;
                    } else if latency > lat2 {
                        lat2 = latency;
                    }
                }
            }
        }
        lat1 + lat2
    }

    /// `getMinimumFps`: (fps, slot), -1 for both when nobody reported.
    pub(super) fn get_minimum_fps(&self) -> (i32, i32) {
        let mut min_fps = -1;
        let mut min_fps_player = -1;
        for slot in 0..MAX_SLOTS {
            if self.connections[slot].is_some() || slot as u32 == self.local_slot {
                let fps = self.fps_averages[slot];
                if fps != -1 && (min_fps == -1 || fps < min_fps) {
                    min_fps = fps;
                    min_fps_player = slot as i32;
                }
            }
        }
        (min_fps, min_fps_player)
    }

    /// `getMinimumCushion`, as the `UnsignedInt` retail returns (so "no
    /// cushion yet" is `u32::MAX`).
    pub fn get_minimum_cushion(&self) -> u32 {
        self.frame_metrics.minimum_cushion() as u32
    }

    /// `m_latencyAverages[slot]`: the latency (seconds) the slot last
    /// reported in its `RunAheadMetrics` (the router's own is its own
    /// figure); 0 for a bad slot. Only the packet router collects them.
    pub fn slot_average_latency(&self, slot: u32) -> f32 {
        self.latency_averages
            .get(slot as usize)
            .copied()
            .unwrap_or(0.0)
    }

    /// `getAverageFPS`.
    pub fn get_average_fps(&self) -> i32 {
        self.frame_metrics.average_fps()
    }

    /// `getSlotAverageFPS`: only the router knows other players' rates.
    pub fn get_slot_average_fps(&self, slot: i32) -> i32 {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return -1;
        }
        if self.packet_router_slot != self.local_slot && slot as u32 == self.local_slot {
            return -1;
        }
        self.fps_averages[slot as usize]
    }
}
