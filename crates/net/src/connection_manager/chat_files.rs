//! Chat, file transfer (maps sent to players who lack them) and load
//! progress: the commands retail hands to the UI rather than to the game
//! logic.

use super::{bit, ConnectionCore, NetEvent};
use crate::command::{NetCommandBody, NetCommandMsg};
use crate::connection::Connection;

impl ConnectionCore {
    pub(super) fn sender_name(&self, player_id: u32) -> Vec<u16> {
        if player_id == self.local_slot {
            self.local_user.name.clone()
        } else if self.live_connection(player_id) {
            self.connection(player_id)
                .and_then(Connection::user)
                .map(|user| user.name.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    /// `processDisconnectChat`.
    pub(super) fn process_disconnect_chat(&mut self, msg: &NetCommandMsg) {
        if let NetCommandBody::DisconnectChat { text } = &msg.body {
            let name = self.sender_name(msg.player_id);
            self.events.push(NetEvent::DisconnectChat {
                from_slot: msg.player_id,
                name,
                text: text.clone(),
            });
        }
    }

    /// `processChat`.
    pub(super) fn process_chat(&mut self, msg: &NetCommandMsg) {
        if let NetCommandBody::Chat { text, player_mask } = &msg.body {
            let name = self.sender_name(msg.player_id);
            self.events.push(NetEvent::Chat {
                from_slot: msg.player_id,
                name,
                text: text.clone(),
                player_mask: *player_mask,
            });
        }
    }

    /// `processFile`: hands the file over and reports it complete.
    pub(super) fn process_file(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::File {
            portable_filename,
            data,
        } = &msg.body
        else {
            return;
        };
        self.events.push(NetEvent::FileReceived {
            from_slot: msg.player_id,
            portable_filename: portable_filename.clone(),
            data: data.clone(),
        });
        let command_id = msg.id;
        let new_progress = 100;
        if let Some(map) = self.file_progress_map.get_mut(self.local_slot as usize) {
            map.insert(command_id, new_progress);
        }
        let progress_mask = 0xff ^ bit(self.local_slot);
        let progress = self
            .local_msg(NetCommandBody::FileProgress {
                file_id: command_id,
                progress: new_progress,
            })
            .shared();
        self.send_local_command(&progress, progress_mask);
        self.process_file_progress(&progress);
    }

    /// `processFileAnnounce`.
    pub(super) fn process_file_announce(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FileAnnounce {
            portable_filename,
            file_id,
            player_mask,
        } = &msg.body
        else {
            return;
        };
        self.file_command_map
            .insert(*file_id, portable_filename.clone());
        self.file_recipient_mask_map.insert(*file_id, *player_mask);
        for (slot, map) in self.file_progress_map.iter_mut().enumerate() {
            let progress = if bit(slot as u32) & player_mask != 0 {
                0
            } else {
                100
            };
            map.insert(*file_id, progress);
        }
    }

    /// `processFileProgress`.
    pub(super) fn process_file_progress(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FileProgress { file_id, progress } = msg.body else {
            return;
        };
        if let Some(map) = self.file_progress_map.get_mut(msg.player_id as usize) {
            let old = *map.entry(file_id).or_insert(0);
            map.insert(file_id, old.max(progress));
        }
    }

    /// `processProgress`.
    pub(super) fn process_progress(&mut self, msg: &NetCommandMsg) {
        if let NetCommandBody::Progress { percentage } = msg.body {
            self.events.push(NetEvent::LoadProgress {
                slot: msg.player_id,
                percentage,
            });
        }
    }

    /// `sendChat`.
    pub fn send_chat(&mut self, text: Vec<u16>, player_mask: i32, execution_frame: u32) {
        let mut msg = self.local_msg(NetCommandBody::Chat { text, player_mask });
        msg.execution_frame = execution_frame;
        let msg = msg.shared();
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
        self.process_chat(&msg);
    }

    /// `sendDisconnectChat`.
    pub fn send_disconnect_chat(&mut self, text: Vec<u16>) {
        let msg = self
            .local_msg(NetCommandBody::DisconnectChat { text })
            .shared();
        self.send_local_command_direct(&msg, 0xff ^ bit(self.local_slot));
        self.process_disconnect_chat(&msg);
    }

    /// `sendFileAnnounce`. Retail first checks that the file exists and is
    /// not empty, and announces its real path; the caller does that check
    /// here and the portable name is the file's key.
    pub fn send_file_announce(&mut self, portable_filename: Vec<u8>, player_mask: u8) -> u16 {
        let announce_mask = 0xff ^ bit(self.local_slot);
        let mut msg = NetCommandMsg::new(NetCommandBody::FileAnnounce {
            portable_filename: portable_filename.clone(),
            file_id: 0,
            player_mask,
        });
        msg.player_id = self.local_slot;
        msg.id = self.next_id();
        let file_id = self.next_id();
        msg.body = NetCommandBody::FileAnnounce {
            portable_filename,
            file_id,
            player_mask,
        };
        let msg = msg.shared();
        self.process_file_announce(&msg);
        self.send_local_command(&msg, announce_mask);
        file_id
    }

    /// `sendFile`, with the file's bytes passed in (retail reads them, and
    /// compresses Targas only when built with `COMPRESS_TARGAS`).
    pub fn send_file(
        &mut self,
        portable_filename: Vec<u8>,
        data: Vec<u8>,
        player_mask: u8,
        command_id: u16,
    ) {
        let mut msg = NetCommandMsg::new(NetCommandBody::File {
            portable_filename,
            data,
        });
        msg.player_id = self.local_slot;
        msg.id = command_id;
        self.send_local_command(&msg.shared(), player_mask);
    }

    /// `getFileTransferProgress`.
    pub fn get_file_transfer_progress(&self, player_id: u32, portable_filename: &[u8]) -> i32 {
        for (id, name) in &self.file_command_map {
            if name.as_slice() == portable_filename {
                return self
                    .file_progress_map
                    .get(player_id as usize)
                    .and_then(|map| map.get(id))
                    .copied()
                    .unwrap_or(0);
            }
        }
        0
    }

    /// `updateLoadProgress`.
    pub fn update_load_progress(&mut self, progress: u8) {
        let msg = self
            .local_msg(NetCommandBody::Progress {
                percentage: progress,
            })
            .shared();
        self.process_progress(&msg);
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
    }

    /// `loadProgressComplete`.
    ///
    /// Retail asks `DoesCommandRequireACommandID` while the plain
    /// `NetCommandMsg`'s type is still `NETCOMMANDTYPE_UNKNOWN` and sets
    /// `NETCOMMANDTYPE_LOADCOMPLETE` afterwards, so the command goes out
    /// with ID 0 and the generator does not advance. (`sendTimeOutGameStart`
    /// sets its type first and does take an ID.)
    pub fn load_progress_complete(&mut self) {
        let mut msg = NetCommandMsg::new(NetCommandBody::LoadComplete);
        msg.player_id = self.local_slot;
        let msg = msg.shared();
        self.events.push(NetEvent::LoadComplete {
            slot: self.local_slot,
        });
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
    }

    /// `sendTimeOutGameStart`.
    pub fn send_time_out_game_start(&mut self) {
        let msg = self.local_msg(NetCommandBody::TimeoutStart).shared();
        self.events.push(NetEvent::TimeOutGameStart);
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
    }
}
