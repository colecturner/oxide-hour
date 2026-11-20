//! Sending local commands and routing remote ones: `sendLocalCommand`,
//! the stage-1 and stage-2 acks, relaying through the packet router, the
//! wrapper (large command) reassembly and the keep-alives.

use super::{bit, ConnectionCore};
use crate::command::{
    command_requires_ack, command_requires_direct_send, GameMessage, NetCommandBody, NetCommandMsg,
    NetCommandType, SharedCommand, MAX_SLOTS,
};
use crate::command_list::NetCommandRef;
use crate::frame_data::MAX_FRAMES_AHEAD;

impl ConnectionCore {
    /// `processWrapper`.
    pub(super) fn process_wrapper(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::Wrapper(wrapper) = &msg.body else {
            return;
        };
        let command_id = wrapper.wrapped_command_id;
        let local = self.local_slot as usize;
        let is_file = self.file_command_map.contains_key(&command_id);
        let mut orig_progress = 0;
        if is_file && local < MAX_SLOTS {
            orig_progress = *self.file_progress_map[local].entry(command_id).or_insert(0);
        }

        self.net_command_wrapper_list.process_wrapper(msg);

        if is_file && local < MAX_SLOTS {
            let new_progress = self.net_command_wrapper_list.percent_complete(command_id);
            if new_progress > orig_progress && new_progress < 100 {
                self.file_progress_map[local].insert(command_id, new_progress);
                let progress_mask = 0xff ^ bit(self.local_slot);
                let progress = self.local_msg(NetCommandBody::FileProgress {
                    file_id: command_id,
                    progress: new_progress,
                });
                let progress = progress.shared();
                self.send_local_command(&progress, progress_mask);
                self.process_file_progress(&progress);
            }
        }
    }

    /// `processAckStage1`: the acking player has the command, so stop
    /// resending it to them.
    fn process_ack_stage1(&mut self, msg: &NetCommandMsg) {
        let Some(ack) = msg.body.ack() else {
            return;
        };
        let now = self.now;
        // The mesh: an ack the router passes on (it names the player who
        // acked the router's relayed copy, not the hop) clears our direct
        // copy to that player untimed, as it spans two links.
        let via_router = self.mesh
            && self.local_slot != self.packet_router_slot
            && self.ack_hop.is_some_and(|hop| hop != msg.player_id);
        if via_router {
            let slot = msg.player_id;
            let dead_after = self.connection_mut(slot).and_then(|connection| {
                connection
                    .forget(ack.command_id, u32::from(ack.original_player_id))
                    .map(|_| Self::mesh_dead_after(connection.hedge_after()))
            });
            // A peer reached only through the router, with no direct ack,
            // for as long as a dead path takes: route it (a one-way block
            // never leaves a copy unacked that long, as every hedge lands).
            if let (Some(dead_after), Some(at)) =
                (dead_after, self.mesh_direct_ack_at.get_mut(slot as usize))
            {
                let now = now as i32;
                if *at == 0 {
                    *at = now;
                } else if now.wrapping_sub(*at) > dead_after {
                    self.mesh_routed |= bit(slot);
                }
            }
            return;
        }
        let acked = self
            .connection_mut(msg.player_id)
            .and_then(|c| c.process_ack(ack.command_id, ack.original_player_id, now));
        if let Some(node) = acked {
            // The mesh: a direct copy (relay just the acker) acked, so that
            // pair's direct path works again.
            let direct = node.relay == bit(msg.player_id);
            if direct && node.command.player_id == self.local_slot {
                self.mesh_routed &= !bit(msg.player_id);
                if let Some(at) = self.mesh_direct_ack_at.get_mut(msg.player_id as usize) {
                    *at = now as i32;
                }
            }
            // The mesh router: the acker has another player's command
            // through us, so its sender may stop sending its own direct copy
            // to them. Only an ack naming the player who has the command
            // clears a copy owed to them, so a late or doubled ack is
            // harmless.
            let origin = node.command.player_id;
            if self.mesh
                && self.local_slot == self.packet_router_slot
                && origin != self.local_slot
                && origin != msg.player_id
                && node.command.command_type().is_synchronized()
            {
                if let Some(mut pass) =
                    NetCommandMsg::ack_for(NetCommandType::AckStage1, &node.command)
                {
                    pass.player_id = msg.player_id;
                    if let Some(connection) = self
                        .connections
                        .get_mut(origin as usize)
                        .and_then(Option::as_mut)
                    {
                        connection.send_net_command_msg(&pass.shared(), bit(origin), &mut self.ids);
                    }
                }
            }
            if node.command.command_type() == NetCommandType::FrameInfo {
                let frame = node.command.execution_frame;
                self.frame_metrics.process_latency_response(frame, now);
                // Enhanced: the router's own frame info reaches each player
                // straight, so each stage-1 ack times a whole delivery.
                // (Everyone else's is timed at stage 2.) The mesh: each
                // direct copy times that pair's delivery, and the frame's
                // figure is the slowest pair's. A copy resent after its
                // resend timeout, or hedged, is not timed (Karn's rule):
                // the hedge or a later copy delivered it. A copy that only
                // rode along in a packet going anyway still times one
                // crossing.
                let resent = node.rto_resent || node.hedges > 0;
                if self.profile.is_enhanced()
                    && node.command.player_id == self.local_slot
                    && (self.local_slot == self.packet_router_slot
                        || (self.mesh && direct && !resent))
                {
                    self.frame_metrics
                        .process_enhanced_latency_response(frame, now);
                }
            }
        }
    }

    /// `processAckStage2`: every recipient has the command, so the
    /// originator can forget it and the router can stop tracking it.
    fn process_ack_stage2(&mut self, msg: &NetCommandMsg) {
        let ack = match &msg.body {
            NetCommandBody::AckStage2(ack) | NetCommandBody::AckBoth(ack) => *ack,
            _ => return,
        };
        // The mesh: only the router's stage 2 says a hedge reached
        // everyone. A peer's `AckBoth` for its direct copy names the same
        // id and sender, and taken as one it would drop the hedge and the
        // direct copies still owed to the others.
        let from_router = msg.player_id == self.packet_router_slot;
        let hedge_ack = !self.mesh || self.local_slot == self.packet_router_slot || from_router;
        if let Some(index) = self
            .pending_commands
            .find_message_by_id(ack.command_id, ack.original_player_id)
            .filter(|_| hedge_ack)
        {
            // The mesh: this clears only the router's copy for the peers
            // routed when it was sent. A direct copy is owed until an ack
            // naming its player ([`ConnectionCore::process_ack_stage1`]).
            let node = self.pending_commands.remove(index);
            // Enhanced: every player now has our frame info, through the
            // router; the round trip spans the relayed path. (The mesh
            // times each direct copy at stage 1, and a frame sent through
            // the router for a pair that needs it here, so the run-ahead
            // covers that path.)
            let frame = node.command.execution_frame;
            if self.profile.is_enhanced()
                && node.command.command_type() == NetCommandType::FrameInfo
                && node.command.player_id == self.local_slot
                && (!self.mesh
                    || self.mesh_routed_frames[(frame % MAX_FRAMES_AHEAD) as usize] == frame)
            {
                let now = self.now;
                self.frame_metrics
                    .process_enhanced_latency_response(node.command.execution_frame, now);
            }
        }
        if let Some(index) = self
            .relayed_commands
            .find_message_by_id(ack.command_id, ack.original_player_id)
        {
            let node = self.relayed_commands.get_mut(index).expect("found index");
            let relay = node.relay & !bit(msg.player_id);
            if relay == 0 {
                let node = self.relayed_commands.remove(index);
                let ack_msg = NetCommandMsg::ack_for(NetCommandType::AckStage2, &node.command)
                    .expect("ack type")
                    .shared();
                let original = ack.original_player_id;
                self.send_local_command(&ack_msg, bit(u32::from(original)));
            } else {
                node.relay = relay;
            }
        }
    }

    /// `processAck`.
    pub(super) fn process_ack(&mut self, msg: &NetCommandMsg) {
        let command_type = msg.command_type();
        if matches!(
            command_type,
            NetCommandType::AckStage1 | NetCommandType::AckBoth
        ) {
            self.process_ack_stage1(msg);
        }
        if matches!(
            command_type,
            NetCommandType::AckStage2 | NetCommandType::AckBoth
        ) {
            self.process_ack_stage2(msg);
        }
    }

    /// `ackCommand`: a stage-1 ack while the command still has to reach
    /// other players through us, else an ack of both stages. `hop` is the
    /// slot the packet came from, when known.
    ///
    /// Retail acks to the router, or to the originator for direct-send
    /// commands (and when we are the router). A copy of another player's
    /// command that a third player sent us straight (a frame resent to
    /// whoever is behind, the frames a rejoiner missed) sits in that third
    /// player's queue, which those acks never reach, so it is resent until
    /// the game ends. The enhanced profile acks such a copy (stage 1) to
    /// the player who sent it instead.
    pub(super) fn ack_command(&mut self, node: &NetCommandRef, hop: Option<u32>) {
        let msg = node.command();
        let sender = msg.player_id;
        let router = self.packet_router_slot;
        let retail_target = if command_requires_direct_send(msg) || self.local_slot == router {
            sender
        } else {
            router
        };
        if let Some(hop) = hop.filter(|&hop| self.profile.is_enhanced() && hop != retail_target) {
            let mut ack = NetCommandMsg::ack_for(NetCommandType::AckStage1, msg).expect("ack type");
            ack.player_id = self.local_slot;
            if let Some(connection) = self
                .connections
                .get_mut(hop as usize)
                .and_then(Option::as_mut)
            {
                connection.send_net_command_msg(&ack.shared(), bit(hop), &mut self.ids);
            }
            return;
        }
        let mut send_relay: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if self.live_connection(slot) {
                send_relay |= bit(slot);
            }
        }
        send_relay &= node.relay;
        // The mesh: a synchronised command for the router alone is a
        // direct copy, which has no stage 2. An `AckBoth` for it would
        // reach its sender as the stage 2 of a hedge of the same command
        // (acks name only the id and the sender) and drop that hedge's
        // pending entry and the direct copies it covers, though the router
        // never relayed it.
        let direct_copy = self.mesh
            && self.local_slot == router
            && msg.command_type().is_synchronized()
            && node.relay & !bit(self.local_slot) == 0;
        let ack_type = if send_relay == 0 && !direct_copy {
            NetCommandType::AckBoth
        } else {
            NetCommandType::AckStage1
        };
        let mut ack = NetCommandMsg::ack_for(ack_type, msg).expect("ack type");
        ack.player_id = self.local_slot;
        let ack = ack.shared();

        if command_requires_direct_send(msg) && command_requires_ack(msg) {
            if let Some(connection) = self
                .connections
                .get_mut(sender as usize)
                .and_then(Option::as_mut)
            {
                connection.send_net_command_msg(&ack, bit(sender), &mut self.ids);
            }
        } else {
            let router = self.packet_router_slot;
            if (router as usize) < MAX_SLOTS {
                if let Some(connection) = self.connections[router as usize].as_mut() {
                    connection.send_net_command_msg(&ack, bit(router), &mut self.ids);
                } else if self.local_slot == router {
                    if let Some(connection) = self
                        .connections
                        .get_mut(sender as usize)
                        .and_then(Option::as_mut)
                    {
                        connection.send_net_command_msg(&ack, bit(sender), &mut self.ids);
                    }
                }
            }
        }
    }

    /// `sendRemoteCommand`: files a command addressed to us under its
    /// sender and passes it on to everyone else in its relay. Also
    /// measures the packet arrival cushion: how many frames early a
    /// command completed its frame.
    pub(super) fn send_remote_command(&mut self, node: &NetCommandRef) {
        let command = node.command.clone();
        let relay = node.relay;
        let command_type = command.command_type();
        let sender = command.player_id;
        if relay & bit(self.local_slot) != 0 && command_type.is_synchronized() {
            if let Some(data) = self.frame_data_mut(sender) {
                data.add_net_command_msg(command.clone());
            }
        }

        let mut actual_relay: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) != 0 && self.live_connection(slot) {
                if let Some(connection) = self.connections[slot as usize].as_mut() {
                    connection.send_net_command_msg(&command, bit(slot), &mut self.ids);
                }
                actual_relay |= bit(slot);
            }
        }

        if actual_relay != 0 && command_requires_ack(&command) {
            self.relayed_commands
                .add_message_with_relay(command.clone(), actual_relay);
        }

        if command_type.is_synchronized() && self.all_commands_ready(command.execution_frame, true)
        {
            let cushion = command.execution_frame.wrapping_sub(self.logic_frame);
            if cushion < self.smallest_packet_arrival_cushion
                || self.smallest_packet_arrival_cushion == u32::MAX
            {
                self.smallest_packet_arrival_cushion = cushion;
            }
            self.frame_metrics.add_cushion(cushion as i32);
        }
    }

    /// Port addition (Enhanced, [`ConnectionManager::process_net_command`]):
    /// relays a synchronised command for a frame we have already run to
    /// the other players it is for, as [`ConnectionCore::send_remote_command`]
    /// would, but neither adds it to our frame data nor counts its
    /// cushion. Only a router relays: a command sent straight to us names
    /// no one else.
    pub(super) fn forward_stale_command(&mut self, node: &NetCommandRef) {
        let relay = node.relay & !bit(self.local_slot);
        let mut actual_relay: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) != 0 && self.live_connection(slot) {
                if let Some(connection) = self.connections[slot as usize].as_mut() {
                    connection.send_net_command_msg(&node.command, bit(slot), &mut self.ids);
                }
                actual_relay |= bit(slot);
            }
        }
        if actual_relay != 0 && command_requires_ack(&node.command) {
            self.relayed_commands
                .add_message_with_relay(node.command.clone(), actual_relay);
        }
    }

    /// `sendLocalGameMessage`.
    pub fn send_local_game_message(&mut self, message: &GameMessage, frame: u32) {
        let current_id = self.next_id();
        let mut msg = NetCommandMsg::game_command(message.clone());
        msg.execution_frame = frame;
        msg.player_id = self.local_slot;
        msg.id = current_id;
        self.send_local_command(&msg.shared(), 0xff);
    }

    /// `sendLocalCommand`: a local command to everyone in `relay`, via the
    /// packet router (which is us, or the connection to it). Commands we
    /// send through a remote router stay pending until it confirms every
    /// recipient has them.
    pub fn send_local_command(&mut self, msg: &SharedCommand, relay: u8) {
        let router = self.packet_router_slot;
        if command_requires_direct_send(msg)
            || router as usize >= MAX_SLOTS
            || self.connections[router as usize].is_none()
        {
            self.send_local_command_direct(msg, relay);
            return;
        }
        let local = self.local_slot;
        if relay & bit(local) != 0 {
            if let Some(data) = self.frame_data_mut(local) {
                data.add_net_command_msg(msg.clone());
            }
        }
        if local == router {
            for slot in 0..MAX_SLOTS as u32 {
                if self.live_connection(slot) && relay & bit(slot) != 0 {
                    if let Some(connection) = self.connections[slot as usize].as_mut() {
                        connection.send_net_command_msg(msg, bit(slot), &mut self.ids);
                    }
                }
            }
        } else {
            let temp_relay = relay & !bit(local);
            if self.mesh && msg.command_type().is_synchronized() {
                self.send_mesh_command(msg, temp_relay);
                return;
            }
            if let Some(connection) = self.connections[router as usize].as_mut() {
                connection.send_net_command_msg(msg, temp_relay, &mut self.ids);
            }
            if command_requires_ack(msg) {
                self.pending_commands
                    .add_message_with_relay(msg.clone(), temp_relay);
            }
        }
    }

    /// `sendLocalCommandDirect`: straight to each player in `relay`.
    pub fn send_local_command_direct(&mut self, msg: &SharedCommand, relay: u8) {
        let local = self.local_slot;
        if relay & bit(local) != 0 && msg.command_type().is_synchronized() {
            if let Some(data) = self.frame_data_mut(local) {
                data.add_net_command_msg(msg.clone());
            }
        }
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) != 0 && self.live_connection(slot) {
                if let Some(connection) = self.connections[slot as usize].as_mut() {
                    connection.send_net_command_msg(msg, bit(slot), &mut self.ids);
                }
            }
        }
    }

    /// `doKeepAlive`: one keep-alive per connection per second, slot by
    /// slot.
    pub(super) fn do_keep_alive(&mut self) {
        let cur_time = self.now as i32;
        if self.keep_alive_start_time == 0 {
            self.keep_alive_start_time = cur_time;
            return;
        }
        let num_seconds = cur_time.wrapping_sub(self.keep_alive_start_time) / 1000;
        while (self.keep_alive_next_index as i32) <= num_seconds
            && self.keep_alive_next_index < MAX_SLOTS
        {
            let slot = self.keep_alive_next_index;
            if self.connections[slot].is_some() {
                let msg = self.local_msg(NetCommandBody::KeepAlive).shared();
                self.send_local_command_direct(&msg, bit(slot as u32));
            }
            self.keep_alive_next_index += 1;
        }
        if self.keep_alive_next_index == MAX_SLOTS {
            self.keep_alive_next_index = 0;
            self.keep_alive_start_time = cur_time;
        }
    }

    /// `flushConnections`: sends everything queued right now.
    pub fn flush_connections(&mut self) {
        let now = self.now;
        if let Some(transport) = self.transport.as_mut() {
            for connection in self.connections.iter_mut().flatten() {
                connection.do_send(transport, now);
            }
            transport.do_send();
        }
    }

    /// `resendPendingCommands`: after the router changes.
    pub fn resend_pending_commands(&mut self) {
        let pending: Vec<NetCommandRef> = self.pending_commands.iter().cloned().collect();
        for node in pending {
            self.send_local_command(&node.command, node.relay);
        }
    }
}
