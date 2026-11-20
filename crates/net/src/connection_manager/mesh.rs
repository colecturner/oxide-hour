//! Port addition, the Enhanced mesh ([`crate::profile::CAP_MESH`]): a
//! synchronised command goes straight to every peer, and through the
//! packet router only as a hedge when a direct copy stays unacked or a
//! peer's direct path looks dead.

use std::collections::BTreeMap;

use super::{bit, ConnectionCore, MESH_DEAD_MIN_MS, MESH_HEDGE_RETRY_MS, MESH_PROBE_MS};
use crate::command::{command_requires_ack, NetCommandType, SharedCommand, MAX_SLOTS};
use crate::frame_data::MAX_FRAMES_AHEAD;

impl ConnectionCore {
    /// Port addition (the Enhanced mesh): a synchronised local command
    /// straight to each live player in `relay` (the router too), relay
    /// `bit(player)`, so it crosses one link. Frame completion counts each
    /// sender's commands against its own `FrameInfo`, and a copy that
    /// arrives twice is dropped by `(player, id)`, so the path never
    /// matters to lockstep. Each direct copy is owed until its player acks
    /// it, straight or through the router; one left unacked also goes
    /// through the router ([`ConnectionCore::hedge_direct_commands`]). A
    /// peer whose direct path is dead, and a leave (nobody is left to hedge
    /// it after), go through the router at once, in the router's own copy.
    pub(super) fn send_mesh_command(&mut self, msg: &SharedCommand, relay: u8) {
        let router = self.packet_router_slot;
        let router_live = (router as usize) < MAX_SLOTS && self.live_connection(router);
        let now = self.now as i32;
        let mut sent: u8 = 0;
        let mut routed: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) == 0 || !self.live_connection(slot) || slot == router {
                continue;
            }
            // A peer the direct path has been dead to goes through the
            // router, with a direct probe now and then to find it healed.
            if router_live && self.mesh_routed & bit(slot) != 0 {
                routed |= bit(slot);
                if now.wrapping_sub(self.mesh_probe_at[slot as usize]) < MESH_PROBE_MS {
                    continue;
                }
                self.mesh_probe_at[slot as usize] = now;
            }
            if let Some(connection) = self.connections[slot as usize].as_mut() {
                connection.send_net_command_msg(msg, bit(slot), &mut self.ids);
                sent |= bit(slot);
            }
        }
        let leave = msg.command_type() == NetCommandType::PlayerLeave;
        if leave && router_live {
            routed |= sent;
        }
        if !router_live {
            routed = 0;
        }
        // The router's copy: for the router itself, and relayed by it to
        // the routed peers.
        let router_mask = (relay & bit(router) & if router_live { 0xff } else { 0 }) | routed;
        if router_mask != 0 {
            if let Some(connection) = self.connections[router as usize].as_mut() {
                connection.send_net_command_msg(msg, router_mask, &mut self.ids);
            }
        }
        if !command_requires_ack(msg) {
            return;
        }
        if routed != 0 {
            // As in the star: pending until the router's stage 2, and sent
            // again through a new router if this one leaves.
            self.pending_commands
                .add_message_with_relay(msg.clone(), routed);
            if msg.command_type() == NetCommandType::FrameInfo {
                let frame = msg.execution_frame;
                self.mesh_routed_frames[(frame % MAX_FRAMES_AHEAD) as usize] = frame;
            }
        }
        // Our own leave: everything still unacked goes through the router
        // too, as our last frames must reach everyone before we go.
        if leave && msg.player_id == self.local_slot {
            self.hedge_unacked(true);
        }
    }

    /// The mesh: how long a peer's direct path may go without any direct
    /// ack, with a copy unacked as long, before new commands to it go
    /// through the router.
    pub(super) fn mesh_dead_after(hedge_after: i32) -> i32 {
        (4 * hedge_after).max(MESH_DEAD_MIN_MS)
    }

    /// Port addition (the Enhanced mesh), each network update: a direct
    /// copy of one of our synchronised commands unacked past its pair's
    /// [`Connection::hedge_after`] also goes through the router, once, to
    /// the players whose copies are overdue. A stateless hedge: the router
    /// relays it reliably, the direct copy stays owed until an ack naming
    /// its player, and a hedge that went missing is sent again after twice
    /// the wait, then four times, up to [`MESH_HEDGE_RETRY_MS`].
    pub(super) fn hedge_direct_commands(&mut self) {
        self.hedge_unacked(false);
    }

    /// [`ConnectionCore::hedge_direct_commands`]; `all` hedges every
    /// unacked direct copy at once, overdue or not (a quit, after which
    /// nobody is left to hedge).
    pub(super) fn hedge_unacked(&mut self, all: bool) {
        if !self.mesh {
            return;
        }
        let local = self.local_slot;
        let router = self.packet_router_slot;
        if local == router || router as usize >= MAX_SLOTS || !self.live_connection(router) {
            return;
        }
        let now = self.now as i32;
        // command id -> (command, overdue mask)
        let mut overdue: BTreeMap<u16, (SharedCommand, u8)> = BTreeMap::new();
        let mut dead: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if slot == local || slot == router || !self.live_connection(slot) {
                continue;
            }
            let last_ack = self.mesh_direct_ack_at[slot as usize];
            let Some(connection) = self.connections[slot as usize].as_mut() else {
                continue;
            };
            let after = connection.hedge_after();
            let dead_after = Self::mesh_dead_after(after);
            for node in connection.queue_nodes_mut() {
                let msg = &node.command;
                if msg.player_id != local
                    || !msg.command_type().is_synchronized()
                    || !command_requires_ack(msg)
                    || (node.time_first_sent == -1 && !all)
                {
                    continue;
                }
                let age = now.wrapping_sub(node.time_first_sent);
                if node.time_first_sent != -1
                    && age > dead_after
                    && now.wrapping_sub(last_ack) > dead_after
                {
                    dead |= bit(slot);
                }
                let due = all
                    || (age > after
                        && (node.hedges == 0 || {
                            let wait = (after << node.hedges.min(4)).min(MESH_HEDGE_RETRY_MS);
                            now.wrapping_sub(node.hedged_at) > wait
                        }));
                if !due {
                    continue;
                }
                node.hedged_at = now;
                node.hedges = node.hedges.saturating_add(1);
                overdue.entry(msg.id).or_insert_with(|| (msg.clone(), 0)).1 |= bit(slot);
            }
        }
        if !all {
            self.mesh_routed |= dead;
        }
        if let Some(connection) = self.connections[router as usize].as_mut() {
            for (_, (msg, mask)) in overdue {
                connection.send_once(&msg, mask);
            }
        }
    }
}
