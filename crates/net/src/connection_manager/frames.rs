//! Lockstep frame bookkeeping: each player's command count for a frame
//! (`FrameInfo`), when a frame has every player's commands, handing the
//! frame's command list out, and frame data resends.

use super::{bit, ConnectionCore};
use crate::command::{NetCommandBody, NetCommandMsg, SharedCommand, MAX_SLOTS};
use crate::command_list::NetCommandList;
use crate::frame_data::{FrameDataReturnType, FRAMES_TO_KEEP};

impl ConnectionCore {
    /// `zeroFrames`.
    pub fn zero_frames(&mut self, starting_frame: u32, num_frames: u32) {
        for data in self.frame_data.iter_mut().flatten() {
            data.zero_frames(starting_frame, num_frames);
        }
    }

    /// `destroyGameMessages`.
    pub fn destroy_game_messages(&mut self) {
        for data in self.frame_data.iter_mut().flatten() {
            data.destroy_game_messages();
        }
    }

    /// `processFrameResendRequest`.
    pub(super) fn process_frame_resend_request(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FrameResendRequest { frame_to_resend } = msg.body else {
            return;
        };
        let player_id = msg.player_id;
        if player_id as usize >= MAX_SLOTS || !self.live_connection(player_id) {
            return;
        }
        self.frame_resends_served += 1;
        self.send_frame_data_to_player(player_id, frame_to_resend);
    }

    /// Not in retail: how many frame resend requests this player served.
    pub fn frame_resends_served(&self) -> u64 {
        self.frame_resends_served
    }

    /// `processFrameInfo`: another player's command count for a frame.
    pub(super) fn process_frame_info(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FrameInfo { command_count } = msg.body else {
            return;
        };
        if let Some(data) = self.frame_data_mut(msg.player_id) {
            data.set_frame_command_count(msg.execution_frame, u32::from(command_count));
        }
    }

    /// `processFrameTick`: sends our command count for `frame`.
    pub fn process_frame_tick(&mut self, frame: u32) {
        let local = self.local_slot;
        let Some(data) = self.frame_data.get(local as usize).and_then(Option::as_ref) else {
            return;
        };
        if data.is_quitting() {
            return;
        }
        let command_count = data.command_count(frame) as u16;
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count });
        msg.execution_frame = frame;
        msg.id = self.next_id();
        msg.player_id = local;
        let (now, fps) = (self.now, self.display_fps);
        self.frame_metrics.do_per_frame_metrics(frame, now, fps);
        self.send_local_command(&msg.shared(), !bit(local));
        self.last_frame_ticked = self.last_frame_ticked.max(frame);
    }

    /// Port addition: the latest frame we sent our command count for.
    pub fn last_frame_ticked(&self) -> u32 {
        self.last_frame_ticked
    }

    /// The frame-data half of `ConnectionManager::allCommandsReady`. A
    /// player who sent more commands than they announced has the frame
    /// cleared and is asked to resend it.
    pub(super) fn all_commands_ready(&mut self, frame: u32, just_testing: bool) -> bool {
        let mut retval = true;
        let mut frame_ret_val = None;
        let mut slot = 0;
        self.waiting_for = None;
        while slot < MAX_SLOTS && retval {
            if let Some(data) = self.frame_data[slot].as_mut() {
                if !data.is_quitting() {
                    let result = data.all_commands_ready(frame, !just_testing);
                    frame_ret_val = Some(result);
                    match result {
                        FrameDataReturnType::NotReady => {
                            retval = false;
                            self.waiting_for = Some((slot as u32, false));
                        }
                        FrameDataReturnType::Resend => {
                            self.request_frame_data_resend(slot as u32, frame);
                            retval = false;
                            self.waiting_for = Some((slot as u32, true));
                        }
                        FrameDataReturnType::Ready => {}
                    }
                }
            }
            slot += 1;
        }
        if frame_ret_val == Some(FrameDataReturnType::Resend) {
            let local = self.local_slot as usize;
            for (slot, data) in self.frame_data.iter_mut().enumerate() {
                if slot != local {
                    if let Some(data) = data.as_mut() {
                        data.reset_frame(frame, false);
                    }
                }
            }
        }
        retval
    }

    /// `getFrameCommandList`: every player's commands for `frame` in
    /// slot order, merged into one list sorted by command type, then
    /// player, then command ID. Also releases the frame `FRAMES_TO_KEEP`
    /// back, which was kept for resends.
    pub fn get_frame_command_list(&mut self, frame: u32) -> NetCommandList {
        let mut list = NetCommandList::new();
        for data in self.frame_data.iter_mut().flatten() {
            if let Some(frame_list) = data.frame_command_list(frame) {
                list.append_list(frame_list);
            }
            if frame > FRAMES_TO_KEEP {
                data.reset_frame(frame - FRAMES_TO_KEEP, true);
            }
        }
        list
    }

    /// `setFrameGrouping`: the router sends twice as often.
    pub fn set_frame_grouping(&mut self, mut frame_grouping: i32) {
        if self.local_slot == self.packet_router_slot {
            frame_grouping /= 2;
        }
        for connection in self.connections.iter_mut().flatten() {
            connection.set_frame_grouping(frame_grouping);
        }
    }

    /// `getPacketArrivalCushion`: the smallest cushion since the last call.
    pub fn get_packet_arrival_cushion(&mut self) -> u32 {
        std::mem::replace(&mut self.smallest_packet_arrival_cushion, u32::MAX)
    }

    /// `sendFrameDataToPlayer`: every frame from `starting_frame` up to the
    /// current one.
    pub fn send_frame_data_to_player(&mut self, player_id: u32, starting_frame: u32) {
        let mut frame = starting_frame;
        while frame < self.logic_frame {
            self.send_single_frame_to_player(player_id, frame);
            frame += 1;
        }
    }

    /// `sendSingleFrameToPlayer`: other players' commands and counts for
    /// one frame. The age check is unsigned, so before frame
    /// `FRAMES_TO_KEEP` it wraps and nothing is sent, as in retail.
    ///
    /// Port addition: a rejoined process sends nothing for the frames
    /// before its rejoin point ([`ConnectionCore::set_rejoined_from`]).
    pub fn send_single_frame_to_player(&mut self, player_id: u32, frame: u32) {
        if self.logic_frame.wrapping_sub(FRAMES_TO_KEEP) > frame || frame < self.rejoined_from {
            return;
        }
        let relay = bit(player_id);
        for slot in 0..MAX_SLOTS as u32 {
            if slot == player_id {
                continue;
            }
            let Some(data) = self.frame_data[slot as usize].as_ref() else {
                continue;
            };
            let commands: Vec<SharedCommand> = data
                .frame_command_list(frame)
                .map(|list| list.iter().map(|node| node.command.clone()).collect())
                .unwrap_or_default();
            let frame_command_count = data.frame_command_count(frame);
            for command in &commands {
                self.send_local_command_direct(command, relay);
            }
            let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo {
                command_count: frame_command_count as u16,
            });
            msg.execution_frame = frame;
            msg.id = self.next_id();
            msg.player_id = slot;
            self.send_local_command_direct(&msg.shared(), relay);
        }
    }

    /// `requestFrameDataResend`: asks `player_id` (or the first connected
    /// player when they are gone) to resend `frame`.
    fn request_frame_data_resend(&mut self, mut player_id: u32, frame: u32) {
        let msg = self
            .local_msg(NetCommandBody::FrameResendRequest {
                frame_to_resend: frame,
            })
            .shared();
        if !self.is_player_connected(player_id) {
            player_id = 0;
            while (player_id as usize) < MAX_SLOTS && !self.is_player_connected(player_id) {
                player_id += 1;
            }
        }
        if (player_id as usize) < MAX_SLOTS {
            self.send_local_command_direct(&msg, bit(player_id));
        }
    }
}
