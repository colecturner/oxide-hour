//! A port of `DisconnectManager.cpp`: the disconnect screen, the
//! keep-alives and timeouts that bring it up, and the votes that drop a
//! player who stopped answering.

use super::{bit, ConnectionCore, NetEvent};
use crate::command::{NetCommandBody, NetCommandMsg, PlayerLeaveCode, MAX_SLOTS};
use crate::profile::{ENHANCED_DISCONNECT_NOTIFY_PERCENT, ENHANCED_DISCONNECT_TIME_PERCENT};

/// `DisconnectStateType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectState {
    ScreenOn,
    ScreenOff,
}

/// `DisconnectVoteStruct`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisconnectVote {
    pub vote: bool,
    pub frame: u32,
}

/// `DisconnectManager`.
#[derive(Debug, Clone)]
pub struct DisconnectManager {
    last_frame: u32,
    last_frame_time: i32,
    disconnect_state: DisconnectState,
    current_packet_router_index: u32,
    last_keep_alive_send_time: i32,
    player_timeouts: [i32; MAX_SLOTS - 1],
    packet_router_timeout: i32,
    player_votes: [[DisconnectVote; MAX_SLOTS]; MAX_SLOTS],
    disconnect_frames: [u32; MAX_SLOTS],
    disconnect_frames_received: [bool; MAX_SLOTS],
    have_notified_other_players_of_current_frame: bool,
    time_of_disconnect_screen_on: i32,
    pings_sent: i32,
    pings_received: i32,
    ping_frame: u32,
}

impl Default for DisconnectManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DisconnectManager {
    /// `DisconnectManager::DisconnectManager` followed by `init`.
    pub fn new() -> Self {
        let mut manager = Self {
            last_frame: 0,
            last_frame_time: 0,
            disconnect_state: DisconnectState::ScreenOff,
            current_packet_router_index: 0,
            last_keep_alive_send_time: 0,
            player_timeouts: [0; MAX_SLOTS - 1],
            packet_router_timeout: 0,
            player_votes: [[DisconnectVote::default(); MAX_SLOTS]; MAX_SLOTS],
            disconnect_frames: [0; MAX_SLOTS],
            disconnect_frames_received: [false; MAX_SLOTS],
            have_notified_other_players_of_current_frame: false,
            time_of_disconnect_screen_on: 0,
            pings_sent: 0,
            pings_received: 0,
            ping_frame: 0,
        };
        manager.init();
        manager
    }

    /// `DisconnectManager::init`.
    pub fn init(&mut self) {
        self.last_frame = 0;
        self.last_frame_time = -1;
        self.last_keep_alive_send_time = -1;
        self.disconnect_state = DisconnectState::ScreenOff;
        self.current_packet_router_index = 0;
        self.time_of_disconnect_screen_on = 0;
        self.player_votes = [[DisconnectVote::default(); MAX_SLOTS]; MAX_SLOTS];
        self.disconnect_frames = [0; MAX_SLOTS];
        self.disconnect_frames_received = [false; MAX_SLOTS];
        self.ping_frame = 0;
        self.pings_sent = 0;
        self.pings_received = 0;
    }

    /// The disconnect screen's state.
    pub fn state(&self) -> DisconnectState {
        self.disconnect_state
    }

    /// `m_lastFrameTime`: when the logic frame last changed (-1 before the
    /// first update), in [`NetMillis`](crate::frame_metrics::NetMillis).
    pub fn last_frame_time(&self) -> i32 {
        self.last_frame_time
    }

    /// `getPingFrame`.
    pub fn ping_frame(&self) -> u32 {
        self.ping_frame
    }

    /// `getPingsSent`.
    pub fn pings_sent(&self) -> i32 {
        self.pings_sent
    }

    /// `getPingsRecieved`.
    pub fn pings_received(&self) -> i32 {
        self.pings_received
    }

    /// `DisconnectManager::update`: after `NetworkDisconnectTime` stuck on
    /// one frame the disconnect screen comes up and keep-alives go out;
    /// while it is up, timeouts and votes are checked. The GameSpy ping
    /// requests are not ported.
    pub(super) fn update(&mut self, cm: &mut ConnectionCore) {
        let now = cm.now as i32;
        if self.last_frame_time == -1 {
            self.last_frame_time = now;
        }
        // Port addition: a rejoining player cannot time out.
        for slot in 0..MAX_SLOTS as i32 {
            if cm.rejoining & bit(slot as u32) != 0 {
                let position = translated_slot_position(slot, cm.local_slot as i32);
                if position != -1 {
                    self.reset_player_timeout(position, cm);
                }
                let index = slot as usize;
                self.disconnect_frames[index] = 0;
                self.disconnect_frames_received[index] = false;
            }
        }
        if cm.logic_frame == self.last_frame {
            if now.wrapping_sub(self.last_frame_time) > cm.disconnect_time() {
                if self.disconnect_state == DisconnectState::ScreenOff {
                    self.turn_on_screen(cm);
                }
                self.send_keep_alive(cm);
            }
        } else {
            self.next_frame(cm.logic_frame, cm);
        }
        if self.disconnect_state != DisconnectState::ScreenOff {
            self.update_disconnect_status(cm);
            // Retail restarts the ping round here whether or not
            // `ThePinger` exists; only the GameSpy ping requests and
            // responses are not ported, so both counters stay 0.
            if self.ping_frame < cm.logic_frame && now.wrapping_sub(self.last_frame_time) > 10000 {
                self.ping_frame = cm.logic_frame;
                self.pings_sent = 0;
                self.pings_received = 0;
            }
        }
    }

    /// `updateDisconnectStatus`.
    fn update_disconnect_status(&mut self, cm: &mut ConnectionCore) {
        let local = cm.local_slot as i32;
        for i in 0..MAX_SLOTS as i32 {
            if !cm.is_player_connected(i as u32) {
                continue;
            }
            let slot = translated_slot_position(i, local);
            if slot == -1 {
                continue;
            }
            let cur_time = cm.now as i32;
            let timeout = cm.timing.player_timeout_time;
            let mut new_time =
                timeout.wrapping_sub(cur_time.wrapping_sub(self.player_timeouts[slot as usize]));

            if !self.have_notified_other_players_of_current_frame {
                if new_time < timeout / 3 || self.is_player_voted_out(slot, cm) {
                    let frame = cm.logic_frame;
                    self.notify_others_of_current_frame(cm, frame);
                    self.have_notified_other_players_of_current_frame = true;
                }
                if self.time_of_disconnect_screen_on != 0
                    && cur_time.wrapping_sub(self.time_of_disconnect_screen_on)
                        > cm.disconnect_screen_notify_time()
                {
                    let frame = cm.logic_frame;
                    self.notify_others_of_current_frame(cm, frame);
                    self.have_notified_other_players_of_current_frame = true;
                }
            }

            if new_time < 0 || self.is_player_voted_out(slot, cm) {
                new_time = 0;
                if self.all_on_same_frame(cm) && self.is_local_player_next_packet_router(cm) {
                    self.send_disconnect_command(i, cm);
                    self.disconnect_player(i, cm);
                    self.send_player_destruct(i, cm);
                }
            }
            cm.events.push(NetEvent::DisconnectPlayerTimeout {
                position: slot,
                time_left: new_time,
            });
        }
    }

    /// `processDisconnectCommand`.
    pub(super) fn process_disconnect_command(
        &mut self,
        msg: &NetCommandMsg,
        cm: &mut ConnectionCore,
    ) {
        match &msg.body {
            NetCommandBody::DisconnectKeepAlive => {
                let slot = translated_slot_position(msg.player_id as i32, cm.local_slot as i32);
                if slot != -1 {
                    self.reset_player_timeout(slot, cm);
                }
            }
            NetCommandBody::DisconnectPlayer {
                disconnect_slot,
                disconnect_frame,
            } => {
                // Port addition: an enhanced `quitGame` names its last
                // frame; retail sends 0 there and drops the player now.
                let slot = u32::from(*disconnect_slot);
                if cm.profile.is_enhanced() && msg.player_id == slot && *disconnect_frame != 0 {
                    // Port addition: the packet router passes a quit on,
                    // so a player the quitter cannot reach straight (who
                    // would wait on its frames, with nobody to time it out)
                    // learns of it too. A second copy changes nothing.
                    if cm.local_slot == cm.packet_router_slot {
                        let others = !(bit(cm.local_slot) | bit(slot));
                        let shared = msg.clone().shared();
                        for other in 0..MAX_SLOTS as u32 {
                            if others & bit(other) != 0 && cm.live_connection(other) {
                                if let Some(connection) = cm.connections[other as usize].as_mut() {
                                    connection.send_net_command_msg(
                                        &shared,
                                        bit(other),
                                        &mut cm.ids,
                                    );
                                }
                            }
                        }
                    }
                    cm.defer_leave(slot, *disconnect_frame);
                } else {
                    self.disconnect_player(i32::from(*disconnect_slot), cm);
                }
            }
            NetCommandBody::PacketRouterQuery => {
                if cm.packet_router_slot == cm.local_slot {
                    let ack = cm.local_msg(NetCommandBody::PacketRouterAck).shared();
                    cm.send_local_command_direct(&ack, bit(msg.player_id));
                }
            }
            NetCommandBody::PacketRouterAck => {
                if cm.packet_router_slot == msg.player_id {
                    self.packet_router_timeout = cm.now as i32;
                    let current = cm.packet_router_slot;
                    let mut index = 0;
                    while index < MAX_SLOTS as i32
                        && current != cm.get_packet_router_fallback_slot(index)
                    {
                        index += 1;
                    }
                    cm.resend_pending_commands();
                    self.current_packet_router_index = index as u32;
                    // Retail turns the state on so that the next
                    // `allCommandsReady` sets up the next frame. Port
                    // addition: under Enhanced the ack also comes
                    // unsolicited from a rejoined router
                    // (`announce_rejoined_router`), which leaves a screen
                    // that is off alone.
                    if !(cm.profile.is_enhanced()
                        && self.disconnect_state == DisconnectState::ScreenOff)
                    {
                        self.disconnect_state = DisconnectState::ScreenOn;
                    }
                }
            }
            NetCommandBody::DisconnectVote { slot, vote_frame } => {
                let trans = translated_slot_position(msg.player_id as i32, cm.local_slot as i32);
                if !self.is_player_in_game(trans, cm) {
                    return;
                }
                self.apply_disconnect_vote(i32::from(*slot), *vote_frame, msg.player_id as i32, cm);
            }
            NetCommandBody::DisconnectFrame { disconnect_frame } => {
                self.process_disconnect_frame(msg.player_id, *disconnect_frame, cm);
            }
            NetCommandBody::DisconnectScreenOff { new_frame } => {
                let player_id = msg.player_id as usize;
                if player_id >= MAX_SLOTS {
                    return;
                }
                if *new_frame >= self.disconnect_frames[player_id] {
                    self.disconnect_frames_received[player_id] = false;
                    self.disconnect_frames[player_id] = *new_frame;
                    self.reset_players_votes(player_id as i32, *new_frame, cm);
                }
            }
            _ => {}
        }
    }

    /// `processDisconnectFrame`: a player's stuck frame. Whoever is ahead
    /// sends the frames in between to whoever is behind.
    fn process_disconnect_frame(
        &mut self,
        player_id: u32,
        disconnect_frame: u32,
        cm: &mut ConnectionCore,
    ) {
        let player = player_id as usize;
        if player >= MAX_SLOTS || self.disconnect_frames[player] >= disconnect_frame {
            return;
        }
        self.reset_players_votes(player as i32, disconnect_frame.wrapping_sub(1), cm);
        self.disconnect_frames[player] = disconnect_frame;
        self.disconnect_frames_received[player] = true;

        let local = cm.local_slot;
        let local_index = local as usize;
        if player_id == local {
            for i in 0..MAX_SLOTS {
                if i == player {
                    continue;
                }
                let trans = translated_slot_position(i as i32, local as i32);
                if self.is_player_in_game(trans, cm)
                    && self.disconnect_frames[i] < self.disconnect_frames[player]
                    && self.disconnect_frames_received[i]
                {
                    let start = self.disconnect_frames[i];
                    cm.send_frame_data_to_player(i as u32, start);
                }
            }
        } else if local_index < MAX_SLOTS
            && self.disconnect_frames[player] < self.disconnect_frames[local_index]
            && self.disconnect_frames_received[player]
        {
            let start = self.disconnect_frames[player];
            cm.send_frame_data_to_player(player_id, start);
        }
    }

    /// `applyDisconnectVote`.
    fn apply_disconnect_vote(
        &mut self,
        slot: i32,
        frame: u32,
        from_slot: i32,
        cm: &mut ConnectionCore,
    ) {
        if !(0..MAX_SLOTS as i32).contains(&slot) || !(0..MAX_SLOTS as i32).contains(&from_slot) {
            return;
        }
        self.player_votes[slot as usize][from_slot as usize] = DisconnectVote { vote: true, frame };
        let votes = self.count_votes_for_player(slot, cm);
        let trans = translated_slot_position(slot, cm.local_slot as i32);
        if trans != -1 {
            cm.events.push(NetEvent::DisconnectVotes {
                position: trans,
                votes,
            });
        }
    }

    /// `nextFrame`.
    fn next_frame(&mut self, frame: u32, cm: &mut ConnectionCore) {
        self.last_frame = frame;
        self.last_frame_time = cm.now as i32;
        self.reset_player_timeouts(cm);
    }

    /// `DisconnectManager::allCommandsReady`: the frame can go ahead, so
    /// the screen comes down and everyone hears which frame we move to.
    pub(super) fn all_commands_ready(&mut self, frame: u32, cm: &mut ConnectionCore, _wait: bool) {
        if self.disconnect_state != DisconnectState::ScreenOff {
            cm.events.push(NetEvent::DisconnectScreenOff);
            self.disconnect_state = DisconnectState::ScreenOff;
            self.notify_others_of_new_frame(cm, frame);
            let local = cm.local_slot as usize;
            if local < MAX_SLOTS {
                for votes in &mut self.player_votes {
                    votes[local].vote = false;
                }
            }
            self.time_of_disconnect_screen_on = 0;
        }
    }

    /// `allowedToContinue`.
    pub fn allowed_to_continue(&self) -> bool {
        self.disconnect_state == DisconnectState::ScreenOff
    }

    /// `sendKeepAlive`: at most every half second.
    fn send_keep_alive(&mut self, cm: &mut ConnectionCore) {
        let cur_time = cm.now as i32;
        if cur_time.wrapping_sub(self.last_keep_alive_send_time) > 500
            || self.last_keep_alive_send_time == -1
        {
            let msg = cm.local_msg(NetCommandBody::DisconnectKeepAlive).shared();
            let relay = 0xff ^ bit(msg.player_id);
            cm.send_local_command_direct(&msg, relay);
            self.last_keep_alive_send_time = cur_time;
        }
    }

    /// `populateDisconnectScreen`.
    fn populate_disconnect_screen(&mut self, cm: &mut ConnectionCore) {
        for i in 0..MAX_SLOTS as i32 {
            let name = cm.get_player_name(i as u32);
            let slot = translated_slot_position(i, cm.local_slot as i32);
            if slot != -1 {
                cm.events.push(NetEvent::DisconnectPlayerName {
                    position: slot,
                    name,
                });
                let votes = self.count_votes_for_player(i, cm);
                cm.events.push(NetEvent::DisconnectVotes {
                    position: slot,
                    votes,
                });
            }
        }
    }

    /// `resetPlayerTimeouts`.
    fn reset_player_timeouts(&mut self, cm: &ConnectionCore) {
        for i in 0..MAX_SLOTS as i32 {
            let slot = translated_slot_position(i, cm.local_slot as i32);
            if slot != -1 {
                self.reset_player_timeout(slot, cm);
            }
        }
    }

    /// `resetPlayerTimeout`.
    fn reset_player_timeout(&mut self, slot: i32, cm: &ConnectionCore) {
        if let Some(timeout) = self.player_timeouts.get_mut(slot as usize) {
            *timeout = cm.now as i32;
        }
    }

    /// `turnOnScreen`.
    fn turn_on_screen(&mut self, cm: &mut ConnectionCore) {
        cm.events.push(NetEvent::DisconnectScreenOn);
        self.disconnect_state = DisconnectState::ScreenOn;
        self.last_keep_alive_send_time = -1;
        self.populate_disconnect_screen(cm);
        self.reset_player_timeouts(cm);
        self.have_notified_other_players_of_current_frame = false;
        self.time_of_disconnect_screen_on = cm.now as i32;
    }

    /// `DisconnectManager::disconnectPlayer`.
    pub(super) fn disconnect_player(&mut self, slot: i32, cm: &mut ConnectionCore) {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return;
        }
        cm.events
            .push(NetEvent::SlotDisconnected { slot: slot as u32 });
        let trans = translated_slot_position(slot, cm.local_slot as i32);
        if trans != -1 {
            let name = cm.get_player_name(slot as u32);
            cm.events.push(NetEvent::DisconnectPlayerRemoved {
                position: trans,
                slot: slot as u32,
                name,
            });
            if cm.disconnect_player(slot as u32) == PlayerLeaveCode::PacketRouter {
                cm.resend_pending_commands();
            }
        }
    }

    /// `sendDisconnectCommand`.
    fn send_disconnect_command(&mut self, slot: i32, cm: &mut ConnectionCore) {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return;
        }
        let disconnect_frame = self.get_max_disconnect_frame();
        let msg = cm
            .local_msg(NetCommandBody::DisconnectPlayer {
                disconnect_slot: slot as u8,
                disconnect_frame,
            })
            .shared();
        cm.send_local_command(&msg, 0xff);
    }

    /// `sendVoteCommand`.
    fn send_vote_command(&mut self, slot: i32, cm: &mut ConnectionCore) {
        let msg = cm
            .local_msg(NetCommandBody::DisconnectVote {
                slot: slot as u8,
                vote_frame: cm.logic_frame,
            })
            .shared();
        cm.send_local_command_direct(&msg, !bit(cm.local_slot));
    }

    /// `voteForPlayerDisconnect`: `slot` is a disconnect menu position.
    pub(super) fn vote_for_player_disconnect(&mut self, slot: i32, cm: &mut ConnectionCore) {
        let local = cm.local_slot as i32;
        let trans = untranslated_slot_position(slot, local);
        if !(0..MAX_SLOTS as i32).contains(&trans) || !(0..MAX_SLOTS as i32).contains(&local) {
            return;
        }
        if !self.player_votes[trans as usize][local as usize].vote {
            self.player_votes[trans as usize][local as usize].vote = true;
            self.send_vote_command(trans, cm);
            let frame = cm.logic_frame;
            self.apply_disconnect_vote(trans, frame, local, cm);
        }
    }

    /// `allOnSameFrame`.
    fn all_on_same_frame(&self, cm: &ConnectionCore) -> bool {
        let local = cm.local_slot as i32;
        let local_frame = self
            .disconnect_frames
            .get(local as usize)
            .copied()
            .unwrap_or(0);
        let mut retval = true;
        let mut i = 0;
        while i < MAX_SLOTS && retval {
            let trans = translated_slot_position(i as i32, local);
            if trans != -1 && cm.is_player_connected(i as u32) && self.is_player_in_game(trans, cm)
            {
                if !self.disconnect_frames_received[i] {
                    retval = false;
                }
                if self.disconnect_frames_received[i] && local_frame != self.disconnect_frames[i] {
                    retval = false;
                }
            }
            i += 1;
        }
        retval
    }

    /// `isLocalPlayerNextPacketRouter`: skipping timed-out or voted-out
    /// players down the fallback plan.
    fn is_local_player_next_packet_router(&self, cm: &ConnectionCore) -> bool {
        let local = cm.local_slot;
        let mut router = cm.packet_router_slot;
        let mut trans = translated_slot_position(router as i32, local as i32);
        while trans != -1 && !self.is_player_in_game(trans, cm) {
            router = cm.get_next_packet_router_slot(router);
            if router as usize >= MAX_SLOTS {
                return false;
            }
            trans = translated_slot_position(router as i32, local as i32);
        }
        router == local
    }

    /// `hasPlayerTimedOut`.
    fn has_player_timed_out(&self, slot: i32, cm: &ConnectionCore) -> bool {
        if slot == -1 {
            return false;
        }
        let last = self
            .player_timeouts
            .get(slot as usize)
            .copied()
            .unwrap_or(0);
        let new_time = cm
            .timing
            .player_timeout_time
            .wrapping_sub((cm.now as i32).wrapping_sub(last));
        new_time <= 0
    }

    /// `sendPlayerDestruct`: a frame-synchronised order to blow up `slot`'s
    /// units one frame past the next execution frame.
    fn send_player_destruct(&mut self, slot: i32, cm: &mut ConnectionCore) {
        let current_id = cm.next_id();
        let mut msg = NetCommandMsg::new(NetCommandBody::DestroyPlayer {
            player_index: slot as u32,
        });
        msg.execution_frame = (cm.get_execution_frame() + 1) as u32;
        msg.player_id = cm.local_slot;
        msg.id = current_id;
        cm.send_local_command(&msg.shared(), 0xff);
    }

    /// `isPlayerVotedOut`: `slot` is a menu position.
    fn is_player_voted_out(&self, slot: i32, cm: &ConnectionCore) -> bool {
        if slot == -1 {
            return false;
        }
        let trans = untranslated_slot_position(slot, cm.local_slot as i32);
        self.count_votes_for_player(trans, cm) >= cm.get_num_players() - 1
    }

    /// `getMaxDisconnectFrame`.
    fn get_max_disconnect_frame(&self) -> u32 {
        self.disconnect_frames.iter().copied().max().unwrap_or(0)
    }

    /// `isPlayerInGame`: `slot` is a menu position.
    fn is_player_in_game(&self, slot: i32, cm: &ConnectionCore) -> bool {
        let trans = untranslated_slot_position(slot, cm.local_slot as i32);
        if !(0..MAX_SLOTS as i32).contains(&trans) || !cm.is_player_connected(trans as u32) {
            return false;
        }
        !self.is_player_voted_out(slot, cm) && !self.has_player_timed_out(slot, cm)
    }

    /// `playerHasAdvancedAFrame`.
    pub fn player_has_advanced_a_frame(&mut self, slot: usize, frame: u32) {
        if slot < MAX_SLOTS && frame >= self.disconnect_frames[slot] {
            self.disconnect_frames[slot] = frame;
            self.disconnect_frames_received[slot] = false;
        }
    }

    /// `countVotesForPlayer`: only votes cast on the current frame count.
    fn count_votes_for_player(&self, slot: i32, cm: &ConnectionCore) -> i32 {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return 0;
        }
        self.player_votes[slot as usize]
            .iter()
            .filter(|vote| vote.vote && vote.frame == cm.logic_frame)
            .count() as i32
    }

    /// `resetPlayersVotes`: drops `player_id`'s votes cast on or before
    /// `frame`.
    fn reset_players_votes(&mut self, player_id: i32, frame: u32, cm: &mut ConnectionCore) {
        if !(0..MAX_SLOTS as i32).contains(&player_id) {
            return;
        }
        for votes in &mut self.player_votes {
            if votes[player_id as usize].frame <= frame {
                votes[player_id as usize].vote = false;
            }
        }
        let votes = self.count_votes_for_player(player_id, cm);
        let trans = translated_slot_position(player_id, cm.local_slot as i32);
        if trans != -1 {
            cm.events.push(NetEvent::DisconnectVotes {
                position: trans,
                votes,
            });
        }
    }

    /// `ConnectionManager::notifyOthersOfCurrentFrame`, which also feeds
    /// our own disconnect frame to the disconnect manager.
    pub(super) fn notify_others_of_current_frame(&mut self, cm: &mut ConnectionCore, frame: u32) {
        let msg = cm
            .local_msg(NetCommandBody::DisconnectFrame {
                disconnect_frame: frame,
            })
            .shared();
        cm.send_local_command_direct(&msg, 0xff ^ bit(cm.local_slot));
        self.process_disconnect_command(&msg, cm);
    }

    /// `ConnectionManager::notifyOthersOfNewFrame`.
    pub(super) fn notify_others_of_new_frame(&mut self, cm: &mut ConnectionCore, frame: u32) {
        let msg = cm
            .local_msg(NetCommandBody::DisconnectScreenOff { new_frame: frame })
            .shared();
        cm.send_local_command_direct(&msg, 0xff ^ bit(cm.local_slot));
        self.process_disconnect_command(&msg, cm);
    }
}

/// `translatedSlotPosition`: a slot's position in the disconnect menu,
/// which leaves out the local player (-1).
pub fn translated_slot_position(slot: i32, local_slot: i32) -> i32 {
    if slot < local_slot {
        return slot;
    }
    if slot == local_slot {
        return -1;
    }
    slot - 1
}

/// `untranslatedSlotPosition`.
pub fn untranslated_slot_position(slot: i32, local_slot: i32) -> i32 {
    if slot == -1 {
        return local_slot;
    }
    if slot < local_slot {
        return slot;
    }
    slot + 1
}

impl ConnectionCore {
    /// `NetworkDisconnectTime`: how long a frame may stall before the
    /// disconnect screen comes up and keep-alives go out. The enhanced
    /// profile shows it sooner ([`ENHANCED_DISCONNECT_TIME_PERCENT`]).
    pub fn disconnect_time(&self) -> i32 {
        if self.profile.is_enhanced() {
            self.timing.disconnect_time * ENHANCED_DISCONNECT_TIME_PERCENT / 100
        } else {
            self.timing.disconnect_time
        }
    }

    /// `NetworkDisconnectScreenNotifyTime`: how long the disconnect screen
    /// is up before the players exchange their frames (whoever is ahead
    /// sends the frames in between to whoever is behind). The enhanced
    /// profile exchanges sooner ([`ENHANCED_DISCONNECT_NOTIFY_PERCENT`]).
    pub fn disconnect_screen_notify_time(&self) -> i32 {
        if self.profile.is_enhanced() {
            self.timing.disconnect_screen_notify_time * ENHANCED_DISCONNECT_NOTIFY_PERCENT / 100
        } else {
            self.timing.disconnect_screen_notify_time
        }
    }
}
