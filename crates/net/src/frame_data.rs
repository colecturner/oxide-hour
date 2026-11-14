//! Per-frame command bookkeeping, retail `FrameData.cpp` and
//! `FrameDataManager.cpp`, with the run-ahead constants of
//! `NetworkUtil.cpp`.
//!
//! Each connection (and the local player) has a [`FrameDataManager`]: a
//! ring of [`FRAME_DATA_LENGTH`] [`FrameData`] slots indexed by
//! `frame % FRAME_DATA_LENGTH`. A slot is ready when the number of
//! commands received equals the count the sender announced in its frame
//! info command.
//!
//! Retail's `-runahead` command-line switch can override `MIN_RUNAHEAD`
//! and `MAX_FRAMES_AHEAD` (and recompute `FRAME_DATA_LENGTH`); the port
//! uses the defaults as constants.

use crate::command::SharedCommand;
use crate::command_list::NetCommandList;

/// `MAX_FRAMES_AHEAD` (`NetworkUtil.cpp`).
pub const MAX_FRAMES_AHEAD: u32 = 128;
/// `MIN_RUNAHEAD` (`NetworkUtil.cpp`).
pub const MIN_RUNAHEAD: u32 = 10;
/// `FRAME_DATA_LENGTH = (MAX_FRAMES_AHEAD + 1) * 2`.
pub const FRAME_DATA_LENGTH: u32 = (MAX_FRAMES_AHEAD + 1) * 2;
/// `FRAMES_TO_KEEP = (MAX_FRAMES_AHEAD / 2) + 1`.
pub const FRAMES_TO_KEEP: u32 = (MAX_FRAMES_AHEAD / 2) + 1;

/// `FrameDataReturnType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDataReturnType {
    NotReady = 0,
    /// More commands arrived than announced; the slot was cleared and the
    /// frame must be resent.
    Resend = 1,
    Ready = 2,
}

/// `FrameData`: one frame's commands and counts.
#[derive(Debug, Clone)]
pub struct FrameData {
    frame: u32,
    /// `m_frameCommandCount`; `-1` (`u32::MAX`) until announced.
    frame_command_count: u32,
    command_count: u32,
    /// `m_commandList`; `None` until `init` (retail allocates lazily).
    command_list: Option<NetCommandList>,
    last_failed_cc: u32,
    last_failed_frame_cc: u32,
}

impl Default for FrameData {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameData {
    /// `FrameData::FrameData`.
    pub fn new() -> Self {
        Self {
            frame: 0,
            frame_command_count: u32::MAX,
            command_count: 0,
            command_list: None,
            last_failed_cc: 0,
            last_failed_frame_cc: 0,
        }
    }

    /// `FrameData::init`.
    pub fn init(&mut self) {
        self.frame = 0;
        match &mut self.command_list {
            Some(list) => list.reset(),
            None => self.command_list = Some(NetCommandList::new()),
        }
        self.frame_command_count = u32::MAX;
        self.command_count = 0;
        self.last_failed_cc = (-2i32) as u32;
        self.last_failed_frame_cc = (-2i32) as u32;
    }

    /// `FrameData::reset`.
    pub fn reset(&mut self) {
        self.init();
    }

    /// `getFrame`.
    pub fn frame(&self) -> u32 {
        self.frame
    }

    /// `setFrame`.
    pub fn set_frame(&mut self, frame: u32) {
        self.frame = frame;
    }

    /// `FrameData::allCommandsReady`. Logging (`debugSpewage`) only
    /// updates the last-failed counters, which are kept for parity.
    pub fn all_commands_ready(&mut self, debug_spewage: bool) -> FrameDataReturnType {
        if self.frame_command_count == self.command_count {
            self.last_failed_frame_cc = (-2i32) as u32;
            self.last_failed_cc = (-2i32) as u32;
            return FrameDataReturnType::Ready;
        }
        if debug_spewage
            && (self.last_failed_frame_cc != self.frame_command_count
                || self.last_failed_cc != self.command_count)
        {
            self.last_failed_frame_cc = self.frame_command_count;
            self.last_failed_cc = self.command_count;
        }
        if self.command_count > self.frame_command_count {
            self.reset();
            return FrameDataReturnType::Resend;
        }
        FrameDataReturnType::NotReady
    }

    /// `getCommandList` (an empty list before `init`).
    pub fn command_list(&self) -> Option<&NetCommandList> {
        self.command_list.as_ref()
    }

    /// Mutable `getCommandList`.
    pub fn command_list_mut(&mut self) -> Option<&mut NetCommandList> {
        self.command_list.as_mut()
    }

    /// `setFrameCommandCount`.
    pub fn set_frame_command_count(&mut self, count: u32) {
        self.frame_command_count = count;
    }

    /// `getFrameCommandCount`.
    pub fn frame_command_count(&self) -> u32 {
        self.frame_command_count
    }

    /// `getCommandCount`.
    pub fn command_count(&self) -> u32 {
        self.command_count
    }

    /// `FrameData::addCommand`: adds `msg` unless an equal command is
    /// already here, counting it. A command the sorted insert itself
    /// refuses still counts, as in retail.
    pub fn add_command(&mut self, msg: SharedCommand) {
        if self.command_list.is_none() {
            self.init();
        }
        let list = self.command_list.as_mut().expect("initialised above");
        if list.find_message(&msg).is_some() {
            return;
        }
        list.add_message(msg);
        self.command_count += 1;
    }

    /// `zeroFrame`.
    pub fn zero_frame(&mut self) {
        self.command_count = 0;
        self.frame_command_count = 0;
    }

    /// `destroyGameMessages`.
    pub fn destroy_game_messages(&mut self) {
        if let Some(list) = &mut self.command_list {
            list.reset();
            self.command_count = 0;
        }
    }
}

/// `FrameDataManager`.
#[derive(Debug, Clone)]
pub struct FrameDataManager {
    frame_data: Vec<FrameData>,
    is_local: bool,
    is_quitting: bool,
    quit_frame: u32,
}

fn index_of(frame: u32) -> usize {
    (frame % FRAME_DATA_LENGTH) as usize
}

impl FrameDataManager {
    /// `FrameDataManager::FrameDataManager(isLocal)`. Like retail, the
    /// slots are not initialised until [`Self::init`].
    pub fn new(is_local: bool) -> Self {
        Self {
            frame_data: (0..FRAME_DATA_LENGTH).map(|_| FrameData::new()).collect(),
            is_local,
            is_quitting: false,
            quit_frame: 0,
        }
    }

    /// `FrameDataManager::init`. The local manager's announced count
    /// tracks its received count, so local frames are always ready.
    pub fn init(&mut self) {
        let is_local = self.is_local;
        for data in &mut self.frame_data {
            data.init();
            if is_local {
                data.set_frame_command_count(data.command_count());
            }
        }
        self.is_quitting = false;
        self.quit_frame = 0;
    }

    /// `reset`.
    pub fn reset(&mut self) {
        self.init();
    }

    /// `setIsLocal`.
    pub fn set_is_local(&mut self, is_local: bool) {
        self.is_local = is_local;
    }

    pub fn is_local(&self) -> bool {
        self.is_local
    }

    /// `addNetCommandMsg`: files `msg` under its execution frame.
    pub fn add_net_command_msg(&mut self, msg: SharedCommand) {
        let index = index_of(msg.execution_frame);
        let data = &mut self.frame_data[index];
        data.add_command(msg);
        if self.is_local {
            data.set_frame_command_count(data.command_count());
        }
    }

    /// `allCommandsReady`.
    pub fn all_commands_ready(&mut self, frame: u32, debug_spewage: bool) -> FrameDataReturnType {
        self.frame_data[index_of(frame)].all_commands_ready(debug_spewage)
    }

    /// `getFrameCommandList`.
    pub fn frame_command_list(&self, frame: u32) -> Option<&NetCommandList> {
        self.frame_data[index_of(frame)].command_list()
    }

    /// Mutable `getFrameCommandList`.
    pub fn frame_command_list_mut(&mut self, frame: u32) -> Option<&mut NetCommandList> {
        self.frame_data[index_of(frame)].command_list_mut()
    }

    /// `resetFrame`: clears the slot; when advancing, labels it with the
    /// frame it will next hold (`frame + MAX_FRAMES_AHEAD`).
    pub fn reset_frame(&mut self, frame: u32, is_advancing: bool) {
        let data = &mut self.frame_data[index_of(frame)];
        data.reset();
        if is_advancing {
            data.set_frame(frame.wrapping_add(MAX_FRAMES_AHEAD));
        }
        if self.is_local {
            data.set_frame_command_count(data.command_count());
        }
    }

    /// `getCommandCount`.
    pub fn command_count(&self, frame: u32) -> u32 {
        self.frame_data[index_of(frame)].command_count()
    }

    /// `setFrameCommandCount`.
    pub fn set_frame_command_count(&mut self, frame: u32, count: u32) {
        self.frame_data[index_of(frame)].set_frame_command_count(count);
    }

    /// `getFrameCommandCount`.
    pub fn frame_command_count(&self, frame: u32) -> u32 {
        self.frame_data[index_of(frame)].frame_command_count()
    }

    /// `zeroFrames`: zeroes both counts for `num_frames` slots from
    /// `starting_frame`, wrapping round the ring.
    pub fn zero_frames(&mut self, starting_frame: u32, num_frames: u32) {
        let mut index = index_of(starting_frame);
        for _ in 0..num_frames {
            self.frame_data[index].zero_frame();
            index = (index + 1) % FRAME_DATA_LENGTH as usize;
        }
    }

    /// `destroyGameMessages`.
    pub fn destroy_game_messages(&mut self) {
        for data in &mut self.frame_data {
            data.destroy_game_messages();
        }
    }

    /// `setQuitFrame`.
    pub fn set_quit_frame(&mut self, frame: u32) {
        self.is_quitting = true;
        self.quit_frame = frame;
    }

    /// `getQuitFrame`.
    pub fn quit_frame(&self) -> u32 {
        self.quit_frame
    }

    /// `getIsQuitting`.
    pub fn is_quitting(&self) -> bool {
        self.is_quitting
    }

    /// The slot for `frame`.
    pub fn frame_data(&self, frame: u32) -> &FrameData {
        &self.frame_data[index_of(frame)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{GameMessage, NetCommandMsg};

    fn game(frame: u32, id: u16) -> SharedCommand {
        let mut msg = NetCommandMsg::game_command(GameMessage::new(1));
        msg.execution_frame = frame;
        msg.id = id;
        msg.shared()
    }

    #[test]
    fn constants_match_network_util() {
        assert_eq!(FRAME_DATA_LENGTH, 258);
        assert_eq!(FRAMES_TO_KEEP, 65);
    }

    #[test]
    fn remote_frame_is_ready_once_counts_match() {
        let mut manager = FrameDataManager::new(false);
        manager.init();
        assert_eq!(
            manager.all_commands_ready(5, false),
            FrameDataReturnType::NotReady
        );
        manager.set_frame_command_count(5, 2);
        manager.add_net_command_msg(game(5, 1));
        manager.add_net_command_msg(game(5, 1));
        assert_eq!(manager.command_count(5), 1);
        assert_eq!(
            manager.all_commands_ready(5, true),
            FrameDataReturnType::NotReady
        );
        manager.add_net_command_msg(game(5, 2));
        assert_eq!(
            manager.all_commands_ready(5, false),
            FrameDataReturnType::Ready
        );
        // The same slot serves frame 5 + FRAME_DATA_LENGTH.
        assert_eq!(manager.command_count(5 + FRAME_DATA_LENGTH), 2);
    }

    #[test]
    fn too_many_commands_resets_and_asks_for_resend() {
        let mut manager = FrameDataManager::new(false);
        manager.init();
        manager.set_frame_command_count(3, 1);
        manager.add_net_command_msg(game(3, 1));
        manager.add_net_command_msg(game(3, 2));
        assert_eq!(
            manager.all_commands_ready(3, false),
            FrameDataReturnType::Resend
        );
        assert_eq!(manager.command_count(3), 0);
        assert_eq!(manager.frame_command_count(3), u32::MAX);
    }

    #[test]
    fn local_frames_are_always_ready() {
        let mut manager = FrameDataManager::new(true);
        manager.init();
        assert_eq!(
            manager.all_commands_ready(9, false),
            FrameDataReturnType::Ready
        );
        manager.add_net_command_msg(game(9, 1));
        assert_eq!(
            manager.all_commands_ready(9, false),
            FrameDataReturnType::Ready
        );
        manager.reset_frame(9, true);
        assert_eq!(manager.frame_data(9).frame(), 9 + MAX_FRAMES_AHEAD);
        assert_eq!(manager.command_count(9), 0);
    }

    #[test]
    fn zero_frames_wraps_the_ring() {
        let mut manager = FrameDataManager::new(false);
        manager.init();
        manager.zero_frames(FRAME_DATA_LENGTH - 1, 2);
        assert_eq!(manager.frame_command_count(FRAME_DATA_LENGTH - 1), 0);
        assert_eq!(manager.frame_command_count(0), 0);
        assert_eq!(manager.frame_command_count(1), u32::MAX);
    }
}
