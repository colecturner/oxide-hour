//! A port of `Connection.cpp` and `User.cpp`: the outgoing queue to one
//! remote player, with retail's resend timer, ack latency average and
//! frame grouping.
//!
//! Retail's connections all hold a pointer to the one `Transport` and call
//! the global `timeGetTime()` and `GenerateNextCommandID()`. Here the
//! transport, the clock reading and the peer's [`CommandIdGenerator`] are
//! passed to the methods that use them.
//!
//! Times are retail's 32-bit `time_t` milliseconds; differences wrap like
//! retail's signed subtraction.

use crate::command::{command_requires_ack, CommandIdGenerator, SharedCommand};
use crate::command_list::{NetCommandList, NetCommandRef};
use crate::frame_metrics::NetMillis;
use crate::packet::NetPacket;
use crate::profile::{
    ENHANCED_MAX_FRAME_GROUPING_MS, ENHANCED_MIN_RETRY_MS, ENHANCED_REDUNDANT_AFTER_MS,
};
use crate::transport::Transport;

/// Port addition (the Enhanced mesh): the shortest wait before an
/// unacked direct copy is also sent through the packet router.
pub const MESH_HEDGE_MIN_MS: i32 = 100;
/// `MaxQuitFlushTime`: how long a quitting connection keeps retrying.
pub const MAX_QUIT_FLUSH_TIME: u32 = 30000;
/// `CONNECTION_LATENCY_HISTORY_LENGTH`.
pub const CONNECTION_LATENCY_HISTORY_LENGTH: usize = 200;

/// `User`: a player's name and address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct User {
    /// `m_name`, UTF-16.
    pub name: Vec<u16>,
    /// `m_ipaddr`, host order.
    pub ip_addr: u32,
    /// `m_port`.
    pub port: u16,
}

impl User {
    /// `User::User(UnicodeString name, UnsignedInt addr, UnsignedInt port)`.
    pub fn new(name: Vec<u16>, ip_addr: u32, port: u16) -> Self {
        Self {
            name,
            ip_addr,
            port,
        }
    }
}

/// `Connection`.
#[derive(Debug, Clone)]
pub struct Connection {
    is_quitting: bool,
    quit_time: u32,
    user: Option<User>,
    net_command_list: NetCommandList,
    /// `m_retryTime`: milliseconds before an unacked command is resent.
    retry_time: i32,
    average_latency: f32,
    latencies: [f32; CONNECTION_LATENCY_HISTORY_LENGTH],
    frame_grouping: i32,
    last_time_sent: i32,
    num_retries: i32,
    /// Not in retail: every resend since the connection was made (never
    /// reset), for soak measurements.
    total_retries: u64,
    retry_metrics_time: i32,
    /// Port addition: [`crate::profile::NetProfile::Enhanced`]'s grouping
    /// cap, adaptive resend and redundant resend are on.
    enhanced: bool,
    /// Enhanced: smoothed ack round trip, milliseconds (negative until the
    /// first sample).
    srtt: f32,
    /// Enhanced: smoothed round-trip deviation, milliseconds.
    rttvar: f32,
    /// Enhanced: the same estimator over the commands first sent since
    /// [`Connection::time_game_from`] only (a loading screen's acks wait
    /// for the slowest player to load, which is not the network), as
    /// (round trip, deviation, since); the round trip negative until the
    /// first sample.
    game_rtt: (f32, f32, Option<i32>),
    /// Port addition (the Enhanced mesh): copies packed once at the next
    /// [`Connection::do_send`] and never kept (a hedge's carrier through
    /// the packet router, which the sender resends on its own backoff).
    once: Vec<NetCommandRef>,
}

impl Default for Connection {
    fn default() -> Self {
        Self::new()
    }
}

impl Connection {
    /// `Connection::Connection` followed by `init`, as every retail caller
    /// does.
    pub fn new() -> Self {
        let mut connection = Self {
            is_quitting: false,
            quit_time: 0,
            user: None,
            net_command_list: NetCommandList::new(),
            retry_time: 2000,
            average_latency: 0.0,
            latencies: [0.0; CONNECTION_LATENCY_HISTORY_LENGTH],
            frame_grouping: 1,
            last_time_sent: 0,
            num_retries: 0,
            total_retries: 0,
            retry_metrics_time: 0,
            enhanced: false,
            srtt: -1.0,
            rttvar: 0.0,
            game_rtt: (-1.0, 0.0, None),
            once: Vec::new(),
        };
        connection.init();
        connection
    }

    /// `Connection::init`. `m_retryTime` keeps its constructor value.
    pub fn init(&mut self) {
        self.user = None;
        self.net_command_list.reset();
        self.once.clear();
        self.last_time_sent = 0;
        self.frame_grouping = 1;
        self.num_retries = 0;
        self.retry_metrics_time = 0;
        self.latencies = [0.0; CONNECTION_LATENCY_HISTORY_LENGTH];
        self.average_latency = 0.0;
        self.is_quitting = false;
        self.quit_time = 0;
    }

    /// `Connection::reset`.
    pub fn reset(&mut self) {
        self.init();
    }

    /// `setUser`.
    pub fn set_user(&mut self, user: User) {
        self.user = Some(user);
    }

    /// `getUser`.
    pub fn user(&self) -> Option<&User> {
        self.user.as_ref()
    }

    /// `setFrameGrouping`: the minimum milliseconds between packet sends
    /// (capped under the enhanced profile).
    pub fn set_frame_grouping(&mut self, frame_grouping: i32) {
        self.frame_grouping = if self.enhanced {
            frame_grouping.min(ENHANCED_MAX_FRAME_GROUPING_MS)
        } else {
            frame_grouping
        };
    }

    /// Switches the enhanced profile's sending on or off (see
    /// [`crate::profile`]); retail never calls this.
    pub fn set_enhanced(&mut self, enhanced: bool) {
        self.enhanced = enhanced;
        if enhanced {
            self.frame_grouping = self.frame_grouping.min(ENHANCED_MAX_FRAME_GROUPING_MS);
        }
    }

    /// Whether the enhanced profile is on.
    pub fn is_enhanced(&self) -> bool {
        self.enhanced
    }

    /// Enhanced: the resend timeout, `srtt + 4 * rttvar` plus the peer's
    /// ack grouping, within [`ENHANCED_MIN_RETRY_MS`] and retail's retry
    /// time. Retail: the fixed retry time.
    pub fn resend_timeout(&self) -> i32 {
        if !self.enhanced {
            return self.retry_time;
        }
        let rto = if self.srtt < 0.0 {
            250.0
        } else {
            self.srtt + 4.0 * self.rttvar + ENHANCED_MAX_FRAME_GROUPING_MS as f32
        };
        (rto as i32).clamp(ENHANCED_MIN_RETRY_MS, self.retry_time)
    }

    /// Enhanced: the smoothed ack round trip in milliseconds and its
    /// deviation, once measured.
    pub fn round_trip(&self) -> Option<(f32, f32)> {
        (self.srtt >= 0.0).then_some((self.srtt, self.rttvar))
    }

    /// Enhanced: times [`Connection::game_round_trip`] from the commands
    /// first sent at `now` or later.
    pub fn time_game_from(&mut self, now: i32) {
        self.game_rtt = (-1.0, 0.0, Some(now));
    }

    /// Enhanced: the smoothed round trip and its deviation in
    /// milliseconds over the commands first sent since
    /// [`Connection::time_game_from`], once measured.
    pub fn game_round_trip(&self) -> Option<(f32, f32)> {
        (self.game_rtt.0 >= 0.0).then_some((self.game_rtt.0, self.game_rtt.1))
    }

    /// Drops every queued command (a rejoining peer gets a fresh resend of
    /// what it needs instead of the dead process's backlog).
    pub fn clear_queue(&mut self) {
        self.net_command_list.reset();
    }

    /// The current frame grouping.
    pub fn frame_grouping(&self) -> i32 {
        self.frame_grouping
    }

    /// `m_numRetries`: commands resent since the retry window last
    /// restarted (every ten seconds, at a send; `doRetryMetrics`).
    pub fn num_retries(&self) -> i32 {
        self.num_retries
    }

    /// Not in retail: every resend since the connection was made.
    pub fn total_retries(&self) -> u64 {
        self.total_retries
    }

    /// `m_averageLatency`: the ack round trip average, in milliseconds.
    pub fn average_latency(&self) -> f32 {
        self.average_latency
    }

    /// `isQuitting`.
    pub fn is_quitting(&self) -> bool {
        self.is_quitting
    }

    /// `setQuitting`.
    pub fn set_quitting(&mut self, now: NetMillis) {
        self.is_quitting = true;
        self.quit_time = now;
    }

    /// `isQueueEmpty`.
    pub fn is_queue_empty(&self) -> bool {
        self.net_command_list.is_empty()
    }

    /// The queued commands, head first.
    pub fn queue(&self) -> &NetCommandList {
        &self.net_command_list
    }

    /// `Connection::sendNetCommandMsg`: queues `msg` for this player with
    /// `relay` as the set of players the receiver should pass it on to.
    /// A command too big for one packet is queued as wrapper chunks, so a
    /// retry resends one chunk rather than the whole command; the chunks
    /// take IDs from `ids` as retail's `GenerateNextCommandID` would.
    pub fn send_net_command_msg(
        &mut self,
        msg: &SharedCommand,
        relay: u8,
        ids: &mut CommandIdGenerator,
    ) {
        if self.is_quitting {
            return;
        }
        // Retail reuses one static packet to test whether the command fits.
        let mut packet = NetPacket::new();
        let fits = packet.add_command(&NetCommandRef::new(msg.clone()));
        if !fits {
            let mut original = NetCommandRef::new(msg.clone());
            original.relay = relay;
            for chunk in NetPacket::construct_big_command_packet_list(&original, ids) {
                for node in chunk.get_command_list().iter() {
                    // Retail sets the relay on the returned node without a
                    // NULL check; a duplicate is simply not queued here.
                    self.net_command_list
                        .add_message_with_relay(node.command.clone(), relay);
                }
            }
            return;
        }
        self.net_command_list
            .add_message_with_relay(msg.clone(), relay);
    }

    /// Port addition (the Enhanced mesh): how long a command may sit
    /// unacked before its copy also goes through the packet router, in
    /// milliseconds: twice the smoothed round trip and its deviation, or
    /// twice the resend timeout before any round trip is timed, and never
    /// under [`MESH_HEDGE_MIN_MS`].
    pub fn hedge_after(&self) -> i32 {
        let ms = match self.round_trip() {
            Some((srtt, rttvar)) => (2.0 * (srtt + rttvar)) as i32,
            None => 2 * self.resend_timeout(),
        };
        ms.max(MESH_HEDGE_MIN_MS)
    }

    /// Port addition (the Enhanced mesh): drops the queued copy of
    /// `(command_id, player)` without timing it: the packet router says
    /// this player has the command through its relayed copy, so the ack
    /// spans two links and is no sample of this one.
    pub fn forget(&mut self, command_id: u16, player: u32) -> Option<NetCommandRef> {
        let index = self
            .net_command_list
            .iter()
            .position(|node| node.command.id == command_id && node.command.player_id == player)?;
        Some(self.net_command_list.remove(index))
    }

    /// Port addition (the Enhanced mesh): `msg` for `relay`, packed once at
    /// the next [`Connection::do_send`] and not kept for resending, even
    /// when a copy of the same command is queued here already.
    pub fn send_once(&mut self, msg: &SharedCommand, relay: u8) {
        let mut node = NetCommandRef::new(msg.clone());
        node.relay = relay;
        self.once.push(node);
    }

    /// Port addition (the Enhanced mesh): the queued copies, to time and
    /// mark their hedges.
    pub fn queue_nodes_mut(&mut self) -> std::slice::IterMut<'_, NetCommandRef> {
        self.net_command_list.iter_mut()
    }

    /// The queue, to stage a test's send times.
    #[cfg(test)]
    pub(crate) fn queue_mut(&mut self) -> &mut NetCommandList {
        &mut self.net_command_list
    }

    /// The copies waiting to go out once, for tests.
    #[cfg(test)]
    pub(crate) fn once_queue(&self) -> &[NetCommandRef] {
        &self.once
    }

    /// `Connection::clearCommandsExceptFrom`.
    pub fn clear_commands_except_from(&mut self, player_index: u32) {
        let mut index = 0;
        while index < self.net_command_list.len() {
            let player = self
                .net_command_list
                .get(index)
                .map(|node| node.command.player_id);
            if player != Some(player_index) {
                self.net_command_list.remove(index);
            } else {
                index += 1;
            }
        }
    }

    /// `Connection::doSend`: packs every command that is due (never sent,
    /// or unacked for longer than the retry time) into packets for this
    /// player's address and queues them on `transport`. Commands that
    /// need no ack leave the queue once packed; acked ones stay until
    /// [`Connection::process_ack`]. Nothing is sent within the frame
    /// grouping of the last send. Returns the number of packets built.
    pub fn do_send(&mut self, transport: &mut Transport, now: NetMillis) -> u32 {
        let mut num_packets = 0;
        let cur_time = now as i32;
        let mut could_queue = true;

        // The fail-safe for a quitting player who never acks.
        if self.is_quitting && now > self.quit_time.wrapping_add(MAX_QUIT_FLUSH_TIME) {
            self.net_command_list.reset();
            return 0;
        }

        if cur_time.wrapping_sub(self.last_time_sent) < self.frame_grouping {
            return 0;
        }

        let (addr, port) = self
            .user
            .as_ref()
            .map(|user| (user.ip_addr, user.port))
            .unwrap_or((0, 0));

        // Enhanced: resend on the adaptive timeout, and once anything is due
        // (so a packet goes out anyway) let every command unacked for
        // `ENHANCED_REDUNDANT_AFTER_MS` ride along.
        let rto = self.resend_timeout();
        let retry_time = if self.enhanced {
            let any_due = self.net_command_list.iter().any(|node| {
                node.time_last_sent == -1 || cur_time.wrapping_sub(node.time_last_sent) > rto
            });
            if any_due {
                rto.min(ENHANCED_REDUNDANT_AFTER_MS)
            } else {
                rto
            }
        } else {
            self.retry_time
        };

        // The mesh's hedge carriers, once each.
        let once = std::mem::take(&mut self.once);
        let mut once = once.iter().peekable();
        while once.peek().is_some() && could_queue {
            let mut packet = NetPacket::new();
            packet.set_address(addr, port);
            packet.set_strict_repeats(self.enhanced);
            while let Some(node) = once.peek() {
                if !packet.add_command(node) {
                    break;
                }
                once.next();
            }
            if packet.num_commands() == 0 {
                // One that never fits a packet is dropped; its sender
                // hedges it again.
                once.next();
                continue;
            }
            num_packets += 1;
            could_queue = transport.queue_send(packet.addr(), packet.port(), packet.data());
            self.last_time_sent = cur_time;
        }

        let mut index = 0;
        while index < self.net_command_list.len() && could_queue {
            let mut packet = NetPacket::new();
            packet.set_address(addr, port);
            // Enhanced: a `Z` repeat never changes the player (see
            // `NetPacket::set_strict_repeats`).
            packet.set_strict_repeats(self.enhanced);
            let mut not_done = true;

            while index < self.net_command_list.len() && not_done {
                let mut removed = false;
                let node = self.net_command_list.get(index).expect("index in range");
                let time_last_sent = node.time_last_sent;
                if cur_time.wrapping_sub(time_last_sent) > retry_time || time_last_sent == -1 {
                    not_done = packet.add_command(node);
                    if not_done {
                        if command_requires_ack(node.command()) {
                            if time_last_sent != -1 {
                                self.num_retries += 1;
                                self.total_retries += 1;
                            }
                            self.do_retry_metrics(cur_time);
                            if let Some(node) = self.net_command_list.get_mut(index) {
                                // Enhanced: past its resend timeout, not a
                                // copy riding along in a packet going anyway.
                                if time_last_sent != -1
                                    && cur_time.wrapping_sub(time_last_sent) > rto
                                {
                                    node.rto_resent = true;
                                }
                                node.time_last_sent = cur_time;
                                if node.time_first_sent == -1 {
                                    node.time_first_sent = cur_time;
                                }
                            }
                        } else {
                            self.net_command_list.remove(index);
                            removed = true;
                        }
                    }
                }
                // Retail steps to the next node even when this one did not
                // fit, so it waits for the next doSend.
                if !removed {
                    index += 1;
                }
            }

            num_packets += 1;

            if packet.num_commands() > 0 {
                could_queue = transport.queue_send(packet.addr(), packet.port(), packet.data());
                self.last_time_sent = cur_time;
            }
        }

        num_packets
    }

    /// `Connection::processAck(commandID, originalPlayerID)`: removes the
    /// acked command from the queue, folds its round trip into the latency
    /// average and returns it.
    pub fn process_ack(
        &mut self,
        command_id: u16,
        original_player_id: u8,
        now: NetMillis,
    ) -> Option<NetCommandRef> {
        let index = self.net_command_list.iter().position(|node| {
            node.command.id == command_id && node.command.player_id == u32::from(original_player_id)
        })?;
        let node = self.net_command_list.get(index).expect("found index");
        let slot = usize::from(node.command.id) % CONNECTION_LATENCY_HISTORY_LENGTH;
        self.average_latency -= self.latencies[slot] / CONNECTION_LATENCY_HISTORY_LENGTH as f32;
        let lat = (now as i32).wrapping_sub(node.time_last_sent) as f32;
        self.average_latency += lat / CONNECTION_LATENCY_HISTORY_LENGTH as f32;
        self.latencies[slot] = lat;
        if self.enhanced && node.time_first_sent != -1 {
            // RFC 6298's estimator, timed from the first send so that a
            // redundant copy never makes the round trip look shorter.
            let sample = (now as i32).wrapping_sub(node.time_first_sent).max(0) as f32;
            rfc6298(&mut self.srtt, &mut self.rttvar, sample);
            if let (srtt, rttvar, Some(since)) = &mut self.game_rtt {
                if node.time_first_sent.wrapping_sub(*since) >= 0 {
                    rfc6298(srtt, rttvar, sample);
                }
            }
        }
        Some(self.net_command_list.remove(index))
    }

    /// `Connection::doRetryMetrics`: restarts the retry count every ten
    /// seconds. Retail's resulting retry-time tuning is commented out.
    fn do_retry_metrics(&mut self, cur_time: i32) {
        if cur_time.wrapping_sub(self.retry_metrics_time) > 10000 {
            self.retry_metrics_time = cur_time;
            self.num_retries = 0;
        }
    }
}

/// RFC 6298's smoothed round trip and deviation (`srtt` negative until the
/// first sample).
fn rfc6298(srtt: &mut f32, rttvar: &mut f32, sample: f32) {
    if *srtt < 0.0 {
        *srtt = sample;
        *rttvar = sample / 2.0;
    } else {
        *rttvar = 0.75 * *rttvar + 0.25 * (*srtt - sample).abs();
        *srtt = 0.875 * *srtt + 0.125 * sample;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{NetCommandBody, NetCommandMsg};

    fn frame_info(id: u16, frame: u32) -> SharedCommand {
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.id = id;
        msg.player_id = 1;
        msg.execution_frame = frame;
        msg.shared()
    }

    fn keep_alive() -> SharedCommand {
        let mut msg = NetCommandMsg::new(NetCommandBody::KeepAlive);
        msg.player_id = 1;
        msg.shared()
    }

    fn transport() -> Transport {
        let mut transport = Transport::new();
        transport
            .init(u32::from(std::net::Ipv4Addr::LOCALHOST), 0)
            .unwrap();
        transport
    }

    #[test]
    fn acked_commands_stay_until_acked_and_retry_after_two_seconds() {
        let mut ids = CommandIdGenerator::new();
        let mut connection = Connection::new();
        connection.set_user(User::new(Vec::new(), 0x7f00_0001, 9));
        connection.send_net_command_msg(&frame_info(5, 40), 0x01, &mut ids);
        connection.send_net_command_msg(&keep_alive(), 0x01, &mut ids);
        let mut transport = transport();

        assert_eq!(connection.do_send(&mut transport, 10_000), 1);
        assert_eq!(transport.pending_sends(), 1);
        // The keep-alive needs no ack and is gone; the frame info stays.
        assert_eq!(connection.queue().len(), 1);
        assert_eq!(connection.queue().first().unwrap().time_last_sent, 10_000);

        // Inside the retry time nothing is due: an empty packet is built
        // but not queued.
        assert_eq!(connection.do_send(&mut transport, 11_000), 1);
        assert_eq!(transport.pending_sends(), 1);
        assert_eq!(connection.do_send(&mut transport, 12_001), 1);
        assert_eq!(transport.pending_sends(), 2);

        let acked = connection.process_ack(5, 1, 12_101).unwrap();
        assert_eq!(acked.command.execution_frame, 40);
        assert!(connection.is_queue_empty());
        // 100 ms over a 200-entry history.
        assert_eq!(connection.average_latency(), 100.0 / 200.0);
    }

    #[test]
    fn the_game_round_trip_times_only_commands_sent_since_the_game_began() {
        let mut ids = CommandIdGenerator::new();
        let mut connection = Connection::new();
        connection.set_enhanced(true);
        connection.set_user(User::new(Vec::new(), 0x7f00_0001, 9));
        let mut transport = transport();
        // Sent on the loading screen, acked once the other player loaded.
        connection.send_net_command_msg(&frame_info(5, 40), 0x01, &mut ids);
        connection.do_send(&mut transport, 1_000);
        connection.time_game_from(2_000);
        connection.process_ack(5, 1, 4_000).unwrap();
        assert_eq!(connection.round_trip(), Some((3_000.0, 1_500.0)));
        assert_eq!(connection.game_round_trip(), None);
        // Sent in the game.
        connection.send_net_command_msg(&frame_info(6, 41), 0x01, &mut ids);
        connection.do_send(&mut transport, 4_100);
        connection.process_ack(6, 1, 4_160).unwrap();
        assert_eq!(connection.game_round_trip(), Some((60.0, 30.0)));
    }

    #[test]
    fn frame_grouping_holds_sends_back() {
        let mut ids = CommandIdGenerator::new();
        let mut connection = Connection::new();
        connection.set_user(User::new(Vec::new(), 0x7f00_0001, 9));
        connection.set_frame_grouping(100);
        let mut transport = transport();
        connection.send_net_command_msg(&keep_alive(), 0x01, &mut ids);
        connection.do_send(&mut transport, 1000);
        connection.send_net_command_msg(&keep_alive(), 0x01, &mut ids);
        assert_eq!(connection.do_send(&mut transport, 1050), 0);
        assert_eq!(connection.queue().len(), 1);
        assert_eq!(connection.do_send(&mut transport, 1100), 1);
        assert!(connection.is_queue_empty());
    }

    #[test]
    fn quitting_connection_drops_its_queue_after_thirty_seconds() {
        let mut ids = CommandIdGenerator::new();
        let mut connection = Connection::new();
        connection.send_net_command_msg(&frame_info(1, 1), 0, &mut ids);
        connection.set_quitting(500);
        // A quitting connection takes no new commands.
        connection.send_net_command_msg(&frame_info(2, 2), 0, &mut ids);
        assert_eq!(connection.queue().len(), 1);
        let mut transport = transport();
        assert_eq!(connection.do_send(&mut transport, 30_501), 0);
        assert!(connection.is_queue_empty());
    }
}
