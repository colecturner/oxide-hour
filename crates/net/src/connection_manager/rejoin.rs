//! Rejoin ([`crate::rejoin`]) and the rejoin cut ([`crate::rejoin_cut`]),
//! both port additions: the survivors' side (forgetting and resending a
//! rejoiner's frames, agreeing on the cut point) and the rejoiner's side
//! (its first live frame, announcing itself as the new packet router).

use super::{bit, ConnectionCore, ROUTER_ANNOUNCE_INTERVAL_MS, ROUTER_ANNOUNCE_MS};
use crate::command::{NetCommandBody, NetCommandMsg, SharedCommand, MAX_SLOTS};
use crate::frame_data::MAX_FRAMES_AHEAD;
use crate::rejoin_cut::{CutGate, CutPacket, CutServe, CUT_RESEND_MS, GATE_LIMIT_MS};

impl ConnectionCore {
    /// Rejoin, survivor side: forgets everything `slot` sent for frames
    /// `from` onwards (the dead process's commands for frames nobody has
    /// executed; the rejoining process supplies them afresh), drops our
    /// queue to it, and holds its disconnect timeout while it catches up.
    pub fn begin_rejoin(&mut self, slot: u32, from: u32) {
        if slot as usize >= MAX_SLOTS || slot == self.local_slot {
            return;
        }
        self.forget_frames_from(slot, from);
        if let Some(connection) = self.connection_mut(slot) {
            connection.clear_queue();
        }
        self.rejoining |= bit(slot);
        // The cut is in force: our own hold is no longer needed; the
        // survivors' acks are still collected.
        if self.cut_gate.is_some_and(|g| g.slot == slot) {
            self.cut_gate = None;
        }
        if let Some(serve) = self.cut_serve.as_mut().filter(|c| c.slot == slot) {
            serve.served = true;
        }
    }

    /// Port addition: forgets everything `slot` sent for frames `from`
    /// onwards.
    fn forget_frames_from(&mut self, slot: u32, from: u32) {
        if let Some(data) = self.frame_data_mut(slot) {
            for frame in from..from + MAX_FRAMES_AHEAD {
                data.reset_frame(frame, false);
            }
        }
    }

    /// Port addition ([`crate::rejoin_cut`]), serving survivor: the other
    /// survivors a cut of `slot` must hear from.
    fn cut_survivors(&self, slot: u32) -> u8 {
        (0..MAX_SLOTS as u32)
            .filter(|&s| s != slot && s != self.local_slot && self.live_connection(s))
            .fold(0, |mask, s| mask | bit(s))
    }

    /// Port addition ([`crate::rejoin_cut`]), serving survivor: whether
    /// `next_frame` is the agreed rejoin point of `slot`. The first call
    /// holds our game and probes the other survivors; later calls see
    /// their answers, send the cut, and say yes once we reach it. With no
    /// other survivor the point is `next_frame` at once.
    pub fn rejoin_cut_settled(&mut self, slot: u32, next_frame: u32) -> bool {
        let survivors = self.cut_survivors(slot);
        let live = self
            .cut_serve
            .as_ref()
            .is_some_and(|c| c.slot == slot && !c.served);
        if !live {
            if survivors == 0 {
                return true;
            }
            self.cut_epochs = self.cut_epochs.wrapping_add(1);
            let epoch = (self.local_slot << 28) ^ (self.now << 8) ^ self.cut_epochs;
            self.cut_serve = Some(CutServe::new(epoch, slot, next_frame, survivors));
            self.cut_gate = Some(CutGate {
                epoch,
                slot,
                server: self.local_slot,
                frame: next_frame,
                since: self.now,
            });
            self.send_cut_packets();
            return false;
        }
        let local = self.local_slot;
        let now = self.now;
        let Some(serve) = self.cut_serve.as_mut() else {
            return true;
        };
        // A survivor that left has no say.
        serve.waiting &= survivors;
        serve.unacked &= survivors;
        if serve.cut.is_none() {
            let Some(point) = serve.point() else {
                return false;
            };
            serve.cut = Some(point);
            serve.unacked = survivors;
            serve.last_send = None;
            let epoch = serve.epoch;
            self.forget_frames_from(slot, point);
            self.cut_gate = Some(CutGate {
                epoch,
                slot,
                server: local,
                frame: point,
                since: now,
            });
            self.send_cut_packets();
        }
        self.cut_serve.as_ref().and_then(|c| c.cut) == Some(next_frame)
    }

    /// Port addition ([`crate::rejoin_cut`]): the agreed point of the cut
    /// being served, once there is one.
    pub fn rejoin_cut_point(&self, slot: u32) -> Option<u32> {
        self.cut_serve
            .as_ref()
            .filter(|c| c.slot == slot && !c.served)
            .and_then(|c| c.cut)
    }

    /// Port addition ([`crate::rejoin_cut`]), serving survivor: gives up the
    /// cut of a rejoin that will not happen and lets everyone play on.
    pub fn cancel_rejoin_cut(&mut self) {
        if let Some(serve) = self.cut_serve.take() {
            if !serve.served {
                let release = CutPacket::Release {
                    epoch: serve.epoch,
                    slot: serve.slot as u8,
                }
                .encode();
                for s in 0..MAX_SLOTS as u32 {
                    if s != serve.slot && s != self.local_slot {
                        self.queue_side_packet(s, &release);
                    }
                }
            }
        }
        self.cut_gate = None;
    }

    /// Port addition ([`crate::rejoin_cut`]): our game is held at `frame`.
    pub fn rejoin_gate_blocks(&self, frame: u32) -> bool {
        self.cut_gate.is_some_and(|g| frame >= g.frame)
    }

    /// Port addition ([`crate::rejoin_cut`]): resends the probes and cuts
    /// nobody answered, and gives up a hold whose cut never came.
    pub(super) fn cut_tick(&mut self) {
        let now = self.now;
        if let Some(g) = self.cut_gate {
            if g.server != self.local_slot && now.wrapping_sub(g.since) > GATE_LIMIT_MS {
                self.cut_gate = None;
            }
        }
        let due = self.cut_serve.as_ref().is_some_and(|c| {
            (c.waiting != 0 || c.unacked != 0)
                && c.last_send
                    .is_none_or(|t| now.wrapping_sub(t) >= CUT_RESEND_MS)
        });
        if due {
            self.send_cut_packets();
        }
        if self
            .cut_serve
            .as_ref()
            .is_some_and(|c| c.served && c.unacked == 0)
        {
            self.cut_serve = None;
        }
    }

    /// Port addition: sends the served cut's probes or cuts to whoever has
    /// not answered.
    fn send_cut_packets(&mut self) {
        let now = self.now;
        let Some(serve) = self.cut_serve.as_mut() else {
            return;
        };
        serve.last_send = Some(now);
        let (mask, packet) = match serve.cut {
            None => (
                serve.waiting,
                CutPacket::Probe {
                    epoch: serve.epoch,
                    slot: serve.slot as u8,
                },
            ),
            Some(frame) => (
                serve.unacked,
                CutPacket::Cut {
                    epoch: serve.epoch,
                    slot: serve.slot as u8,
                    frame,
                },
            ),
        };
        let bytes = packet.encode();
        for s in 0..MAX_SLOTS as u32 {
            if mask & bit(s) != 0 {
                self.queue_side_packet(s, &bytes);
            }
        }
    }

    /// Port addition ([`crate::rejoin_cut`]): a cut packet from `from`.
    pub(super) fn process_cut_packet(&mut self, from: u32, data: &[u8]) {
        let Some(packet) = CutPacket::decode(data) else {
            return;
        };
        let epoch = packet.epoch();
        let slot = u32::from(packet.slot());
        match packet {
            CutPacket::Probe { .. } => {
                if slot == self.local_slot || self.cut_applied == Some(epoch) {
                    return;
                }
                let frame = match self.cut_gate {
                    Some(g) if g.epoch == epoch => g.frame,
                    _ => {
                        // Hold the frame we run next: nothing from it on
                        // runs until the cut.
                        let frame = self.logic_frame;
                        self.cut_gate = Some(CutGate {
                            epoch,
                            slot,
                            server: from,
                            frame,
                            since: self.now,
                        });
                        frame
                    }
                };
                let reply = CutPacket::Reply {
                    epoch,
                    slot: slot as u8,
                    next_frame: frame,
                };
                self.queue_side_packet(from, &reply.encode());
            }
            CutPacket::Reply { next_frame, .. } => {
                if let Some(serve) = self
                    .cut_serve
                    .as_mut()
                    .filter(|c| c.epoch == epoch && c.cut.is_none())
                {
                    if (from as usize) < MAX_SLOTS && serve.waiting & bit(from) != 0 {
                        serve.replies[from as usize] = Some(next_frame);
                        serve.waiting &= !bit(from);
                    }
                }
            }
            CutPacket::Cut { frame, .. } => {
                if slot == self.local_slot {
                    return;
                }
                if self.cut_applied != Some(epoch) {
                    if !self.cut_gate.is_some_and(|g| g.epoch == epoch) {
                        // We never held for this cut (its probe never
                        // reached us), so it was not computed with us.
                        return;
                    }
                    self.forget_frames_from(slot, frame);
                    self.cut_gate = None;
                    self.cut_applied = Some(epoch);
                }
                let ack = CutPacket::CutAck {
                    epoch,
                    slot: slot as u8,
                };
                self.queue_side_packet(from, &ack.encode());
            }
            CutPacket::CutAck { .. } => {
                if let Some(serve) = self.cut_serve.as_mut().filter(|c| c.epoch == epoch) {
                    if (from as usize) < MAX_SLOTS {
                        serve.unacked &= !bit(from);
                    }
                }
            }
            CutPacket::Release { .. } => {
                if self.cut_gate.is_some_and(|g| g.epoch == epoch) {
                    self.cut_gate = None;
                }
            }
        }
    }

    /// Rejoin, survivor side: sends `slot` every other player's commands
    /// for frames `from..=upto` (what it missed while gone, since our
    /// queue to it was dropped), and the command counts that are final:
    /// ours up to `local_counted`, a remote player's once announced.
    pub fn finish_rejoin(&mut self, slot: u32, from: u32, local_counted: u32, upto: u32) {
        if slot as usize >= MAX_SLOTS {
            return;
        }
        // The rejoiner is the packet router: what we sent through the dead
        // process for the other players died with it, and `begin_rejoin`
        // dropped our queue to it. Every command no recipient has
        // confirmed is still pending; send it through the new process, as
        // `disconnectPlayer` does when the router leaves. Without this the
        // other players wait for our commands until the disconnect screen
        // copies frame data between players. First, so that these copies (for
        // everyone) and not the rejoiner's own below go in its queue.
        if slot == self.packet_router_slot && slot != self.local_slot {
            self.resend_pending_commands();
        }
        let relay = bit(slot);
        for frame in from..=upto {
            for other in 0..MAX_SLOTS as u32 {
                if other == slot {
                    continue;
                }
                let Some(data) = self.frame_data[other as usize].as_ref() else {
                    continue;
                };
                let commands: Vec<SharedCommand> = data
                    .frame_command_list(frame)
                    .map(|list| list.iter().map(|node| node.command.clone()).collect())
                    .unwrap_or_default();
                let count = data.frame_command_count(frame);
                let counted = if other == self.local_slot {
                    frame <= local_counted
                } else {
                    count != u32::MAX
                };
                for command in &commands {
                    self.send_local_command_direct(command, relay);
                }
                if counted {
                    let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo {
                        command_count: count as u16,
                    });
                    msg.execution_frame = frame;
                    msg.id = self.next_id();
                    msg.player_id = other;
                    self.send_local_command_direct(&msg.shared(), relay);
                }
            }
        }
        self.rejoining &= !relay;
    }

    /// Rejoin, rejoiner side (Enhanced): we are the packet router's new
    /// process. Whatever the survivors sent through the dead process and
    /// nobody has confirmed is still in their pending lists, but only the
    /// survivor who served the rejoin resends it
    /// ([`ConnectionCore::finish_rejoin`]); the others' commands would wait
    /// for the disconnect screen's frame exchange. So tell every other
    /// player we route again with retail's `PacketRouterAck`, whose handler
    /// resends the pending commands (`processPacketRouterAck`). It is not
    /// acked, so it goes out every [`ROUTER_ANNOUNCE_INTERVAL_MS`] for
    /// [`ROUTER_ANNOUNCE_MS`]; a duplicate resend is dropped by the
    /// recipients' command lists.
    pub fn announce_rejoined_router(&mut self) {
        if self.profile.is_enhanced() && self.local_slot == self.packet_router_slot {
            self.router_announce = Some((self.now, self.now.wrapping_add(ROUTER_ANNOUNCE_MS)));
        }
    }

    /// Sends a due [`ConnectionCore::announce_rejoined_router`]
    /// announcement.
    pub(super) fn do_router_announce(&mut self) {
        let Some((next, until)) = self.router_announce else {
            return;
        };
        let now = self.now;
        if now.wrapping_sub(until) as i32 >= 0 {
            self.router_announce = None;
            return;
        }
        if now.wrapping_sub(next) as i32 >= 0 {
            let msg = self.local_msg(NetCommandBody::PacketRouterAck).shared();
            let relay = 0xff ^ bit(msg.player_id);
            self.send_local_command_direct(&msg, relay);
            self.router_announce = Some((now.wrapping_add(ROUTER_ANNOUNCE_INTERVAL_MS), until));
        }
    }

    /// Rejoin, rejoiner side: our first live frame. We never had the
    /// commands of the frames before it (we re-simulated them from a log,
    /// or loaded a snapshot of their result), so a player behind who asks
    /// us for them (`FrameResendRequest`, or the disconnect screen's frame
    /// exchange, [`ConnectionCore::send_frame_data_to_player`]) must not
    /// get our empty frame data as if it were the game's: it would execute
    /// those frames without the commands and desync. The survivors, who
    /// have them, answer instead.
    pub fn set_rejoined_from(&mut self, frame: u32) {
        self.rejoined_from = frame;
    }

    /// Rejoin, rejoiner side: every slot's frame data back to its initial
    /// state (announced counts unknown), so nothing from the start-up
    /// `zeroFrames` lands on a live frame.
    pub fn reinit_frame_data(&mut self) {
        for data in self.frame_data.iter_mut().flatten() {
            data.init();
        }
    }
}
