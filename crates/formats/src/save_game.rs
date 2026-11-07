// Based on EA's GameState.cpp, GameStateMap.cpp, GameInfo.cpp and Money.cpp;
// see reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/System/
// SaveGame/ and reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/
// GameNetwork/GameInfo.cpp and Source/Common/RTS/Money.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The save-game container and the pre-logic identity blocks.
//!
//! A save file is a sequence of named blocks followed by the ASCII token
//! `SG_EOF` (`GameState.cpp:72`, `GameState.cpp:1337-1482`). Each block is an
//! ASCII string name, a four-byte little-endian payload size and the payload;
//! the size does not include its own four bytes. Unknown blocks are skipped by
//! that size. The save-load registry in the original starts with
//! `CHUNK_GameState` and `CHUNK_Campaign` (`GameState.cpp:313-329`); this port
//! leaves registration to the caller so the same record can also be used to
//! exercise the framing in isolation.
//!
//! The `GameState` block is version 2 (`GameState.cpp:1557-1666`): the save
//! file type, the mission map name, eight `SYSTEMTIME` words, the Unicode
//! description and the ASCII map label, campaign side and mission number. The
//! original also fills the map label and campaign fields from the live world
//! and reads the host clock immediately before writing the date
//! (`GameState.cpp:1586-1664`); this record only transfers the values, so a
//! caller must supply them, including [`SaveGameInfo::date`], before saving.
//!
//! `GameStateMap` is version 2 (`GameStateMap.cpp:248-452`): two portable map
//! names, the game mode, a nested block holding the raw `.map` bytes, the two
//! ID counters and, in skirmish mode only, the `SkirmishGameInfo` snapshot.
//! `SkirmishGameInfo` is version 4 (`GameInfo.cpp:1512-1612`) and stores eight
//! fixed slots plus the map/seed/restriction values and `Money`
//! (`Money.cpp:115-130`, version 1 followed by an `UnsignedInt`). The original
//! applies slot state, extraction, map loading and slot setup while
//! transferring; this module stores the bytes and leaves those effects to the
//! game-state layer.
//!
//! Portable map paths are Windows-style backslash strings, and the whole
//! result is lowercased, including the `Save\`, `Maps\` and `UserData\Maps\`
//! prefixes (`GameState.cpp:867-934`). The save directory is supplied with its
//! trailing backslash; the two map directories are supplied without one. An
//! empty directory disables that mapping and leaves the input lowercased
//! unchanged, which lets a path-only record round-trip without inventing a
//! host directory.
//!
//! Malformed input is reported instead of being trusted: a negative embedded
//! map size is `InvalidData`, and a truncated token, block size or payload
//! reaches `UnexpectedEof` through the underlying `XferLoad`.
use iron_dunes_core::xfer::{
    AsciiString, DrawableID, Int, ObjectID, Snapshot, UnicodeString, Xfer, XferLoad, XferMode,
    XferSave, XferVersion,
};
use std::io::{self, Cursor};

pub use crate::replay::MAX_SLOTS;

/// `MAX_PLAYER` (`NetworkDefs.h:47-54`): the highest zero-based player number.
pub const MAX_PLAYER: usize = MAX_SLOTS - 1;

/// `SAVE_FILE_EOF` (`GameState.cpp:72`).
pub const SAVE_FILE_EOF: &[u8] = b"SG_EOF";
/// `GAME_STATE_BLOCK_STRING` (`GameState.cpp:78`).
pub const GAME_STATE_BLOCK_STRING: &[u8] = b"CHUNK_GameState";
/// `CAMPAIGN_BLOCK_STRING` (`GameState.cpp:79`).
pub const CAMPAIGN_BLOCK_STRING: &[u8] = b"CHUNK_Campaign";
/// The name registered for [`GameStateMap`] (`GameState.cpp:315`).
pub const GAME_STATE_MAP_BLOCK_STRING: &[u8] = b"CHUNK_GameStateMap";

/// `PORTABLE_SAVE` (`GameState.cpp:867`).
const PORTABLE_SAVE: &[u8] = b"Save\\";
/// `PORTABLE_MAPS` (`GameState.cpp:868`).
const PORTABLE_MAPS: &[u8] = b"Maps\\";
/// `PORTABLE_USER_MAPS` (`GameState.cpp:869`).
const PORTABLE_USER_MAPS: &[u8] = b"UserData\\Maps\\";

/// `SaveFileType` (`GameState.h:85-91`). The original writes the enum through
/// `xferUser` with `sizeof(SaveFileType)`, i.e. a four-byte `Int`.
pub type SaveFileType = Int;
/// `SAVE_FILE_TYPE_NORMAL`.
pub const SAVE_FILE_TYPE_NORMAL: SaveFileType = 0;
/// `SAVE_FILE_TYPE_MISSION`.
pub const SAVE_FILE_TYPE_MISSION: SaveFileType = 1;
/// `SAVE_FILE_TYPE_NUM_TYPES`.
pub const SAVE_FILE_TYPE_NUM_TYPES: SaveFileType = 2;

/// `GAME_SINGLE_PLAYER` (`GameLogic.h:75-84`).
pub const GAME_SINGLE_PLAYER: Int = 0;
/// `GAME_LAN`.
pub const GAME_LAN: Int = 1;
/// `GAME_SKIRMISH`. The only mode that has a `SkirmishGameInfo` block.
pub const GAME_SKIRMISH: Int = 2;
/// `GAME_REPLAY`.
pub const GAME_REPLAY: Int = 3;
/// `GAME_SHELL`.
pub const GAME_SHELL: Int = 4;
/// `GAME_INTERNET`.
pub const GAME_INTERNET: Int = 5;
/// `GAME_NONE`.
pub const GAME_NONE: Int = 6;

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn starts_with_no_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

/// `GameState::getMapLeafName` (`GameState.cpp:790-809`): the bytes after the
/// last backslash, or the whole input when there is none. A trailing
/// backslash yields an empty name, where the original only asserts in debug
/// builds.
fn map_leaf_name(path: &[u8]) -> AsciiString {
    match path.iter().rposition(|&byte| byte == b'\\') {
        Some(index) => path[index + 1..].to_vec(),
        None => path.to_vec(),
    }
}

/// `getMapLeafAndDirName` (`GameState.cpp:824-851`): the final directory and
/// file name after the second-to-last backslash. With fewer than two
/// backslashes the original returns the whole input (and crashes in a debug
/// build when there is none); this port returns it directly.
fn map_leaf_and_dir_name(path: &[u8]) -> AsciiString {
    let Some(last) = path.iter().rposition(|&byte| byte == b'\\') else {
        return path.to_vec();
    };
    let Some(previous) = path[..last].iter().rposition(|&byte| byte == b'\\') else {
        return path.to_vec();
    };
    path[previous + 1..].to_vec()
}

/// `SaveDate` (`GameState.h:66-81`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SaveDate {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub day_of_week: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

impl SaveDate {
    /// `SaveDate::isNewerThan` (`GameState.cpp:109-178`). `day_of_week` is
    /// not part of the comparison, exactly as in the original.
    pub fn is_newer_than(&self, other: &Self) -> bool {
        (
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            self.milliseconds,
        ) > (
            other.year,
            other.month,
            other.day,
            other.hour,
            other.minute,
            other.second,
            other.milliseconds,
        )
    }
}

/// `SaveGameInfo` (`GameState.h:95-113`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveGameInfo {
    /// Scratch-pad map extracted from a loaded save file.
    pub save_game_map_name: AsciiString,
    /// Pristine map in the map or user-map directory.
    pub pristine_map_name: AsciiString,
    /// Pretty name of the level set in the editor.
    pub map_label: AsciiString,
    /// Date of the save. The caller supplies it; `xfer` never reads a clock.
    pub date: SaveDate,
    /// Campaign side, or empty when no campaign is active.
    pub campaign_side: AsciiString,
    /// Mission number, or -1 (`INVALID_MISSION_NUMBER`) when there is none.
    pub mission_number: Int,
    /// User description.
    pub description: UnicodeString,
    /// Regular save or between-mission save.
    pub save_file_type: SaveFileType,
    /// Map name used when a mission save is loaded.
    pub mission_map_name: AsciiString,
}

/// The three directories used by the portable map-name conversion
/// (`GameState.cpp:867-934`). `save_directory` ends with a backslash; the map
/// directories do not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapDirectories {
    pub save_directory: AsciiString,
    pub map_directory: AsciiString,
    pub user_map_directory: AsciiString,
}

impl MapDirectories {
    /// `GameState::realMapPathToPortableMapPath` (`GameState.cpp:872-899`).
    pub fn real_map_path_to_portable_map_path(&self, path: &[u8]) -> AsciiString {
        let mut result = if !self.save_directory.is_empty()
            && starts_with_no_case(path, &self.save_directory)
        {
            let mut portable = PORTABLE_SAVE.to_vec();
            portable.extend_from_slice(&map_leaf_name(path));
            portable
        } else if !self.map_directory.is_empty() && starts_with_no_case(path, &self.map_directory) {
            let mut portable = PORTABLE_MAPS.to_vec();
            portable.extend_from_slice(&map_leaf_and_dir_name(path));
            portable
        } else if !self.user_map_directory.is_empty()
            && starts_with_no_case(path, &self.user_map_directory)
        {
            let mut portable = PORTABLE_USER_MAPS.to_vec();
            portable.extend_from_slice(&map_leaf_and_dir_name(path));
            portable
        } else {
            path.to_vec()
        };
        result.make_ascii_lowercase();
        result
    }

    /// `GameState::portableMapPathToRealMapPath` (`GameState.cpp:902-934`).
    /// The community tree additionally rejects a normalized path outside its
    /// base directory; that guard belongs with the file-system layer.
    pub fn portable_map_path_to_real_map_path(&self, path: &[u8]) -> AsciiString {
        let mut result =
            if !self.save_directory.is_empty() && starts_with_no_case(path, PORTABLE_SAVE) {
                let mut real = self.save_directory.clone();
                real.extend_from_slice(&map_leaf_name(path));
                real
            } else if !self.map_directory.is_empty() && starts_with_no_case(path, PORTABLE_MAPS) {
                let mut real = self.map_directory.clone();
                real.push(b'\\');
                real.extend_from_slice(&map_leaf_and_dir_name(path));
                real
            } else if !self.user_map_directory.is_empty()
                && starts_with_no_case(path, PORTABLE_USER_MAPS)
            {
                let mut real = self.user_map_directory.clone();
                real.push(b'\\');
                real.extend_from_slice(&map_leaf_and_dir_name(path));
                real
            } else {
                path.to_vec()
            };
        result.make_ascii_lowercase();
        result
    }
}

enum BlockSource {
    /// The `CHUNK_GameState` block is backed by the owning [`GameState`]
    /// record. The original registers `TheGameState` itself in the list
    /// (`GameState.cpp:313`); an owning Rust record cannot also own a boxed
    /// reference to itself, so the container dispatches this arm directly.
    GameState,
    Snapshot(Box<dyn Snapshot>),
}

struct SnapshotBlock {
    name: AsciiString,
    source: BlockSource,
}

/// `GameState`'s save-file container and identity record.
///
/// The registry is empty on construction. Call
/// [`GameState::add_game_state_block`] to add `CHUNK_GameState`, then add the
/// remaining blocks in the original registration order (`GameState.cpp:313-329`).
pub struct GameState {
    pub save_game_info: SaveGameInfo,
    pub map_directories: MapDirectories,
    snapshot_blocks: Vec<SnapshotBlock>,
}

impl GameState {
    /// An empty save container with the supplied path directories.
    pub fn new(map_directories: MapDirectories) -> Self {
        Self {
            save_game_info: SaveGameInfo::default(),
            map_directories,
            snapshot_blocks: Vec::new(),
        }
    }

    /// A container with the `CHUNK_GameState` block already registered.
    pub fn with_game_state_block(map_directories: MapDirectories) -> Self {
        let mut game_state = Self::new(map_directories);
        game_state.add_game_state_block();
        game_state
    }

    /// Register `CHUNK_GameState`, backed by this record's [`Self::xfer`].
    /// Registering it twice is a no-op.
    pub fn add_game_state_block(&mut self) {
        if self
            .snapshot_blocks
            .iter()
            .any(|block| block.name == GAME_STATE_BLOCK_STRING)
        {
            return;
        }
        self.snapshot_blocks.push(SnapshotBlock {
            name: GAME_STATE_BLOCK_STRING.to_vec(),
            source: BlockSource::GameState,
        });
    }

    /// Register a snapshot under `name`. Names are matched case-sensitively
    /// on load, as `AsciiString::operator==` does (`AsciiString.h:586-589`);
    /// only the `SG_EOF` token is compared without case
    /// (`GameState.cpp:1424`).
    pub fn add_snapshot_block(&mut self, name: impl AsRef<[u8]>, snapshot: Box<dyn Snapshot>) {
        self.snapshot_blocks.push(SnapshotBlock {
            name: name.as_ref().to_vec(),
            source: BlockSource::Snapshot(snapshot),
        });
    }

    /// Remove every registered block.
    pub fn clear_snapshot_blocks(&mut self) {
        self.snapshot_blocks.clear();
    }

    /// `GameState::getMapLeafName` (`GameState.cpp:790-809`).
    pub fn get_map_leaf_name(path: &[u8]) -> AsciiString {
        map_leaf_name(path)
    }

    /// `getMapLeafAndDirName` (`GameState.cpp:824-851`).
    pub fn get_map_leaf_and_dir_name(path: &[u8]) -> AsciiString {
        map_leaf_and_dir_name(path)
    }

    /// `GameState::realMapPathToPortableMapPath` (`GameState.cpp:872-899`).
    pub fn real_map_path_to_portable_map_path(&self, path: &[u8]) -> AsciiString {
        self.map_directories
            .real_map_path_to_portable_map_path(path)
    }

    /// `GameState::portableMapPathToRealMapPath` (`GameState.cpp:902-934`).
    pub fn portable_map_path_to_real_map_path(&self, path: &[u8]) -> AsciiString {
        self.map_directories
            .portable_map_path_to_real_map_path(path)
    }

    /// `GameState::xfer` version 2 (`GameState.cpp:1563-1666`).
    ///
    /// The retail implementation overwrites the date from `GetLocalTime` and
    /// derives the map label/campaign fields from live globals before calling
    /// `xferUnsignedShort`/`xferAsciiString`; those fill-ins belong to the
    /// game-state layer. This record transfers the caller's values only.
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current_version: XferVersion = 2;
        let mut version = current_version;
        xfer.xfer_version(&mut version, current_version)?;

        if version >= 2 {
            xfer.xfer_int(&mut self.save_game_info.save_file_type)?;
            xfer.xfer_ascii_string(&mut self.save_game_info.mission_map_name)?;
        }

        xfer.xfer_u16(&mut self.save_game_info.date.year)?;
        xfer.xfer_u16(&mut self.save_game_info.date.month)?;
        xfer.xfer_u16(&mut self.save_game_info.date.day)?;
        xfer.xfer_u16(&mut self.save_game_info.date.day_of_week)?;
        xfer.xfer_u16(&mut self.save_game_info.date.hour)?;
        xfer.xfer_u16(&mut self.save_game_info.date.minute)?;
        xfer.xfer_u16(&mut self.save_game_info.date.second)?;
        xfer.xfer_u16(&mut self.save_game_info.date.milliseconds)?;

        xfer.xfer_unicode_string(&mut self.save_game_info.description)?;
        xfer.xfer_ascii_string(&mut self.save_game_info.map_label)?;
        xfer.xfer_ascii_string(&mut self.save_game_info.campaign_side)?;
        xfer.xfer_int(&mut self.save_game_info.mission_number)
    }

    fn xfer_block(&mut self, index: usize, xfer: &mut dyn Xfer) -> io::Result<()> {
        if matches!(&self.snapshot_blocks[index].source, BlockSource::GameState) {
            self.xfer(xfer)
        } else if let BlockSource::Snapshot(snapshot) = &mut self.snapshot_blocks[index].source {
            xfer.xfer_snapshot(snapshot.as_mut())
        } else {
            Ok(())
        }
    }

    /// `GameState::xferSaveData` (`GameState.cpp:1337-1482`).
    ///
    /// On save each registered block is written as its ASCII name, a block
    /// size and the snapshot payload, then `SG_EOF` is written. A mission save
    /// keeps only `CHUNK_GameState` and `CHUNK_Campaign`
    /// (`GameState.cpp:1364-1371`). On load an unknown token is skipped by its
    /// four-byte size and a known token is dispatched to its snapshot; the
    /// `SG_EOF` comparison ignores case, while block lookup is exact.
    pub fn xfer_save_data(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        if xfer.mode() == XferMode::Save {
            let mission_save = self.save_game_info.save_file_type == SAVE_FILE_TYPE_MISSION;
            for index in 0..self.snapshot_blocks.len() {
                let name = self.snapshot_blocks[index].name.clone();
                if mission_save
                    && !name.eq_ignore_ascii_case(GAME_STATE_BLOCK_STRING)
                    && !name.eq_ignore_ascii_case(CAMPAIGN_BLOCK_STRING)
                {
                    continue;
                }

                let mut token = name;
                xfer.xfer_ascii_string(&mut token)?;
                xfer.begin_block()?;
                self.xfer_block(index, xfer)?;
                xfer.end_block()?;
            }

            let mut eof = SAVE_FILE_EOF.to_vec();
            xfer.xfer_ascii_string(&mut eof)
        } else {
            loop {
                let mut token = AsciiString::new();
                xfer.xfer_ascii_string(&mut token)?;
                if token.eq_ignore_ascii_case(SAVE_FILE_EOF) {
                    return Ok(());
                }

                let Some(index) = self
                    .snapshot_blocks
                    .iter()
                    .position(|block| block.name == token)
                else {
                    let data_size = xfer.begin_block()?;
                    xfer.skip(data_size)?;
                    continue;
                };

                xfer.begin_block()?;
                self.xfer_block(index, xfer)?;
                xfer.end_block()?;
            }
        }
    }

    /// Read a complete save file into this container.
    pub fn read_save_data(&mut self, data: &[u8]) -> io::Result<()> {
        read_save_game(data, self)
    }

    /// Write this container to a complete save file.
    pub fn write_save_data(&mut self) -> io::Result<Vec<u8>> {
        write_save_game(self)
    }
}

impl Snapshot for GameState {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        GameState::xfer(self, xfer)
    }
}

/// `GameStateMap::xfer` version 2 (`GameStateMap.cpp:248-452`).
///
/// This is the serialized record only. The original also sets the loading
/// flag, rewrites the global map name, rejects a save-game map name outside
/// the save directory (`GameStateMap.cpp:334-339`), extracts the embedded map
/// to the save directory, restores the object/drawable ID counters and calls
/// `startNewGame(TRUE)`. On save it derives both names from the live world and
/// chooses the pristine or in-use map file. Those effects belong to the
/// game-state and file-system layers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameStateMap {
    /// Real path of the scratch-pad map in the save directory.
    pub save_game_map_name: AsciiString,
    /// Real path of the pristine map in a map directory.
    pub pristine_map_name: AsciiString,
    /// `GameLogic` game mode (`GameLogic.h:75-84`).
    pub game_mode: Int,
    /// Raw bytes of the embedded `.map` file.
    pub embedded_map: Vec<u8>,
    /// `TheGameLogic->getObjectIDCounter`.
    pub high_object_id: ObjectID,
    /// `TheGameClient->getDrawableIDCounter`.
    pub high_drawable_id: DrawableID,
    /// Present only in skirmish mode.
    pub skirmish_game_info: Option<SkirmishGameInfo>,
    /// Directories used for the portable name conversion; not serialized.
    pub map_directories: MapDirectories,
    /// `TheGlobalData->m_defaultStartingCash`, used by old skirmish saves;
    /// not serialized.
    pub default_starting_cash: u32,
}

impl GameStateMap {
    pub fn new(map_directories: MapDirectories, default_starting_cash: u32) -> Self {
        Self {
            map_directories,
            default_starting_cash,
            ..Self::default()
        }
    }

    /// `GameStateMap::xfer` (`GameStateMap.cpp:248-452`) and the community
    /// `version >= 2` correction (`GameStateMap.cpp:341,372`).
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current_version: XferVersion = 2;
        let mut version = current_version;
        xfer.xfer_version(&mut version, current_version)?;

        xfer_map_name(xfer, &mut self.save_game_map_name, &self.map_directories)?;
        xfer_map_name(xfer, &mut self.pristine_map_name, &self.map_directories)?;
        if version >= 2 {
            xfer.xfer_int(&mut self.game_mode)?;
        }

        if xfer.mode() == XferMode::Save {
            xfer.begin_block()?;
            xfer.xfer_user(&mut self.embedded_map)?;
            xfer.end_block()?;
        } else {
            let data_size = xfer.begin_block()?;
            let data_size = usize::try_from(data_size)
                .map_err(|_| invalid_data("embedded map block size must not be negative"))?;
            let mut map = vec![0u8; data_size];
            xfer.xfer_user(&mut map)?;
            xfer.end_block()?;
            self.embedded_map = map;
        }

        xfer.xfer_object_id(&mut self.high_object_id)?;
        xfer.xfer_drawable_id(&mut self.high_drawable_id)?;

        if self.game_mode == GAME_SKIRMISH {
            if self.skirmish_game_info.is_none() {
                self.skirmish_game_info = Some(SkirmishGameInfo::new(
                    self.map_directories.clone(),
                    self.default_starting_cash,
                ));
            }
            if let Some(skirmish) = self.skirmish_game_info.as_mut() {
                skirmish.map_directories = self.map_directories.clone();
                skirmish.default_starting_cash = self.default_starting_cash;
                xfer.xfer_snapshot(skirmish)?;
            }
        } else {
            self.skirmish_game_info = None;
        }

        Ok(())
    }
}

impl Snapshot for GameStateMap {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        GameStateMap::xfer(self, xfer)
    }
}

/// `Money` (`Money.h:60-103`). Version 1 is one byte then an `UnsignedInt`
/// (`Money.cpp:115-126`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Money {
    pub amount: u32,
}

impl Money {
    pub const fn new(amount: u32) -> Self {
        Self { amount }
    }

    /// `Money::xfer` (`Money.cpp:115-126`).
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current_version: XferVersion = 1;
        let mut version = current_version;
        xfer.xfer_version(&mut version, current_version)?;
        xfer.xfer_u32(&mut self.amount)
    }
}

impl Snapshot for Money {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        Money::xfer(self, xfer)
    }
}

/// One `GameSlot` serialized by `SkirmishGameInfo::xfer`
/// (`GameInfo.cpp:1530-1583`). The original applies these fields to its live
/// slot after reading; that application is not part of this record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkirmishSlot {
    /// `SlotState`, a 32-bit enum.
    pub state: Int,
    /// Unicode player name, only serialized from version 2.
    pub name: UnicodeString,
    pub accepted: bool,
    pub muted: bool,
    pub color: Int,
    pub start_pos: Int,
    pub player_template: Int,
    pub team_number: Int,
    pub original_color: Int,
    pub original_start_pos: Int,
    pub original_player_template: Int,
}

impl SkirmishSlot {
    fn xfer_versioned(&mut self, xfer: &mut dyn Xfer, version: XferVersion) -> io::Result<()> {
        xfer.xfer_int(&mut self.state)?;
        if version >= 2 {
            xfer.xfer_unicode_string(&mut self.name)?;
        }
        xfer.xfer_bool(&mut self.accepted)?;
        xfer.xfer_bool(&mut self.muted)?;
        xfer.xfer_int(&mut self.color)?;
        xfer.xfer_int(&mut self.start_pos)?;
        xfer.xfer_int(&mut self.player_template)?;
        xfer.xfer_int(&mut self.team_number)?;
        xfer.xfer_int(&mut self.original_color)?;
        xfer.xfer_int(&mut self.original_start_pos)?;
        xfer.xfer_int(&mut self.original_player_template)
    }
}

/// `SkirmishGameInfo::xfer` version 4 (`GameInfo.cpp:1512-1612`).
///
/// The slot count is always written as [`MAX_SLOTS`] and eight slots are
/// always read, even if an older or malformed file says otherwise; the
/// original only asserts that equality in a debug build. Loading applies slot
/// state, acceptance, mute, templates, colors and start positions in the
/// original (`GameInfo.cpp:1569-1582`); storing the fields here is not the
/// same as applying them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkirmishGameInfo {
    pub preorder_mask: Int,
    pub crc_interval: Int,
    pub in_game: bool,
    pub in_progress: bool,
    pub surrendered: bool,
    pub game_id: Int,
    pub slots: [SkirmishSlot; MAX_SLOTS],
    pub local_ip: u32,
    /// Real map path; the file stores it in portable form through
    /// `xferMapName` (`Xfer.cpp:175-187`).
    pub map_name: AsciiString,
    pub map_crc: u32,
    pub map_size: u32,
    pub map_mask: Int,
    /// Initial game seed (`GameInfo.cpp:1591`).
    pub seed: Int,
    pub superweapon_restriction: u16,
    pub starting_cash: Money,
    /// Directories used for the portable map name; not serialized.
    pub map_directories: MapDirectories,
    /// `TheGlobalData->m_defaultStartingCash`, used before version 3;
    /// not serialized.
    pub default_starting_cash: u32,
}

impl Default for SkirmishGameInfo {
    fn default() -> Self {
        Self {
            preorder_mask: 0,
            crc_interval: 0,
            in_game: false,
            in_progress: false,
            surrendered: false,
            game_id: 0,
            slots: std::array::from_fn(|_| SkirmishSlot::default()),
            local_ip: 0,
            map_name: AsciiString::new(),
            map_crc: 0,
            map_size: 0,
            map_mask: 0,
            seed: 0,
            superweapon_restriction: 0,
            starting_cash: Money::default(),
            map_directories: MapDirectories::default(),
            default_starting_cash: 0,
        }
    }
}

impl SkirmishGameInfo {
    /// A default record with the supplied map conversion and starting-cash
    /// default, matching `GameInfo::reset` (`GameInfo.cpp:319-326`).
    pub fn new(map_directories: MapDirectories, default_starting_cash: u32) -> Self {
        Self {
            map_directories,
            default_starting_cash,
            starting_cash: Money::new(default_starting_cash),
            ..Self::default()
        }
    }

    /// `SkirmishGameInfo::xfer` (`GameInfo.cpp:1512-1612`).
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let current_version: XferVersion = 4;
        let mut version = current_version;
        xfer.xfer_version(&mut version, current_version)?;

        xfer.xfer_int(&mut self.preorder_mask)?;
        xfer.xfer_int(&mut self.crc_interval)?;
        xfer.xfer_bool(&mut self.in_game)?;
        xfer.xfer_bool(&mut self.in_progress)?;
        xfer.xfer_bool(&mut self.surrendered)?;
        xfer.xfer_int(&mut self.game_id)?;

        let mut slot_count = MAX_SLOTS as Int;
        xfer.xfer_int(&mut slot_count)?;
        for slot in &mut self.slots {
            slot.xfer_versioned(xfer, version)?;
        }

        xfer.xfer_u32(&mut self.local_ip)?;
        xfer_map_name(xfer, &mut self.map_name, &self.map_directories)?;
        xfer.xfer_u32(&mut self.map_crc)?;
        xfer.xfer_u32(&mut self.map_size)?;
        xfer.xfer_int(&mut self.map_mask)?;
        xfer.xfer_int(&mut self.seed)?;

        if version >= 3 {
            xfer.xfer_u16(&mut self.superweapon_restriction)?;
            if version == 3 {
                // Version 3 had a bool which is now gone.
                let mut obsolete_bool = false;
                xfer.xfer_bool(&mut obsolete_bool)?;
            }
            self.starting_cash.xfer(xfer)?;
        } else if xfer.mode() == XferMode::Load {
            self.superweapon_restriction = 0;
            self.starting_cash = Money::new(self.default_starting_cash);
        }

        Ok(())
    }
}

impl Snapshot for SkirmishGameInfo {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        SkirmishGameInfo::xfer(self, xfer)
    }
}

/// The `xferMapName` conversion (`Xfer.cpp:175-187`) and the manual
/// `realMapPathToPortableMapPath` calls in `GameStateMap::xfer`
/// (`GameStateMap.cpp:279-315`) share these bytes, so both go through this
/// helper. The field itself stays a real path; only the file form is portable.
fn xfer_map_name(
    xfer: &mut dyn Xfer,
    map_name: &mut AsciiString,
    map_directories: &MapDirectories,
) -> io::Result<()> {
    if xfer.mode() == XferMode::Save {
        let mut portable = map_directories.real_map_path_to_portable_map_path(map_name);
        xfer.xfer_ascii_string(&mut portable)
    } else {
        let mut portable = AsciiString::new();
        xfer.xfer_ascii_string(&mut portable)?;
        *map_name = map_directories.portable_map_path_to_real_map_path(&portable);
        Ok(())
    }
}

/// Read a complete save file into `game_state`.
pub fn read_save_game(data: &[u8], game_state: &mut GameState) -> io::Result<()> {
    let mut xfer = XferLoad::new(Cursor::new(data));
    game_state.xfer_save_data(&mut xfer)
}

/// Write `game_state` to a complete save file.
pub fn write_save_game(game_state: &mut GameState) -> io::Result<Vec<u8>> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    game_state.xfer_save_data(&mut xfer)?;
    Ok(xfer.into_inner().into_inner())
}
