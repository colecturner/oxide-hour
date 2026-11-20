//! Players leaving: frame-synchronised leaves, dropping a player's
//! connection, the packet router fallback plan, and the Enhanced
//! profile's deferred leave for a player who quit abruptly.

use super::{ConnectionCore, NetEvent, NO_SLOT};
use crate::command::{NetCommandBody, NetCommandMsg, PlayerLeaveCode, MAX_SLOTS};
use crate::connection::Connection;
use crate::frame_data::FRAMES_TO_KEEP;

impl ConnectionCore {
    /// `processPlayerLeave`: a frame-synchronised leave. The leaver's
    /// frame data survives `FRAMES_TO_KEEP` more frames so it can still be
    /// resent to players who are behind.
    pub fn process_player_leave(&mut self, msg: &NetCommandMsg) -> PlayerLeaveCode {
        let NetCommandBody::PlayerLeave { leaving_player_id } = msg.body else {
            return PlayerLeaveCode::Unknown;
        };
        let player_id = u32::from(leaving_player_id);
        let now = self.now;
        let local = self.local_slot;
        if player_id != local {
            if let Some(connection) = self.connection_mut(player_id) {
                connection.set_quitting(now);
            }
        }
        let quit_frame = self.logic_frame + FRAMES_TO_KEEP + 1;
        if player_id != local {
            if let Some(data) = self.frame_data_mut(player_id) {
                if !data.is_quitting() {
                    data.set_quit_frame(quit_frame);
                }
            }
        }
        if player_id == local {
            for connection in self.connections.iter_mut().flatten() {
                connection.clear_commands_except_from(local);
                connection.set_quitting(now);
            }
        }
        let code = self.disconnect_player(player_id);
        if code == PlayerLeaveCode::PacketRouter {
            self.resend_pending_commands();
        }
        code
    }

    /// `getPacketRouterFallbackSlot`.
    pub fn get_packet_router_fallback_slot(&self, packet_router_number: i32) -> u32 {
        if (0..MAX_SLOTS as i32).contains(&packet_router_number) {
            return self.packet_router_fallback[packet_router_number as usize];
        }
        MAX_SLOTS as u32
    }

    /// `getPacketRouterSlot`.
    pub fn packet_router_slot(&self) -> u32 {
        self.packet_router_slot
    }

    /// `areAllQueuesEmpty` (and `canILeave`).
    pub fn are_all_queues_empty(&self) -> bool {
        self.connections
            .iter()
            .flatten()
            .all(Connection::is_queue_empty)
    }

    /// `handleLocalPlayerLeaving`: tells everyone (and ourselves) that we
    /// leave on `frame`.
    pub fn handle_local_player_leaving(&mut self, frame: u32) {
        let mut msg = self.local_msg(NetCommandBody::PlayerLeave {
            leaving_player_id: self.local_slot as u8,
        });
        msg.execution_frame = frame;
        self.send_local_command(&msg.shared(), 0xff);
    }

    /// `disconnectPlayer`: drops a player's connection and frame data
    /// (unless they are still flushing a leave), moves the packet router
    /// down the fallback plan if it was them, and takes them out of the
    /// plan.
    pub fn disconnect_player(&mut self, slot: u32) -> PlayerLeaveCode {
        let mut retval = PlayerLeaveCode::Client;
        if slot as usize >= MAX_SLOTS {
            return PlayerLeaveCode::Unknown;
        }
        let index = slot as usize;
        if self.last_frame_in_game[index] == 0 {
            self.last_frame_in_game[index] = self.logic_frame;
            self.events.push(NetEvent::SlotLastFrameInGame {
                slot,
                frame: self.logic_frame,
            });
        }

        let name = self.get_player_name(slot);
        if !name.is_empty() && self.connections[index].is_some() {
            self.events.push(NetEvent::PlayerLeftGame { slot, name });
        }

        if self.frame_data[index]
            .as_ref()
            .is_some_and(|data| !data.is_quitting())
        {
            self.frame_data[index] = None;
        }
        if self.connections[index]
            .as_ref()
            .is_some_and(|c| !c.is_quitting())
        {
            self.connections[index] = None;
        }
        // Port addition: the player is gone however it went.
        self.deferred_leave[index] = None;

        if self.leave_packet_router_plan(slot) {
            retval = PlayerLeaveCode::PacketRouter;
        }
        if self.local_slot == slot {
            retval = PlayerLeaveCode::Local;
        }
        retval
    }

    /// The packet-router half of `disconnectPlayer`: if `slot` routes,
    /// the next in the fallback plan takes over; then `slot` leaves the
    /// plan. Returns whether `slot` was the router.
    fn leave_packet_router_plan(&mut self, slot: u32) -> bool {
        let mut was_router = false;
        if slot == self.packet_router_slot {
            let mut fallback = 0;
            while fallback < MAX_SLOTS - 1 && self.packet_router_fallback[fallback] != slot {
                fallback += 1;
            }
            fallback += 1;
            // Retail reads one past the array when the router was last.
            self.packet_router_slot = self
                .packet_router_fallback
                .get(fallback)
                .copied()
                .unwrap_or(NO_SLOT);
            was_router = true;
        }

        let mut fallback = 0;
        while fallback < MAX_SLOTS && self.packet_router_fallback[fallback] != slot {
            fallback += 1;
        }
        for i in fallback..MAX_SLOTS - 1 {
            self.packet_router_fallback[i] = self.packet_router_fallback[i + 1];
        }
        self.packet_router_fallback[MAX_SLOTS - 1] = NO_SLOT;
        was_router
    }

    /// Port addition ([`NetProfile::Enhanced`]): `slot` quit abruptly
    /// (`quitGame`'s `DisconnectPlayer` about itself), having sent its
    /// command counts up to `last_frame`.
    ///
    /// Retail drops the player's frame data on the spot
    /// (`DisconnectManager::processDisconnectPlayer`), so a survivor that
    /// is behind loses the commands the player sent for frames the
    /// survivors ahead have already executed with them: a desync. Here
    /// every survivor keeps requiring the player's commands up to
    /// `last_frame` (they are in flight or being resent by its quitting
    /// connections) and drops the player on the first frame after it
    /// ([`ConnectionManager::update`]), so all of them execute the same
    /// commands. The packet router hands over at once, as retail's does,
    /// so the survivors' commands keep moving.
    ///
    /// [`NetProfile::Enhanced`]: crate::profile::NetProfile::Enhanced
    /// [`ConnectionManager::update`]: super::ConnectionManager::update
    pub fn defer_leave(&mut self, slot: u32, last_frame: u32) {
        let index = slot as usize;
        if index >= MAX_SLOTS
            || slot == self.local_slot
            || !self.live_connection(slot)
            || self.deferred_leave[index].is_some()
        {
            return;
        }
        self.deferred_leave[index] = Some(last_frame);
        if self.leave_packet_router_plan(slot) {
            self.resend_pending_commands();
        }
    }

    /// Port addition: the last frame a quitting player's `DisconnectPlayer`
    /// named ([`ConnectionCore::defer_leave`]), while its leave is pending.
    pub fn deferred_leave_frame(&self, slot: u32) -> Option<u32> {
        self.deferred_leave.get(slot as usize).copied().flatten()
    }

    /// Port addition: the deferred leaves due on this logic frame (the
    /// frame after the player's last).
    pub(super) fn due_deferred_leaves(&self) -> Vec<u32> {
        (0..MAX_SLOTS as u32)
            .filter(|&slot| {
                self.deferred_leave[slot as usize].is_some_and(|last| self.logic_frame > last)
            })
            .collect()
    }

    /// Port addition: a deferred leave falls due. As
    /// `processPlayerLeave` treats a remote leaver: the frame data is kept
    /// `FRAMES_TO_KEEP` more frames, for resends to survivors who are
    /// behind, but no longer waited for; the connection stops taking
    /// commands. Our queue to the player goes: it quit and will never ack.
    pub(super) fn finish_deferred_leave(&mut self, slot: u32) {
        let now = self.now;
        let quit_frame = self.logic_frame + FRAMES_TO_KEEP + 1;
        if let Some(connection) = self.connection_mut(slot) {
            connection.clear_queue();
            connection.set_quitting(now);
        }
        if let Some(data) = self.frame_data_mut(slot) {
            if !data.is_quitting() {
                data.set_quit_frame(quit_frame);
            }
        }
    }

    /// `disconnectLocalPlayer`.
    pub fn disconnect_local_player(&mut self) {
        for slot in 0..MAX_SLOTS as u32 {
            if slot != self.local_slot {
                self.disconnect_player(slot);
            }
        }
    }

    /// `getNextPacketRouterSlot`.
    pub fn get_next_packet_router_slot(&self, player_id: u32) -> u32 {
        let mut index = 0;
        while index < MAX_SLOTS - 1 && self.packet_router_fallback[index] != player_id {
            index += 1;
        }
        index += 1;
        self.packet_router_fallback
            .get(index)
            .copied()
            .unwrap_or(NO_SLOT)
    }
}
