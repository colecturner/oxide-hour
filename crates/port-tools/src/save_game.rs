// Based on EA's GameState.cpp, GameStateMap.cpp and CampaignManager.cpp;
// see reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/System/
// SaveGame/ and Source/GameClient/System/CampaignManager.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Save games in retail's file layout (`GameState::xferSaveData`): named
//! blocks, each a size and its payload, then `SG_EOF`.
//!
//! The blocks follow retail's registration order (`GameState.cpp:313-329`):
//! `CHUNK_GameState` (the description, map label, date and campaign),
//! `CHUNK_Campaign` (`CampaignManager::xfer` version 5),
//! `CHUNK_GameStateMap` (the embedded map, the ID counter and, for a
//! skirmish, its `SkirmishGameInfo`), then the logic's blocks as
//! [`oxide_hour_logic::snapshot::save_blocks`] gives them:
//! `CHUNK_TeamFactory`, `CHUNK_Players`, `CHUNK_GameLogic`,
//! `CHUNK_ScriptEngine`, `CHUNK_SidesList` and `CHUNK_Partition` in
//! retail's layouts, with the port's own blocks for what those layouts do
//! not carry. The port's `CHUNK_IronDunesSlab` goes before
//! `CHUNK_TeamFactory`, as the logic's load needs it first; the others
//! follow `CHUNK_Partition`. `CHUNK_TacticalView` (`View::xfer` version 1:
//! the camera's angle and position) is written after `CHUNK_SidesList`,
//! where retail registers it. Last is [`START_BLOCK`], the client's own
//! description of how the game started, for it to start the same map and
//! seats before the logic's blocks load into that game. Retail skips a
//! block it does not know by its size (`GameState.cpp:1437-1447`).
//!
//! Older port saves held [`JOURNAL_BLOCK`] instead of the logic's blocks:
//! the game's start, each frame's commands and the client's answers, for a
//! load to run the same game to the saved frame. Such a save still loads
//! that way ([`Resume`]).
use crate::headless::LiveFrame;
use oxide_hour_core::xfer::{Snapshot, Xfer, XferLoad, XferMode, XferSave, XferVersion};
use oxide_hour_formats::save_game::{
    GameState, GameStateMap, MapDirectories, SaveGameInfo, SkirmishGameInfo, CAMPAIGN_BLOCK_STRING,
    GAME_STATE_BLOCK_STRING, GAME_STATE_MAP_BLOCK_STRING, SAVE_FILE_EOF,
};
use oxide_hour_logic::command_list::{CommandList, GameMessage, MessageArgument};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::script_engine::{ScriptView, ViewHook};
use oxide_hour_logic::snapshot::{self, GameState as LogicState, LoadReport};
use oxide_hour_map::script::ScriptAction;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{self, Cursor};
use std::rc::Rc;

/// The registry name of `ThePartitionManager` (`GameState.cpp:326`).
pub const PARTITION_BLOCK_STRING: &[u8] = b"CHUNK_Partition";
/// The registry name of `TheTacticalView` (`GameState.cpp:323`).
pub const TACTICAL_VIEW_BLOCK_STRING: &[u8] = b"CHUNK_TacticalView";
/// `CHUNK_SidesList`, the logic's block `CHUNK_TacticalView` follows.
const SIDES_LIST_BLOCK_STRING: &[u8] = b"CHUNK_SidesList";
/// An older port save's journal block, after retail's.
// Save block names are wire names, kept from Iron Dunes for 1.0.0 compatibility.
pub const JOURNAL_BLOCK: &[u8] = b"CHUNK_IronDunesJournal";
/// The port's block with the client's description of the game's start.
pub const START_BLOCK: &[u8] = b"CHUNK_IronDunesStart";

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// `CampaignManager::xfer` version 5 (`CampaignManager.cpp:427-498`): the
/// campaign and mission names, the rank points, the difficulty, whether the
/// campaign is a challenge (with `TheChallengeGameInfo` then) and
/// `TheChallengeGenerals`' player template.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CampaignBlock {
    pub campaign: Vec<u8>,
    pub mission: Vec<u8>,
    pub rank_points: i32,
    /// `GameDifficulty`, an `Int` through `xferUser`.
    pub difficulty: i32,
    pub challenge: Option<SkirmishGameInfo>,
    pub player_template: i32,
}

impl CampaignBlock {
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current: XferVersion = 5;
        let mut version = current;
        xfer.xfer_version(&mut version, current)?;
        xfer.xfer_ascii_string(&mut self.campaign)?;
        xfer.xfer_ascii_string(&mut self.mission)?;
        if version >= 2 {
            xfer.xfer_int(&mut self.rank_points)?;
        }
        if version >= 3 {
            let mut bytes = self.difficulty.to_le_bytes();
            xfer.xfer_user(&mut bytes)?;
            self.difficulty = i32::from_le_bytes(bytes);
        }
        if version >= 4 {
            let mut challenge = self.challenge.is_some();
            xfer.xfer_bool(&mut challenge)?;
            if challenge {
                let info = self.challenge.get_or_insert_with(SkirmishGameInfo::default);
                xfer.xfer_snapshot(info)?;
            } else {
                self.challenge = None;
            }
        }
        if version >= 5 {
            xfer.xfer_int(&mut self.player_template)?;
        }
        Ok(())
    }
}

impl Snapshot for CampaignBlock {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        CampaignBlock::xfer(self, xfer)
    }
}

/// What a load replays: the client's description of the game's start, the
/// frames run, each frame's commands and the client's answers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Journal {
    /// The client's own description of how the game started, for it to
    /// start the same game again.
    pub start: Vec<u8>,
    /// The logic frame the save was made before.
    pub frame: u32,
    /// The commands each frame dispatched, with the frame, in order.
    pub commands: Vec<(u32, GameMessage)>,
    /// The client's answers to `isTimeFrozen`, `isCameraMovementFinished`
    /// and `hasMusicTrackCompleted`, with the frame, in order.
    pub answers: Vec<(u32, bool)>,
}

const ARGUMENT_TAGS: [u8; 11] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

fn xfer_argument(xfer: &mut dyn Xfer, argument: &mut MessageArgument) -> io::Result<()> {
    let mut tag = match argument {
        MessageArgument::Integer(_) => ARGUMENT_TAGS[0],
        MessageArgument::Real(_) => ARGUMENT_TAGS[1],
        MessageArgument::Boolean(_) => ARGUMENT_TAGS[2],
        MessageArgument::ObjectId(_) => ARGUMENT_TAGS[3],
        MessageArgument::DrawableId(_) => ARGUMENT_TAGS[4],
        MessageArgument::TeamId(_) => ARGUMENT_TAGS[5],
        MessageArgument::Location(_) => ARGUMENT_TAGS[6],
        MessageArgument::Pixel(_) => ARGUMENT_TAGS[7],
        MessageArgument::PixelRegion(_) => ARGUMENT_TAGS[8],
        MessageArgument::Timestamp(_) => ARGUMENT_TAGS[9],
        MessageArgument::WideChar(_) => ARGUMENT_TAGS[10],
    };
    xfer.xfer_unsigned_byte(&mut tag)?;
    if xfer.mode() == XferMode::Load {
        *argument = match tag {
            0 => MessageArgument::Integer(0),
            1 => MessageArgument::Real(0.0),
            2 => MessageArgument::Boolean(false),
            3 => MessageArgument::ObjectId(0),
            4 => MessageArgument::DrawableId(0),
            5 => MessageArgument::TeamId(0),
            6 => MessageArgument::Location([0.0; 3]),
            7 => MessageArgument::Pixel([0; 2]),
            8 => MessageArgument::PixelRegion([0; 4]),
            9 => MessageArgument::Timestamp(0),
            10 => MessageArgument::WideChar(0),
            _ => return Err(invalid(format!("unknown message argument type {tag}"))),
        };
    }
    match argument {
        MessageArgument::Integer(v) => xfer.xfer_int(v),
        MessageArgument::Real(v) => xfer.xfer_real(v),
        MessageArgument::Boolean(v) => xfer.xfer_bool(v),
        MessageArgument::ObjectId(v)
        | MessageArgument::DrawableId(v)
        | MessageArgument::TeamId(v)
        | MessageArgument::Timestamp(v) => xfer.xfer_unsigned_int(v),
        MessageArgument::Location(v) => v.iter_mut().try_for_each(|c| xfer.xfer_real(c)),
        MessageArgument::Pixel(v) => v.iter_mut().try_for_each(|c| xfer.xfer_int(c)),
        MessageArgument::PixelRegion(v) => v.iter_mut().try_for_each(|c| xfer.xfer_int(c)),
        MessageArgument::WideChar(v) => xfer.xfer_unsigned_short(v),
    }
}

fn xfer_count(xfer: &mut dyn Xfer, len: usize) -> io::Result<usize> {
    let mut count = u32::try_from(len).map_err(|_| invalid("too many journal entries"))?;
    xfer.xfer_unsigned_int(&mut count)?;
    Ok(count as usize)
}

impl Journal {
    /// Version 1: the start, the frame, the commands and the answers.
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current: XferVersion = 1;
        let mut version = current;
        xfer.xfer_version(&mut version, current)?;
        let len = xfer_count(xfer, self.start.len())?;
        self.start.resize(len, 0);
        xfer.xfer_user(&mut self.start)?;
        xfer.xfer_unsigned_int(&mut self.frame)?;
        let count = xfer_count(xfer, self.commands.len())?;
        if xfer.mode() == XferMode::Load {
            self.commands = vec![(0, GameMessage::new(0, 0)); count];
        }
        for (frame, message) in &mut self.commands {
            xfer.xfer_unsigned_int(frame)?;
            xfer.xfer_int(&mut message.kind)?;
            xfer.xfer_int(&mut message.player)?;
            let arguments = xfer_count(xfer, message.arguments.len())?;
            if xfer.mode() == XferMode::Load {
                message.arguments = vec![MessageArgument::Integer(0); arguments];
            }
            for argument in &mut message.arguments {
                xfer_argument(xfer, argument)?;
            }
        }
        let count = xfer_count(xfer, self.answers.len())?;
        if xfer.mode() == XferMode::Load {
            self.answers = vec![(0, false); count];
        }
        for (frame, answer) in &mut self.answers {
            xfer.xfer_unsigned_int(frame)?;
            xfer.xfer_bool(answer)?;
        }
        Ok(())
    }

    /// The commands a frame dispatches, as the client appended them.
    pub fn record(&mut self, frame: u32, commands: &CommandList) {
        self.commands
            .extend(commands.iter().map(|message| (frame, message.clone())));
    }
}

impl Snapshot for Journal {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        Journal::xfer(self, xfer)
    }
}

/// A load's run back to the saved frame: the journal's commands appended
/// frame by frame.
#[derive(Debug, Clone)]
pub struct Resume {
    journal: Journal,
    next: usize,
}

impl Resume {
    pub fn new(journal: Journal) -> Self {
        Self { journal, next: 0 }
    }

    /// The frame the game goes on from.
    pub fn frame(&self) -> u32 {
        self.journal.frame
    }

    /// The client's description of the game's start.
    pub fn start(&self) -> &[u8] {
        &self.journal.start
    }

    /// The answers the client gave, for a [`JournalView`] to give again.
    pub fn answers(&self) -> &[(u32, bool)] {
        &self.journal.answers
    }

    /// Whether `frame` is still one the journal runs.
    pub fn replaying(&self, frame: u32) -> bool {
        frame < self.journal.frame
    }

    /// Appends the journal's commands for `frame`.
    pub fn append(&mut self, frame: u32, commands: &mut CommandList) -> io::Result<()> {
        while let Some((at, message)) = self.journal.commands.get(self.next) {
            if *at > frame {
                break;
            }
            if *at < frame {
                return Err(invalid(format!(
                    "the journal's command of frame {at} was not run by frame {frame}"
                )));
            }
            commands.append(message.clone());
            self.next += 1;
        }
        Ok(())
    }
}

/// The journal's state shared by the client's loop and its
/// [`JournalView`]: the journal being kept, the frame running and the
/// answers a load gives again.
#[derive(Debug, Default)]
pub struct JournalState {
    pub journal: RefCell<Journal>,
    pub frame: Cell<u32>,
    replay: RefCell<VecDeque<(u32, bool)>>,
    /// The first frame whose replayed answers did not line up.
    pub diverged: Cell<Option<u32>>,
}

impl JournalState {
    /// A new game's journal.
    pub fn new(start: Vec<u8>) -> Rc<Self> {
        Rc::new(Self {
            journal: RefCell::new(Journal {
                start,
                ..Journal::default()
            }),
            ..Self::default()
        })
    }

    /// A loaded game's: its journal kept on, its answers given again.
    pub fn resumed(resume: &Resume) -> Rc<Self> {
        let state = Self::new(resume.start().to_vec());
        state
            .replay
            .borrow_mut()
            .extend(resume.answers().iter().copied());
        state
    }

    fn answer(&self, live: impl FnOnce() -> bool) -> bool {
        let frame = self.frame.get();
        let replayed = self.replay.borrow_mut().pop_front();
        let answer = match replayed {
            Some((at, answer)) => {
                if at != frame && self.diverged.get().is_none() {
                    self.diverged.set(Some(frame));
                }
                answer
            }
            None => live(),
        };
        self.journal.borrow_mut().answers.push((frame, answer));
        answer
    }

    /// A copy of the journal as of the frame about to run.
    pub fn snapshot(&self) -> Journal {
        let mut journal = self.journal.borrow().clone();
        journal.frame = self.frame.get();
        journal
    }
}

/// The client's [`ScriptView`] with its answers journaled: each answer is
/// kept, and while a load replays, the journal's answer is given instead of
/// the client's.
pub struct JournalView {
    pub inner: ViewHook,
    pub state: Rc<JournalState>,
}

impl ScriptView for JournalView {
    fn action(&mut self, action: &ScriptAction, list: &ObjectList, ctx: &NewObjectContext<'_>) {
        self.inner.0.borrow_mut().action(action, list, ctx);
    }

    fn is_time_frozen(&self) -> bool {
        self.state.answer(|| self.inner.0.borrow().is_time_frozen())
    }

    fn is_camera_movement_finished(&self) -> bool {
        self.state
            .answer(|| self.inner.0.borrow().is_camera_movement_finished())
    }

    fn has_music_track_completed(&self, track: &[u8], times: i32) -> bool {
        self.state.answer(|| {
            self.inner
                .0
                .borrow()
                .has_music_track_completed(track, times)
        })
    }
}

/// A block written as bytes already transferred.
struct Payload(Vec<u8>);

impl Snapshot for Payload {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        xfer.xfer_user(&mut self.0)
    }
}

/// A snapshot's bytes as `XferSave` writes them.
pub fn save_bytes(snapshot: &mut dyn Snapshot) -> io::Result<Vec<u8>> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    snapshot.xfer(&mut xfer)?;
    Ok(xfer.into_inner().into_inner())
}

fn load_from(bytes: &[u8], snapshot: &mut dyn Snapshot) -> io::Result<()> {
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    snapshot.xfer(&mut xfer)?;
    let read = xfer.position()?;
    if read != bytes.len() as u64 {
        return Err(invalid(format!(
            "a block's {} bytes were read as {read}",
            bytes.len()
        )));
    }
    Ok(())
}

/// `View::xfer` version 1 (`View.cpp`): the camera's angle and the point
/// it looks at.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TacticalView {
    pub angle: f32,
    pub position: [f32; 3],
}

impl Snapshot for TacticalView {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current: XferVersion = 1;
        let mut version = current;
        xfer.xfer_version(&mut version, current)?;
        xfer.xfer_real(&mut self.angle)?;
        self.position.iter_mut().try_for_each(|c| xfer.xfer_real(c))
    }
}

/// A save's contents.
#[derive(Debug, Clone, Default)]
pub struct SaveGame {
    pub info: SaveGameInfo,
    pub campaign: CampaignBlock,
    pub map: GameStateMap,
    /// The logic's blocks, in the order they load.
    pub logic: Vec<(Vec<u8>, Vec<u8>)>,
    pub view: Option<TacticalView>,
    /// The client's description of the game's start.
    pub start: Vec<u8>,
    /// An older save's journal, which a load runs instead of loading the
    /// logic's blocks.
    pub journal: Option<Journal>,
}

impl SaveGame {
    /// The file: `GameState::xferSaveData`'s blocks in retail's
    /// registration order, the start last.
    pub fn write(&self) -> io::Result<Vec<u8>> {
        let mut state = GameState::with_game_state_block(self.map.map_directories.clone());
        state.save_game_info = self.info.clone();
        let mut campaign = self.campaign.clone();
        state.add_snapshot_block(
            CAMPAIGN_BLOCK_STRING,
            Box::new(Payload(save_bytes(&mut campaign)?)),
        );
        let mut map = self.map.clone();
        state.add_snapshot_block(
            GAME_STATE_MAP_BLOCK_STRING,
            Box::new(Payload(save_bytes(&mut map)?)),
        );
        let mut view = self.view;
        for (name, payload) in &self.logic {
            state.add_snapshot_block(name, Box::new(Payload(payload.clone())));
            if name == SIDES_LIST_BLOCK_STRING {
                if let Some(mut v) = view.take() {
                    state.add_snapshot_block(
                        TACTICAL_VIEW_BLOCK_STRING,
                        Box::new(Payload(save_bytes(&mut v)?)),
                    );
                }
            }
        }
        if let Some(mut journal) = self.journal.clone() {
            state.add_snapshot_block(JOURNAL_BLOCK, Box::new(Payload(save_bytes(&mut journal)?)));
        }
        state.add_snapshot_block(START_BLOCK, Box::new(Payload(self.start.clone())));
        state.write_save_data()
    }

    /// A file's blocks, each by its own `xfer`; every other block is the
    /// logic's, kept in order for its load to read or skip.
    pub fn read(bytes: &[u8], directories: MapDirectories) -> io::Result<Self> {
        let mut save = Self {
            map: GameStateMap::new(directories.clone(), 0),
            ..Self::default()
        };
        let mut start = None;
        for (name, payload) in blocks(bytes)? {
            if name == GAME_STATE_BLOCK_STRING {
                let mut state = GameState::new(directories.clone());
                load_from(&payload, &mut state)?;
                save.info = state.save_game_info;
            } else if name == CAMPAIGN_BLOCK_STRING {
                load_from(&payload, &mut save.campaign)?;
            } else if name == GAME_STATE_MAP_BLOCK_STRING {
                load_from(&payload, &mut save.map)?;
            } else if name == TACTICAL_VIEW_BLOCK_STRING {
                let mut view = TacticalView::default();
                load_from(&payload, &mut view)?;
                save.view = Some(view);
            } else if name == JOURNAL_BLOCK {
                let mut j = Journal::default();
                load_from(&payload, &mut j)?;
                start.get_or_insert_with(|| j.start.clone());
                save.journal = Some(j);
            } else if name == START_BLOCK {
                start = Some(payload);
            } else {
                save.logic.push((name, payload));
            }
        }
        save.start = start.ok_or_else(|| {
            invalid("the save has no game start: starting a retail save's game is not ported yet")
        })?;
        Ok(save)
    }

    /// `GameState::getSaveGameInfoFromFile`: only `CHUNK_GameState`, as the
    /// save/load menu lists the files.
    pub fn read_info(bytes: &[u8]) -> io::Result<SaveGameInfo> {
        let mut state = GameState::with_game_state_block(MapDirectories::default());
        state.read_save_data(bytes)?;
        Ok(state.save_game_info)
    }

    /// An older save's check after its journal has run to the saved frame:
    /// its partition manager, saved again from the state reached, is the
    /// file's.
    pub fn verify(&self, list: &ObjectList) -> io::Result<()> {
        let Some((_, saved)) = self
            .logic
            .iter()
            .find(|(name, _)| name == PARTITION_BLOCK_STRING)
        else {
            return Ok(());
        };
        let mut partition = list.partition.clone();
        if save_bytes(&mut partition)? != *saved {
            return Err(invalid(
                "the resumed game's partition manager is not the saved one",
            ));
        }
        Ok(())
    }
}

/// The logic's blocks of a game between frames, `campaign` written inside
/// `CHUNK_GameLogic` as retail's `GameLogic::xfer` does.
pub fn logic_blocks(
    frame: &mut LiveFrame<'_, '_>,
    campaign: &CampaignBlock,
) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let (blocks, missing) = snapshot::save_blocks(&mut LogicState {
        list: frame.list,
        ctx: frame.ctx,
        triggers: frame.triggers,
        waypoints: frame.waypoints,
        campaign: &mut campaign.clone(),
        rank_points_to_add: 0,
    })?;
    if !missing.is_empty() {
        eprintln!(
            "save: {} module classes saved without their state",
            missing.len()
        );
    }
    Ok(blocks)
}

/// `GameState::loadGame`'s logic: the save's logic blocks loaded into a
/// game of its map and seats, whatever frame that game is at; it then runs
/// the saved frame next.
pub fn load_logic(frame: &mut LiveFrame<'_, '_>, save: &SaveGame) -> io::Result<LoadReport> {
    let mut campaign = CampaignBlock::default();
    let bytes = snapshot::frame_blocks(&save.logic)?;
    oxide_hour_logic::kaiju::prepare_snapshot(frame.kaiju, frame.ctx, &bytes)?;
    let report = snapshot::load(
        &mut LogicState {
            list: frame.list,
            ctx: frame.ctx,
            triggers: frame.triggers,
            waypoints: frame.waypoints,
            campaign: &mut campaign,
            rank_points_to_add: 0,
        },
        &bytes,
    )?;
    if !report.missing.is_empty() {
        eprintln!(
            "load: {} module classes loaded without their state",
            report.missing.len()
        );
    }
    Ok(report)
}

/// The file's blocks by name, in order, up to `SG_EOF`.
pub fn blocks(bytes: &[u8]) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    let mut out = Vec::new();
    loop {
        let mut token = Vec::new();
        xfer.xfer_ascii_string(&mut token)?;
        if token.eq_ignore_ascii_case(SAVE_FILE_EOF) {
            return Ok(out);
        }
        let size = xfer.begin_block()?;
        let size = usize::try_from(size).map_err(|_| invalid("a negative block size"))?;
        let mut payload = vec![0; size];
        xfer.xfer_user(&mut payload)?;
        xfer.end_block()?;
        out.push((token, payload));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_formats::save_game::SaveDate;

    fn sample() -> SaveGame {
        SaveGame {
            info: SaveGameInfo {
                map_label: b"MD_USA01".to_vec(),
                date: SaveDate {
                    year: 2026,
                    month: 11,
                    day: 14,
                    ..SaveDate::default()
                },
                campaign_side: b"USA".to_vec(),
                mission_number: 0,
                description: "Before the bridge".encode_utf16().collect(),
                ..SaveGameInfo::default()
            },
            campaign: CampaignBlock {
                campaign: b"USA".to_vec(),
                mission: b"Mission01".to_vec(),
                rank_points: 3,
                difficulty: 1,
                challenge: None,
                player_template: -1,
            },
            map: GameStateMap {
                embedded_map: vec![1, 2, 3, 4, 5],
                high_object_id: 412,
                ..GameStateMap::default()
            },
            logic: vec![
                (b"CHUNK_IronDunesSlab".to_vec(), vec![1]),
                (b"CHUNK_TeamFactory".to_vec(), vec![2, 3]),
                (SIDES_LIST_BLOCK_STRING.to_vec(), vec![4]),
                (PARTITION_BLOCK_STRING.to_vec(), vec![9, 8, 7]),
                (b"CHUNK_IronDunesWorld".to_vec(), vec![]),
            ],
            view: Some(TacticalView {
                angle: 0.5,
                position: [10.0, 20.0, 3.0],
            }),
            start: b"campaign USA:0".to_vec(),
            journal: None,
        }
    }

    fn journal() -> Journal {
        let mut message = GameMessage::new(1068, 2);
        message.arguments = vec![
            MessageArgument::Location([1.0, 2.5, -3.0]),
            MessageArgument::ObjectId(7),
            MessageArgument::Boolean(true),
            MessageArgument::PixelRegion([1, 2, 3, 4]),
            MessageArgument::WideChar(65),
        ];
        Journal {
            start: b"campaign USA:0".to_vec(),
            frame: 300,
            commands: vec![(12, message), (13, GameMessage::new(1074, 2))],
            answers: vec![(0, false), (0, true), (299, true)],
        }
    }

    #[test]
    fn a_save_reads_back_block_for_block() {
        let save = sample();
        let bytes = save.write().unwrap();
        assert!(bytes.ends_with(b"\x06SG_EOF"));
        let names: Vec<_> = blocks(&bytes)
            .unwrap()
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            names,
            [
                GAME_STATE_BLOCK_STRING,
                CAMPAIGN_BLOCK_STRING,
                GAME_STATE_MAP_BLOCK_STRING,
                b"CHUNK_IronDunesSlab",
                b"CHUNK_TeamFactory",
                SIDES_LIST_BLOCK_STRING,
                TACTICAL_VIEW_BLOCK_STRING,
                PARTITION_BLOCK_STRING,
                b"CHUNK_IronDunesWorld",
                START_BLOCK,
            ]
        );
        let back = SaveGame::read(&bytes, MapDirectories::default()).unwrap();
        assert_eq!(back.info, save.info);
        assert_eq!(back.campaign, save.campaign);
        assert_eq!(back.map.embedded_map, save.map.embedded_map);
        assert_eq!(back.map.high_object_id, 412);
        assert_eq!(back.logic, save.logic);
        assert_eq!(back.view, save.view);
        assert_eq!(back.start, save.start);
        assert_eq!(back.journal, None);
        assert_eq!(SaveGame::read_info(&bytes).unwrap(), save.info);
    }

    /// An older port save: retail's blocks, the partition manager's and the
    /// journal, which holds the start.
    #[test]
    fn an_older_journal_save_still_reads() {
        let save = sample();
        let mut state = GameState::with_game_state_block(MapDirectories::default());
        state.save_game_info = save.info.clone();
        state.add_snapshot_block(
            CAMPAIGN_BLOCK_STRING,
            Box::new(Payload(save_bytes(&mut save.campaign.clone()).unwrap())),
        );
        state.add_snapshot_block(
            GAME_STATE_MAP_BLOCK_STRING,
            Box::new(Payload(save_bytes(&mut save.map.clone()).unwrap())),
        );
        state.add_snapshot_block(PARTITION_BLOCK_STRING, Box::new(Payload(vec![9, 8, 7])));
        state.add_snapshot_block(
            JOURNAL_BLOCK,
            Box::new(Payload(save_bytes(&mut journal()).unwrap())),
        );
        let bytes = state.write_save_data().unwrap();
        let back = SaveGame::read(&bytes, MapDirectories::default()).unwrap();
        assert_eq!(back.journal, Some(journal()));
        assert_eq!(back.start, journal().start);
        assert_eq!(
            back.logic,
            [(PARTITION_BLOCK_STRING.to_vec(), vec![9, 8, 7])]
        );
    }

    #[test]
    fn a_save_without_a_start_is_refused() {
        let mut state = GameState::with_game_state_block(MapDirectories::default());
        let bytes = state.write_save_data().unwrap();
        assert!(SaveGame::read(&bytes, MapDirectories::default()).is_err());
        assert!(SaveGame::read_info(&bytes).is_ok());
    }

    #[test]
    fn the_resume_appends_each_frames_commands() {
        let mut resume = Resume::new(journal());
        let mut commands = CommandList::default();
        resume.append(11, &mut commands).unwrap();
        assert!(commands.is_empty());
        resume.append(12, &mut commands).unwrap();
        assert_eq!(commands.len(), 1);
        assert!(resume.replaying(299));
        assert!(!resume.replaying(300));
    }

    #[test]
    fn replayed_answers_are_given_and_kept() {
        let resume = Resume::new(journal());
        let state = JournalState::resumed(&resume);
        state.frame.set(0);
        assert!(!state.answer(|| true));
        assert!(state.answer(|| false));
        state.frame.set(299);
        assert!(state.answer(|| false));
        assert_eq!(state.diverged.get(), None);
        // Past the replay, the client answers.
        assert!(!state.answer(|| false));
        assert_eq!(state.snapshot().answers.len(), 4);
    }
}
