//! Port addition, not in retail: the rejoin cut.
//!
//! A rejoin ([`crate::rejoin`]) replaces a dead process's commands from a
//! *rejoin point* on with the new process's. Every survivor must take the
//! dead process's commands for each frame before the point and none for
//! the point or later, or they run different commands. The survivor that
//! serves the rejoin cannot pick the point alone when the dead process
//! sent to the others directly (it was the packet router, or the game plays
//! the mesh): another survivor may hold, or have run, the dead process's
//! frames past the server's next frame.
//!
//! So before it answers, the serving survivor agrees the point with the
//! others over the game socket, outside retail's command stream:
//!
//! 1. It holds its own game at its next frame (the *gate*) and sends each
//!    other survivor a [`CutPacket::Probe`].
//! 2. Each holds its game at its own next frame and answers with that frame
//!    ([`CutPacket::Reply`]).
//! 3. The point is the latest of those frames. Every frame before it has
//!    been run by some survivor, so the disconnect screen's frame exchange
//!    brings it to the others; no survivor has run the point. The server
//!    sends the point ([`CutPacket::Cut`]); each survivor forgets what the
//!    dead process sent for the point and later, lifts its gate and acks
//!    ([`CutPacket::CutAck`]).
//! 4. The server serves the rejoin once it reaches the point itself.
//!
//! A [`CutPacket::Release`] lifts the gates of a rejoin the server gave up;
//! a gate with no cut also lifts by itself after [`GATE_LIMIT_MS`]. Packets
//! are unacknowledged datagrams, resent every [`CUT_RESEND_MS`] until
//! answered. A probe, reply or cut names the rejoin by an epoch, so stale
//! packets of an earlier rejoin are ignored.
//!
//! Wire format: [`CUT_MAGIC`] (`0xFF` is never the first byte of a retail
//! packet), a `u8` version ([`CUT_VERSION`]), a `u8` kind, then the epoch
//! (`u32`), the dead slot (`u8`) and a frame (`u32`), little-endian: always
//! [`CUT_PACKET_LEN`] bytes. A packet of another version is ignored.

use crate::frame_metrics::NetMillis;

/// The first four bytes of every cut packet.
pub const CUT_MAGIC: [u8; 4] = [0xFF, b'I', b'D', b'C'];
/// The cut protocol's version.
pub const CUT_VERSION: u8 = 1;
/// Every cut packet's length.
pub const CUT_PACKET_LEN: usize = 15;
/// How often unanswered probes and cuts go out again.
pub const CUT_RESEND_MS: NetMillis = 200;
/// How long a survivor holds its game for a cut that never comes.
pub const GATE_LIMIT_MS: NetMillis = 60_000;

/// One cut packet ([module docs](self)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutPacket {
    /// Server to survivor: hold your game and tell me your next frame.
    Probe { epoch: u32, slot: u8 },
    /// Survivor to server: the frame my game is held at.
    Reply {
        epoch: u32,
        slot: u8,
        next_frame: u32,
    },
    /// Server to survivor: the rejoin point.
    Cut { epoch: u32, slot: u8, frame: u32 },
    /// Survivor to server: the cut is applied.
    CutAck { epoch: u32, slot: u8 },
    /// Server to survivor: the rejoin is given up; play on.
    Release { epoch: u32, slot: u8 },
}

impl CutPacket {
    fn parts(self) -> (u8, u32, u8, u32) {
        match self {
            CutPacket::Probe { epoch, slot } => (1, epoch, slot, 0),
            CutPacket::Reply {
                epoch,
                slot,
                next_frame,
            } => (2, epoch, slot, next_frame),
            CutPacket::Cut { epoch, slot, frame } => (3, epoch, slot, frame),
            CutPacket::CutAck { epoch, slot } => (4, epoch, slot, 0),
            CutPacket::Release { epoch, slot } => (5, epoch, slot, 0),
        }
    }

    /// The rejoin's epoch.
    pub fn epoch(self) -> u32 {
        self.parts().1
    }

    /// The dead slot.
    pub fn slot(self) -> u8 {
        self.parts().2
    }

    /// The packet's bytes.
    pub fn encode(self) -> Vec<u8> {
        let (kind, epoch, slot, frame) = self.parts();
        let mut out = Vec::with_capacity(CUT_PACKET_LEN);
        out.extend_from_slice(&CUT_MAGIC);
        out.push(CUT_VERSION);
        out.push(kind);
        out.extend_from_slice(&epoch.to_le_bytes());
        out.push(slot);
        out.extend_from_slice(&frame.to_le_bytes());
        out
    }

    /// Reads a cut packet; `None` for another version, an unknown kind or
    /// a wrong length.
    pub fn decode(data: &[u8]) -> Option<CutPacket> {
        if data.len() != CUT_PACKET_LEN || !is_cut_packet(data) || data[4] != CUT_VERSION {
            return None;
        }
        let epoch = u32::from_le_bytes([data[6], data[7], data[8], data[9]]);
        let slot = data[10];
        let frame = u32::from_le_bytes([data[11], data[12], data[13], data[14]]);
        Some(match data[5] {
            1 => CutPacket::Probe { epoch, slot },
            2 => CutPacket::Reply {
                epoch,
                slot,
                next_frame: frame,
            },
            3 => CutPacket::Cut { epoch, slot, frame },
            4 => CutPacket::CutAck { epoch, slot },
            5 => CutPacket::Release { epoch, slot },
            _ => return None,
        })
    }
}

/// Whether a received payload is a cut packet (of any version).
pub fn is_cut_packet(data: &[u8]) -> bool {
    data.len() >= 5 && data[..4] == CUT_MAGIC
}

/// The serving survivor's side of one cut.
#[derive(Debug, Clone)]
pub struct CutServe {
    pub epoch: u32,
    /// The dead slot.
    pub slot: u32,
    /// Our own next frame when we held our game.
    pub own_next: u32,
    /// Each survivor's held frame, once it answered.
    pub replies: [Option<u32>; crate::command::MAX_SLOTS],
    /// Survivors we still wait to hear from.
    pub waiting: u8,
    /// The point, once every survivor answered.
    pub cut: Option<u32>,
    /// Survivors that have not acked the cut.
    pub unacked: u8,
    /// When probes or cuts last went out.
    pub last_send: Option<NetMillis>,
    /// The rejoin was begun at the point; only acks are still collected.
    pub served: bool,
}

impl CutServe {
    /// A new cut of `slot` held at `own_next`, waiting for `survivors`.
    pub fn new(epoch: u32, slot: u32, own_next: u32, survivors: u8) -> Self {
        Self {
            epoch,
            slot,
            own_next,
            replies: [None; crate::command::MAX_SLOTS],
            waiting: survivors,
            cut: None,
            unacked: 0,
            last_send: None,
            served: false,
        }
    }

    /// The point once nobody is left to answer: the latest held frame.
    pub fn point(&self) -> Option<u32> {
        (self.waiting == 0).then(|| {
            self.replies
                .iter()
                .flatten()
                .copied()
                .fold(self.own_next, u32::max)
        })
    }
}

/// A survivor's hold on its game for a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutGate {
    pub epoch: u32,
    /// The dead slot.
    pub slot: u32,
    /// The serving survivor.
    pub server: u32,
    /// Frames from this one on wait.
    pub frame: u32,
    /// When we took the hold.
    pub since: NetMillis,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_round_trip() {
        for packet in [
            CutPacket::Probe { epoch: 7, slot: 2 },
            CutPacket::Reply {
                epoch: 0xdead_beef,
                slot: 0,
                next_frame: 20_139,
            },
            CutPacket::Cut {
                epoch: 1,
                slot: 7,
                frame: u32::MAX,
            },
            CutPacket::CutAck { epoch: 9, slot: 3 },
            CutPacket::Release { epoch: 9, slot: 3 },
        ] {
            let bytes = packet.encode();
            assert_eq!(bytes.len(), CUT_PACKET_LEN);
            assert!(is_cut_packet(&bytes));
            assert!(!crate::recovery::is_recovery_packet(&bytes));
            assert_eq!(CutPacket::decode(&bytes), Some(packet));
        }
    }

    #[test]
    fn another_version_or_kind_is_ignored() {
        let mut bytes = CutPacket::Probe { epoch: 1, slot: 1 }.encode();
        bytes[4] = CUT_VERSION + 1;
        assert!(is_cut_packet(&bytes));
        assert_eq!(CutPacket::decode(&bytes), None);
        let mut bytes = CutPacket::Probe { epoch: 1, slot: 1 }.encode();
        bytes[5] = 99;
        assert_eq!(CutPacket::decode(&bytes), None);
        assert_eq!(CutPacket::decode(&bytes[..10]), None);
    }

    #[test]
    fn the_point_is_the_latest_held_frame() {
        let mut serve = CutServe::new(1, 0, 9436, 0b1100);
        assert_eq!(serve.point(), None);
        serve.replies[2] = Some(9437);
        serve.waiting &= !0b0100;
        assert_eq!(serve.point(), None);
        serve.replies[3] = Some(9430);
        serve.waiting &= !0b1000;
        assert_eq!(serve.point(), Some(9437));
    }
}
