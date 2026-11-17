//! Ordered command lists, retail `NetCommandRef.cpp`, `NetCommandList.cpp`
//! and `NetCommandWrapperList.cpp`.
//!
//! Retail's `NetCommandList` is a doubly linked list of `NetCommandRef`s
//! insertion-sorted by command type, then player ID, then sort number,
//! with a fast path that appends after the last inserted node. The exact
//! placement rules (including the fast path's quirky test) decide the
//! order commands reach the game, so they are mirrored step by step over a
//! `Vec`; the node pointer `m_lastMessageInserted` becomes an index.

use crate::command::{NetCommandBody, NetCommandMsg, NetCommandType, SharedCommand};

/// `NetCommandRef`: a list node holding a shared message and the relay
/// mask this particular copy is sent with.
#[derive(Debug, Clone)]
pub struct NetCommandRef {
    /// `m_msg`.
    pub command: SharedCommand,
    /// `m_relay`.
    pub relay: u8,
    /// `m_timeLastSent`, a 32-bit `time_t` holding `timeGetTime`
    /// milliseconds; -1 until first sent.
    pub time_last_sent: i32,
    /// Port addition: when this copy first went out (-1 until then), for
    /// the enhanced profile's round-trip estimate. Not on the wire.
    pub time_first_sent: i32,
    /// Port addition (the Enhanced mesh): this copy went out again after
    /// its resend timeout ran out, not just riding along in a packet that
    /// was going anyway, so its ack no longer times one crossing. Not on
    /// the wire.
    pub rto_resent: bool,
    /// Port addition (the Enhanced mesh): when this direct copy was last
    /// hedged through the packet router, and how many times (backoff).
    /// Not on the wire.
    pub hedged_at: i32,
    pub hedges: u8,
}

impl NetCommandRef {
    /// `NetCommandRef::NetCommandRef`. Retail leaves `m_relay`
    /// uninitialised; every caller sets it, and the port starts it at 0.
    pub fn new(command: SharedCommand) -> Self {
        Self {
            command,
            relay: 0,
            time_last_sent: -1,
            time_first_sent: -1,
            rto_resent: false,
            hedged_at: -1,
            hedges: 0,
        }
    }

    /// `getCommand`.
    pub fn command(&self) -> &NetCommandMsg {
        &self.command
    }
}

/// `NetCommandList::isEqualCommandMsg`. Commands with IDs are equal when
/// player and ID match, whatever their types; others compare type, player
/// and, for acks only, the acked command.
pub fn is_equal_command_msg(msg1: &NetCommandMsg, msg2: &NetCommandMsg) -> bool {
    let type1 = msg1.command_type();
    let type2 = msg2.command_type();
    if type1.requires_command_id() != type2.requires_command_id() {
        return false;
    }
    if type1.requires_command_id() {
        return msg1.player_id == msg2.player_id && msg1.id == msg2.id;
    }
    if type1 != type2 || msg1.player_id != msg2.player_id {
        return false;
    }
    match (&msg1.body, &msg2.body) {
        (NetCommandBody::AckStage1(a), NetCommandBody::AckStage1(b))
        | (NetCommandBody::AckStage2(a), NetCommandBody::AckStage2(b))
        | (NetCommandBody::AckBoth(a), NetCommandBody::AckBoth(b)) => {
            a.original_player_id == b.original_player_id && a.command_id == b.command_id
        }
        _ => false,
    }
}

/// `NetCommandList`.
#[derive(Debug, Clone, Default)]
pub struct NetCommandList {
    refs: Vec<NetCommandRef>,
    /// `m_lastMessageInserted` as an index into `refs`.
    last_inserted: Option<usize>,
}

fn type_of(r: &NetCommandRef) -> i32 {
    r.command.command_type().value()
}

impl NetCommandList {
    pub fn new() -> Self {
        Self::default()
    }

    /// `NetCommandList::init` / `reset`: empties the list.
    pub fn reset(&mut self) {
        self.refs.clear();
        self.last_inserted = None;
    }

    /// `length`.
    pub fn len(&self) -> usize {
        self.refs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// Walks the list head to tail (`getFirstMessage` / `getNext`).
    pub fn iter(&self) -> std::slice::Iter<'_, NetCommandRef> {
        self.refs.iter()
    }

    /// Mutable walk, for callers that update relays or send times.
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, NetCommandRef> {
        self.refs.iter_mut()
    }

    pub fn get(&self, index: usize) -> Option<&NetCommandRef> {
        self.refs.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut NetCommandRef> {
        self.refs.get_mut(index)
    }

    /// `getFirstMessage`.
    pub fn first(&self) -> Option<&NetCommandRef> {
        self.refs.first()
    }

    /// Inserts `node` at `index` and makes it the last inserted.
    fn insert_at(&mut self, index: usize, node: NetCommandRef) -> &mut NetCommandRef {
        self.refs.insert(index, node);
        self.last_inserted = Some(index);
        &mut self.refs[index]
    }

    /// `NetCommandList::addMessage`: insert-sorts a new reference to
    /// `msg` (relay 0) and returns it, or `None` when an equal command is
    /// already where the new one would go.
    pub fn add_message(&mut self, msg: SharedCommand) -> Option<&mut NetCommandRef> {
        let node = NetCommandRef::new(msg);
        if self.refs.is_empty() {
            return Some(self.insert_at(0, node));
        }
        let new_type = type_of(&node);
        let new_player = node.command.player_id;
        let new_id = node.command.id;
        let new_sort = node.command.sort_number();

        if let Some(li) = self.last_inserted {
            let last = &self.refs[li];
            let next = self.refs.get(li + 1);
            // Retail's test compares the next node's type, player and ID
            // with `||`, not lexicographically.
            if type_of(last) == new_type
                && last.command.player_id == new_player
                && last.command.id < new_id
                && next.is_none_or(|n| {
                    type_of(n) > new_type
                        || n.command.player_id > new_player
                        || n.command.id > new_id
                })
            {
                if is_equal_command_msg(&last.command, &node.command) {
                    return None;
                }
                return Some(self.insert_at(li + 1, node));
            }
        }

        let last_index = self.refs.len() - 1;
        if new_type > type_of(&self.refs[last_index]) {
            if is_equal_command_msg(&self.refs[last_index].command, &node.command) {
                return None;
            }
            return Some(self.insert_at(last_index + 1, node));
        }

        if new_type < type_of(&self.refs[0]) {
            if is_equal_command_msg(&self.refs[0].command, &node.command) {
                return None;
            }
            return Some(self.insert_at(0, node));
        }

        // Find the start of the command type.
        let mut index = 0;
        while index < self.refs.len() && new_type > type_of(&self.refs[index]) {
            index += 1;
        }
        if index == self.refs.len() {
            return self.append_unless_equal_to_last(node);
        }

        // Then the player's position.
        while index < self.refs.len()
            && new_type == type_of(&self.refs[index])
            && new_player > self.refs[index].command.player_id
        {
            index += 1;
        }
        if index == self.refs.len() {
            return self.append_unless_equal_to_last(node);
        }

        // Then the place by sort number within the player's run.
        while index < self.refs.len()
            && new_type == type_of(&self.refs[index])
            && new_player == self.refs[index].command.player_id
            && new_sort > self.refs[index].command.sort_number()
        {
            index += 1;
        }
        if index == self.refs.len() {
            return self.append_unless_equal_to_last(node);
        }

        if is_equal_command_msg(&self.refs[index].command, &node.command) {
            return None;
        }
        Some(self.insert_at(index, node))
    }

    fn append_unless_equal_to_last(&mut self, node: NetCommandRef) -> Option<&mut NetCommandRef> {
        let last_index = self.refs.len() - 1;
        if is_equal_command_msg(&self.refs[last_index].command, &node.command) {
            return None;
        }
        Some(self.insert_at(last_index + 1, node))
    }

    /// `NetCommandList::addMessage` followed by `setRelay`, the pattern
    /// every retail caller uses.
    pub fn add_message_with_relay(&mut self, msg: SharedCommand, relay: u8) -> bool {
        match self.add_message(msg) {
            Some(node) => {
                node.relay = relay;
                true
            }
            None => false,
        }
    }

    /// `NetCommandList::appendList`: adds each of `list`'s commands in
    /// order, keeping their relays.
    pub fn append_list(&mut self, list: &NetCommandList) {
        for node in &list.refs {
            if let Some(added) = self.add_message(node.command.clone()) {
                added.relay = node.relay;
            }
        }
    }

    /// `NetCommandList::removeMessage` by position; returns the node.
    pub fn remove(&mut self, index: usize) -> NetCommandRef {
        let node = self.refs.remove(index);
        self.last_inserted = match self.last_inserted {
            // Retail moves the marker to the removed node's next.
            Some(li) if li == index => (index < self.refs.len()).then_some(index),
            Some(li) if li > index => Some(li - 1),
            other => other,
        };
        node
    }

    /// `NetCommandList::findMessage(NetCommandMsg *)`: the first node equal
    /// to `msg` under [`is_equal_command_msg`].
    pub fn find_message(&self, msg: &NetCommandMsg) -> Option<usize> {
        self.refs
            .iter()
            .position(|node| is_equal_command_msg(&node.command, msg))
    }

    /// `NetCommandList::findMessage(commandID, playerID)`: only commands
    /// that carry IDs can match.
    pub fn find_message_by_id(&self, command_id: u16, player_id: u8) -> Option<usize> {
        self.refs.iter().position(|node| {
            node.command.command_type().requires_command_id()
                && node.command.id == command_id
                && node.command.player_id == u32::from(player_id)
        })
    }

    /// Removes and returns every node, head first.
    pub fn take_all(&mut self) -> Vec<NetCommandRef> {
        self.last_inserted = None;
        std::mem::take(&mut self.refs)
    }
}

impl<'a> IntoIterator for &'a NetCommandList {
    type Item = &'a NetCommandRef;
    type IntoIter = std::slice::Iter<'a, NetCommandRef>;
    fn into_iter(self) -> Self::IntoIter {
        self.refs.iter()
    }
}

/// `NetCommandWrapperListNode`: reassembly state for one wrapped command.
#[derive(Debug, Clone)]
struct WrapperNode {
    command_id: u16,
    data: Vec<u8>,
    chunks_present: Vec<bool>,
    num_chunks_present: u32,
}

impl WrapperNode {
    fn new(num_chunks: u32, total_data_length: u32, wrapped_command_id: u16) -> Self {
        Self {
            command_id: wrapped_command_id,
            data: vec![0; total_data_length as usize],
            chunks_present: vec![false; num_chunks as usize],
            num_chunks_present: 0,
        }
    }

    fn num_chunks(&self) -> u32 {
        self.chunks_present.len() as u32
    }

    /// `isComplete`.
    fn is_complete(&self) -> bool {
        self.num_chunks_present == self.num_chunks()
    }

    /// `getPercentComplete`: `min(99, REAL_TO_INT(present/total*100))`,
    /// 100 once complete.
    fn percent_complete(&self) -> i32 {
        if self.is_complete() {
            100
        } else {
            let fraction = self.num_chunks_present as f32 / self.num_chunks() as f32 * 100.0f32;
            99.min(fraction.trunc() as i32)
        }
    }

    /// `copyChunkData`. Retail `memcpy`s without bounds checks; a chunk
    /// that would run past the buffer is clipped here.
    fn copy_chunk_data(&mut self, chunk_number: u32, offset: u32, chunk: &[u8]) {
        if chunk_number >= self.num_chunks() {
            return;
        }
        if self.chunks_present[chunk_number as usize] {
            return;
        }
        self.chunks_present[chunk_number as usize] = true;
        let start = (offset as usize).min(self.data.len());
        let end = start.saturating_add(chunk.len()).min(self.data.len());
        self.data[start..end].copy_from_slice(&chunk[..end - start]);
        self.num_chunks_present += 1;
    }
}

/// `NetCommandWrapperList`: collects wrapper chunks and rebuilds the
/// commands they carry.
#[derive(Debug, Clone, Default)]
pub struct NetCommandWrapperList {
    /// `m_list`, head first; retail pushes new nodes at the head.
    nodes: Vec<WrapperNode>,
}

impl NetCommandWrapperList {
    pub fn new() -> Self {
        Self::default()
    }

    /// `init` / `reset`.
    pub fn reset(&mut self) {
        self.nodes.clear();
    }

    /// `getPercentComplete`: 0 for an unknown wrapped command.
    pub fn percent_complete(&self, wrapped_command_id: u16) -> i32 {
        self.nodes
            .iter()
            .find(|node| node.command_id == wrapped_command_id)
            .map_or(0, WrapperNode::percent_complete)
    }

    /// `processWrapper`: files one chunk under its wrapped command ID.
    /// Non-wrapper messages are ignored (retail would misread them).
    pub fn process_wrapper(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::Wrapper(wrapper) = &msg.body else {
            return;
        };
        let index = match self
            .nodes
            .iter()
            .position(|node| node.command_id == wrapper.wrapped_command_id)
        {
            Some(index) => index,
            None => {
                self.nodes.insert(
                    0,
                    WrapperNode::new(
                        wrapper.num_chunks,
                        wrapper.total_data_length,
                        wrapper.wrapped_command_id,
                    ),
                );
                0
            }
        };
        self.nodes[index].copy_chunk_data(wrapper.chunk_number, wrapper.data_offset, &wrapper.data);
    }

    /// `getReadyCommands`: rebuilds every complete command with
    /// `NetPacket::ConstructNetCommandMsgFromRawData`, removes its node,
    /// and returns them in a sorted list (with their parsed relays).
    pub fn get_ready_commands(&mut self) -> NetCommandList {
        let mut ready = NetCommandList::new();
        let mut index = 0;
        while index < self.nodes.len() {
            if self.nodes[index].is_complete() {
                let node = self.nodes.remove(index);
                if let Some(rebuilt) =
                    crate::packet::construct_net_command_msg_from_raw_data(&node.data)
                {
                    ready.add_message_with_relay(rebuilt.command, rebuilt.relay);
                }
            } else {
                index += 1;
            }
        }
        ready
    }

    /// Number of commands still being reassembled.
    pub fn pending(&self) -> usize {
        self.nodes.len()
    }
}

/// Convenience used by tests and callers that only need types in order.
pub fn command_types(list: &NetCommandList) -> Vec<NetCommandType> {
    list.iter()
        .map(|node| node.command.command_type())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{AckData, GameMessage};

    fn game(player: u32, id: u16) -> SharedCommand {
        let mut msg = NetCommandMsg::game_command(GameMessage::new(1));
        msg.player_id = player;
        msg.id = id;
        msg.shared()
    }

    fn frame(player: u32, id: u16) -> SharedCommand {
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.player_id = player;
        msg.id = id;
        msg.shared()
    }

    fn keys(list: &NetCommandList) -> Vec<(i32, u32, u16)> {
        list.iter()
            .map(|n| {
                (
                    n.command.command_type().value(),
                    n.command.player_id,
                    n.command.id,
                )
            })
            .collect()
    }

    #[test]
    fn sorts_by_type_then_player_then_id() {
        let mut list = NetCommandList::new();
        list.add_message(game(1, 5));
        list.add_message(frame(0, 7));
        list.add_message(game(0, 9));
        list.add_message(game(0, 8));
        list.add_message(game(1, 4));
        assert_eq!(
            keys(&list),
            vec![(3, 0, 7), (4, 0, 8), (4, 0, 9), (4, 1, 4), (4, 1, 5)]
        );
    }

    #[test]
    fn duplicates_are_refused_even_across_types_with_ids() {
        let mut list = NetCommandList::new();
        assert!(list.add_message(game(0, 1)).is_some());
        assert!(list.add_message(game(0, 1)).is_none());
        // A frame info with the same player and ID counts as equal too, but
        // it sorts ahead of game commands and is compared with the head.
        assert!(list.add_message(frame(0, 1)).is_none());
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn fast_path_quirk_appends_after_last_inserted() {
        // Last inserted is (4,0,1); next is (4,1,0). The fast path checks
        // next.player > new.player || ..., so (4,0,2) goes right after.
        let mut list = NetCommandList::new();
        list.add_message(game(1, 0));
        list.add_message(game(0, 1));
        list.add_message(game(0, 2));
        assert_eq!(keys(&list), vec![(4, 0, 1), (4, 0, 2), (4, 1, 0)]);
    }

    #[test]
    fn acks_sort_by_acked_id() {
        let ack = |player: u32, command_id: u16| {
            let mut msg = NetCommandMsg::new(NetCommandBody::AckBoth(AckData {
                command_id,
                original_player_id: 2,
            }));
            msg.player_id = player;
            msg.shared()
        };
        let mut list = NetCommandList::new();
        list.add_message(ack(0, 30));
        list.add_message(ack(0, 10));
        list.add_message(ack(0, 20));
        let ids: Vec<u16> = list
            .iter()
            .map(|n| n.command.body.ack().unwrap().command_id)
            .collect();
        assert_eq!(ids, vec![10, 20, 30]);
        assert!(list.add_message(ack(0, 20)).is_none());
    }

    #[test]
    fn remove_moves_marker_to_next() {
        let mut list = NetCommandList::new();
        list.add_message(game(0, 1));
        list.add_message(game(0, 2));
        let removed = list.remove(1);
        assert_eq!(removed.command.id, 2);
        assert_eq!(list.len(), 1);
        assert_eq!(list.find_message_by_id(1, 0), Some(0));
        assert_eq!(list.find_message_by_id(2, 0), None);
    }
}
