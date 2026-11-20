// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Retail `.rep` playback: load the recorded game's map, run
//! [`start_replay_game`], feed each frame's recorded commands through
//! `RecorderClass::updatePlayback`'s queue and compare every computed
//! `MSG_LOGIC_CRC` with the k-th recorded interval value.
//!
//! The comparison is the milestone gate, so it is deliberately strict: the
//! k-th distinct recorded CRC group (1-based k) is the CRC computed on frame
//! `crc_interval * k` (`reference/ea-GameLogic.cpp:3651-3678`,
//! `reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/
//! Recorder.cpp:981-1016`). The record's own frame field is its delivery
//! frame and is never used as the computation frame.
use crate::headless::LiveFrame;
use crate::headless::{load_game_data, InstallPaths};
use oxide_hour_core::random::Random;
use oxide_hour_data::map_cache::scan_user_maps;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::game_info::{
    parse_ascii_string_to_game_info_with, GameInfo, GameInfoLimits, GameInfoPaths, MAX_SLOTS,
    PLAYERTEMPLATE_OBSERVER,
};
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::ini::XferCrc;
use oxide_hour_formats::replay::{parse_replay, ReplayArgument, ReplayCommand, ReplayFile};
use oxide_hour_formats::vfs::{portable_map_path_to_real_map_path, USER_MAP_DIR};
use oxide_hour_logic::ai_crc::crc_ai_groups_with_debug;
use oxide_hour_logic::ai_player;
use oxide_hour_logic::art::object_crc::crc_object_list;
use oxide_hour_logic::art::{time_and_weather, ArtLibrary};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_list::{CommandList, GameMessage, MessageArgument, ScheduledCommand};
use oxide_hour_logic::dispatch::misc::{self, CrcMismatch};
use oxide_hour_logic::frame::{update_frame, FrameHooks, LogicCrc};
use oxide_hour_logic::game_logic::{place_map_objects, PlacementOptions};
use oxide_hour_logic::logic_crc::{set_crc_debug, take_crc_debug, CrcDebug, ObjectCrcHeader};
use oxide_hour_logic::map_ini::load_map_ini;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::network_start::{place_network_buildings_for_player, NetworkStartSlot};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::player::PlayerList;
use oxide_hour_logic::replay_start::{
    map_cache_start_spots, start_replay_game, start_spot_layout, terrain_start_spots,
    ReplayStartInfo,
};
use oxide_hour_logic::team::player_crc::crc_player_list;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::terrain_logic::TerrainLogic;
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};

/// How to run one replay.
#[derive(Debug, Clone, Default)]
pub struct ReplayOptions {
    /// Stop after this many logic frames; defaults to the last frame the
    /// recording needs (the last expected CRC computation or command).
    pub frames: Option<u32>,
    /// `<root>` for `<root>\Maps`, when the replay uses user maps. The
    /// retail corpus root (`.../GeneralsZH/1.04`) is such a root.
    pub user_data_root: Option<PathBuf>,
    /// Write the community build's CRC debug text for each CRC frame to
    /// this directory as `DebugFrame_%06d.txt`.
    pub crc_dump: Option<PathBuf>,
    /// Write every game-logic random draw to this file in the community
    /// build's `DEBUG_RANDOM_LOGIC` format, including pre-frame-0 setup.
    pub rng_log: Option<PathBuf>,
    /// Keep running past the first CRC mismatch (a viewer wants the whole
    /// game, not only its matching prefix).
    pub continue_on_mismatch: bool,
}

/// Called after every logic frame with the simulation's state; returning
/// `false` ends the run. It only reads: the game is not changed.
pub type FrameObserver<'o> =
    dyn FnMut(&ObjectList, &NewObjectContext<'_>, &WorldHeightMap) -> io::Result<bool> + 'o;

/// Flushes and removes the thread-local random log on every exit path.
struct RngLogGuard;

impl Drop for RngLogGuard {
    fn drop(&mut self) {
        oxide_hour_core::random::take_logic_rng_log();
    }
}

/// One interval's expected-versus-computed comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrcCheck {
    /// The frame the port hashed, `crc_interval * k`.
    pub computed_frame: u32,
    /// The delivery frame the recorded value carries.
    pub recorded_frame: u32,
    pub player: i32,
    pub expected: u32,
    pub actual: u32,
    /// Diagnostic per-section digests, each restarted from zero.
    pub sections: Vec<(&'static str, u32)>,
}

/// The outcome of one playback.
#[derive(Debug)]
pub struct ReplaySummary {
    pub map_name: String,
    pub command_count: usize,
    pub frames_run: u32,
    /// The port's CRC after the load frame's script/terrain pass, before any
    /// recorded command. Diagnostic only: retail's own frame-0 CRC point is
    /// discussed in the driver comment below.
    pub crc_frame_0: Option<u32>,
    /// The port's CRC at frame `crc_interval` (the first compared interval).
    pub crc_frame_100: Option<u32>,
    /// How many interval CRCs were compared.
    pub crc_checks: usize,
    /// The first mismatching interval, if any.
    pub crc_mismatch: Option<CrcCheck>,
    /// The engine `CRCInfo` mismatch, if any.
    pub fifo_mismatch: Option<CrcMismatch>,
    /// Recorded interval groups the run did not reach.
    pub crc_groups_unchecked: usize,
    /// The first frame `update_frame` stopped on, with the error.
    pub stop: Option<(u32, io::Error)>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn message_argument(argument: &ReplayArgument) -> MessageArgument {
    match *argument {
        ReplayArgument::Integer(value) => MessageArgument::Integer(value),
        ReplayArgument::Real(value) => MessageArgument::Real(value),
        ReplayArgument::Boolean(value) => MessageArgument::Boolean(value),
        ReplayArgument::ObjectId(value) => MessageArgument::ObjectId(value as u32),
        ReplayArgument::DrawableId(value) => MessageArgument::DrawableId(value as u32),
        ReplayArgument::TeamId(value) => MessageArgument::TeamId(value),
        ReplayArgument::Location { x, y, z } => MessageArgument::Location([x, y, z]),
        ReplayArgument::Pixel { x, y } => MessageArgument::Pixel([x, y]),
        ReplayArgument::PixelRegion {
            lo_x,
            lo_y,
            hi_x,
            hi_y,
        } => MessageArgument::PixelRegion([lo_x, lo_y, hi_x, hi_y]),
        ReplayArgument::Timestamp(value) => MessageArgument::Timestamp(value),
        ReplayArgument::WideChar(value) => MessageArgument::WideChar(value),
    }
}

fn scheduled_command(command: &ReplayCommand) -> ScheduledCommand {
    let mut message = GameMessage::new(command.message_type, command.player_index);
    message.arguments = command.arguments.iter().map(message_argument).collect();
    ScheduledCommand::new(command.frame, message)
}

/// The inverse of [`scheduled_command`]: the record `RecorderClass::
/// writeToFile` would write for a message dispatched on `command.frame`.
pub fn replay_command(command: &ScheduledCommand) -> ReplayCommand {
    let arguments = command
        .message
        .arguments
        .iter()
        .map(|argument| match *argument {
            MessageArgument::Integer(value) => ReplayArgument::Integer(value),
            MessageArgument::Real(value) => ReplayArgument::Real(value),
            MessageArgument::Boolean(value) => ReplayArgument::Boolean(value),
            MessageArgument::ObjectId(value) => ReplayArgument::ObjectId(value as i32),
            MessageArgument::DrawableId(value) => ReplayArgument::DrawableId(value as i32),
            MessageArgument::TeamId(value) => ReplayArgument::TeamId(value),
            MessageArgument::Location([x, y, z]) => ReplayArgument::Location { x, y, z },
            MessageArgument::Pixel([x, y]) => ReplayArgument::Pixel { x, y },
            MessageArgument::PixelRegion([lo_x, lo_y, hi_x, hi_y]) => ReplayArgument::PixelRegion {
                lo_x,
                lo_y,
                hi_x,
                hi_y,
            },
            MessageArgument::Timestamp(value) => ReplayArgument::Timestamp(value),
            MessageArgument::WideChar(value) => ReplayArgument::WideChar(value),
        })
        .collect();
    ReplayCommand::new(
        command.frame,
        command.message.kind,
        command.message.player,
        arguments,
    )
}

/// One recorded `MSG_LOGIC_CRC` delivery group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RecordedCrc {
    frame: u32,
    player: i32,
    value: u32,
}

/// The distinct recorded interval groups, in delivery order. A group is one
/// or more `MSG_LOGIC_CRC` messages on the same frame (one per peer); the
/// local slot's copy is the one retail compares.
fn recorded_crc_groups(
    commands: &[ReplayCommand],
    local_slot: i32,
    players: &PlayerList,
) -> Vec<RecordedCrc> {
    let local_name = (local_slot >= 0).then(|| format!("player{local_slot}"));
    let mut groups: Vec<RecordedCrc> = Vec::new();
    for command in commands {
        if command.message_type != oxide_hour_logic::command_list::MSG_LOGIC_CRC {
            continue;
        }
        let Some(ReplayArgument::Integer(value)) = command.arguments.first() else {
            continue;
        };
        let is_local = local_name.as_ref().is_none_or(|name| {
            players
                .players
                .get(command.player_index as usize)
                .is_some_and(|player| player.name == name.as_bytes())
        });
        match groups.last_mut() {
            Some(group) if group.frame == command.frame => {
                if is_local {
                    group.player = command.player_index;
                    group.value = *value as u32;
                }
            }
            _ => groups.push(RecordedCrc {
                frame: command.frame,
                player: command.player_index,
                value: *value as u32,
            }),
        }
    }
    groups
}

/// Each CRC section restarted from zero, for the first-mismatch report.
fn section_crcs(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    ai_overrides: &[oxide_hour_data::ai_data::AiData],
    ai_base: &oxide_hour_data::ai_data::AiData,
) -> Vec<(&'static str, u32)> {
    let mut sections = Vec::new();
    let mut crc = XferCrc::new();
    crc_object_list(list, ctx.weapons, &mut crc);
    sections.push(("Objects", crc.crc()));

    let mut crc = XferCrc::new();
    crc.xfer_u32(ctx.random.seed_crc());
    sections.push(("GameLogicRandomSeed", crc.crc()));

    let mut crc = XferCrc::new();
    crc.xfer_ascii_string(b"MARKER:ThePartitionManager");
    list.partition.crc(&mut crc);
    sections.push(("PartitionManager", crc.crc()));

    let mut crc = XferCrc::new();
    crc.xfer_ascii_string(b"MARKER:ThePlayerList");
    crc_player_list(ctx.players, &mut crc);
    sections.push(("PlayerList", crc.crc()));

    let mut crc = XferCrc::new();
    crc.xfer_ascii_string(b"MARKER:TheAI");
    list.pathfinder.crc(&mut crc);
    for data in ai_overrides.iter().rev() {
        oxide_hour_logic::logic_crc::write_taidata(data, &mut crc);
    }
    oxide_hour_logic::logic_crc::write_taidata(ai_base, &mut crc);
    crc_ai_groups_with_debug(&list.ai_groups, &mut crc, None);
    sections.push(("AI", crc.crc()));
    sections
}

/// The header fields `Object::crc` logs, read from the stores the object
/// list itself does not carry. Objects made during the frame (after this
/// snapshot) fall back to empty placeholders in the dump.
pub fn crc_object_headers(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
) -> BTreeMap<u32, ObjectCrcHeader> {
    list.iter_list()
        .map(|object| {
            let template = &ctx.things.templates[object.template];
            let team = &ctx.teams.teams[object.team];
            let player = ctx.teams.prototypes[team.prototype].owner;
            (
                object.id,
                ObjectCrcHeader {
                    template_name: template.name.clone(),
                    player_index: player as i32,
                    team_id: team.id as i32,
                },
            )
        })
        .collect()
}

/// Write one `DebugFrame_%06d.txt` in the community build's
/// `frame:index text` format (`reference/checkouts/community/Core/GameEngine/Source/Common/CRCDebug.cpp:147-203`).
pub fn write_crc_debug_frame(dir: &Path, debug: &CrcDebug) -> io::Result<()> {
    let path = dir.join(format!("DebugFrame_{:06}.txt", debug.frame));
    std::fs::write(path, crc_debug_frame_text(debug))
}

/// The text of one `DebugFrame_%06d.txt` ([`write_crc_debug_frame`]): each
/// line as `frame:index text`, line breaks inside a line made spaces.
pub fn crc_debug_frame_text(debug: &CrcDebug) -> String {
    let mut text = String::new();
    for (index, line) in debug.lines.iter().enumerate() {
        let line: String = line
            .chars()
            .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
            .collect();
        text.push_str(&format!("{}:{:05} {}\n", debug.frame, index, line));
    }
    text
}

/// Save round-trip diagnostics, read from the environment
/// (`tools/save_roundtrip.sh` drives them):
///
/// - `OXIDE_HOUR_REPLAY_RELOAD_AT=F1,F2,...`: before each listed frame
///   runs, the logic is saved and loaded back into the same game, which
///   then runs on. The load clears every object and makes the saved ones
///   again, so state the save misses goes back to its constructor's.
/// - `OXIDE_HOUR_REPLAY_SAVE_AT=F:PATH[,F:PATH...]`: before each frame
///   `F` runs, the logic's snapshot is written to its `PATH`, and the run
///   goes on, so one run can write several checkpoints.
/// - `OXIDE_HOUR_REPLAY_LOAD=PATH`: the snapshot is loaded into the
///   freshly started game before its first frame, so a new process carries
///   on from the saved frame; the recorded commands before it are dropped.
///
/// After a reload or a load, a faithful save gives the same logic CRCs as
/// the run that never saved.
#[derive(Default)]
struct RoundTrip {
    reload_at: Vec<u32>,
    save_at: Vec<(u32, PathBuf)>,
    load: Option<PathBuf>,
}

impl RoundTrip {
    fn from_env() -> io::Result<Self> {
        let mut round_trip = RoundTrip::default();
        if let Ok(list) = oxide_hour_core::env::var("OXIDE_HOUR_REPLAY_RELOAD_AT") {
            for item in list.split(',').filter(|item| !item.is_empty()) {
                round_trip.reload_at.push(
                    item.trim()
                        .parse()
                        .map_err(|_| invalid(format!("OXIDE_HOUR_REPLAY_RELOAD_AT: {item}")))?,
                );
            }
            round_trip.reload_at.sort_unstable();
        }
        if let Ok(list) = oxide_hour_core::env::var("OXIDE_HOUR_REPLAY_SAVE_AT") {
            for spec in list.split(',').filter(|spec| !spec.is_empty()) {
                let (frame, path) = spec.split_once(':').ok_or_else(|| {
                    invalid("OXIDE_HOUR_REPLAY_SAVE_AT is FRAME:PATH[,FRAME:PATH...]")
                })?;
                let frame = frame
                    .trim()
                    .parse()
                    .map_err(|_| invalid(format!("OXIDE_HOUR_REPLAY_SAVE_AT: {frame}")))?;
                round_trip.save_at.push((frame, PathBuf::from(path)));
            }
        }
        round_trip.load = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_LOAD").map(PathBuf::from);
        Ok(round_trip)
    }
}

fn snapshot_of<'s, 'c>(
    list: &'s mut ObjectList,
    ctx: &'s mut NewObjectContext<'c>,
    triggers: &'s [oxide_hour_map::polygon_trigger::PolygonTrigger],
    waypoints: &'s [oxide_hour_map::terrain_logic::Waypoint],
    ai_overrides: &'s [oxide_hour_data::ai_data::AiData],
    ai_base: &'s oxide_hour_data::ai_data::AiData,
    kaiju: &'c oxide_hour_logic::kaiju::KaijuCell<'c>,
) -> crate::logic_snapshot::LogicSnapshot<'s, 'c> {
    crate::logic_snapshot::LogicSnapshot {
        list,
        ctx,
        triggers,
        waypoints,
        ai_overrides,
        ai_base: Some(ai_base),
        kaiju: Some(kaiju),
    }
}

/// The frame interval [`LogicCrc`] computes on: the replay's own interval,
/// or 1 for the `OXIDE_HOUR_REPLAY_CRC_EVERY_FRAME` diagnostic. A
/// `stride` (`OXIDE_HOUR_REPLAY_CRC_STRIDE`) samples more often than the
/// interval without leaving its frames: the CRC is computed every
/// `gcd(interval, stride)` frames, so the recorded checks still find
/// theirs (a stride of 25 on a `C=100` replay computes every 25 frames).
fn logic_crc_interval(interval: u32, every_frame: bool, stride: Option<u32>) -> u32 {
    if every_frame {
        return 1;
    }
    match stride {
        Some(stride) if stride > 0 && interval > 0 => gcd(interval, stride),
        Some(stride) if stride > 0 => stride,
        _ => interval,
    }
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Load and start one retail replay, run its frames and CRC-check every
/// recorded interval. `options.user_data_root` enables `<root>\Maps` user
/// maps and the matching `MapCache` scan.
pub fn run_replay(
    paths: &InstallPaths,
    replay_path: &Path,
    options: &ReplayOptions,
) -> io::Result<ReplaySummary> {
    run_replay_observed(paths, replay_path, options, &mut |_, _, _| Ok(true))
}

/// [`run_replay`], showing `on_frame` the state after each frame.
pub fn run_replay_observed(
    paths: &InstallPaths,
    replay_path: &Path,
    options: &ReplayOptions,
    on_frame: &mut FrameObserver<'_>,
) -> io::Result<ReplaySummary> {
    let bytes = std::fs::read(replay_path)?;
    // `run_replay_file` applies `readReplayHeader`'s check once the data
    // gives the stores' sizes.
    let replay = parse_replay(&bytes)?;
    run_replay_file(paths, &replay, options, on_frame, None)
}

/// A live seat in a replay run: before each frame `hook` sees the game as
/// [`crate::headless::run_skirmish`]'s callback does, with `human` and
/// `computer` the players of `human_slot` and `computer_slot`. Messages it
/// appends to `commands` are queued for that frame exactly as recorded
/// commands are (`RecorderClass::updatePlayback`), and kept in `recorded`
/// so they can be written to a `.rep`. The hook returning `false` ends the
/// run.
pub struct LiveSeat<'h> {
    pub human_slot: usize,
    pub computer_slot: usize,
    pub hook: &'h mut dyn FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
    pub recorded: Vec<ScheduledCommand>,
}

/// `TheMultiplayerSettings->getNumColors()` and
/// `ThePlayerTemplateStore->getPlayerTemplateCount()` of the loaded data,
/// the sizes `ParseAsciiStringToGameInfo` checks a slot against.
pub fn game_info_limits(data: &oxide_hour_data::GameData) -> GameInfoLimits {
    GameInfoLimits {
        num_colors: data.multiplayer.colors.len() as i32,
        player_template_count: data.player_templates.templates.len() as i32,
    }
}

/// [`run_replay_observed`] over an already parsed replay, with an optional
/// live seat adding commands as the game runs.
pub fn run_replay_file(
    paths: &InstallPaths,
    replay: &ReplayFile,
    options: &ReplayOptions,
    on_frame: &mut FrameObserver<'_>,
    mut live: Option<&mut LiveSeat<'_>>,
) -> io::Result<ReplaySummary> {
    // The sink covers the whole run, including `startNewGame`'s pre-frame-0
    // draws. Retail's `getFrame()` is 0 until the first update.
    let _rng_log_guard = if let Some(path) = &options.rng_log {
        let file = std::fs::File::create(path)?;
        oxide_hour_core::random::install_logic_rng_log(file);
        oxide_hour_core::random::set_logic_rng_frame(0);
        Some(RngLogGuard)
    } else {
        None
    };
    let mut fs = paths.open_file_system()?;
    if let Some(root) = &options.user_data_root {
        fs.set_user_data_root(root.clone());
    }
    let mut data = load_game_data(&mut fs)?;
    // `ParseAsciiStringToGameInfo` checks the slots against the loaded
    // stores, so a mod's extra player templates parse (the header's own
    // parse has the stock sizes).
    let mut game_info: GameInfo = parse_ascii_string_to_game_info_with(
        &replay.header.game_options,
        game_info_limits(&data),
        &GameInfoPaths::default(),
    )
    .or_else(|| replay.header.game_info.clone())
    .ok_or_else(|| invalid("the replay header has no parsed GameInfo"))?;
    if let Some(path) = oxide_hour_core::env::var_os("OXIDE_HOUR_NAME_KEY_LOG") {
        data.name_keys
            .write_key_sequence(&mut std::fs::File::create(path)?)?;
    }

    // `TheMapCache` is filled from `Maps\MapCache.ini`; stock replays rely on
    // its `numPlayers` and `Player_<n>_Start` entries
    // (`reference/ea-GameLogic.cpp:815-851`).
    let mut map_cache_bytes = Vec::new();
    if fs
        .copy(b"Maps\\MapCache.ini", &mut map_cache_bytes)?
        .is_some()
    {
        data.load_ini(&map_cache_bytes, LoadType::Overwrite, None)
            .map_err(|error| invalid(format!("Maps\\MapCache.ini: {error:?}")))?;
    }
    if let Some(root) = &options.user_data_root {
        scan_user_maps(root, &mut data.map_cache)?;
    }

    // `GameInfo`'s `getMap` already went through
    // `portableMapPathToRealMapPath`; applying it again is idempotent and
    // yields the same key retail's `MapCache` uses.
    let real_map = portable_map_path_to_real_map_path(&game_info.map, USER_MAP_DIR)
        .ok_or_else(|| invalid("the replay's map is a save-game path"))?;
    let map_name = String::from_utf8_lossy(&real_map).into_owned();

    // `GameLogic::loadMapINI` runs before the map is loaded.
    load_map_ini(&mut fs, &mut data, &real_map)
        .map_err(|error| invalid(format!("{map_name}: {error}")))?;

    let mut stored_map = Vec::new();
    if fs.copy(&real_map, &mut stored_map)?.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the replay map {map_name} was not found in the installation or user data"),
        ));
    }
    // Archive entries are REFPacked; a loose map is returned unchanged.
    let map_bytes = read_chunk_file(stored_map)?;

    let mut standard_scripts = Vec::new();
    let standard_scripts = fs
        .copy(b"Data\\Scripts\\SkirmishScripts.scb", &mut standard_scripts)?
        .map(|_| standard_scripts);
    let mut multiplayer_scripts = Vec::new();
    let multiplayer_scripts = fs
        .copy(
            b"Data\\Scripts\\MultiplayerScripts.scb",
            &mut multiplayer_scripts,
        )?
        .map(|_| multiplayer_scripts);

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&map_bytes)
        .map_err(|error| invalid(format!("{map_name}: {error}")))?;
    let mut logic = TerrainLogic::load_map(&mut map, &map_bytes, None)?;
    // The global name-key generator continues with every name the map
    // registered, exactly as retail's `TheNameKeyGenerator` does.
    data.name_keys = std::mem::take(&mut map.name_keys);

    // `MapMetaData::m_numPlayers`; a map outside the cache falls back to
    // retail's default of eight (`reference/ea-GameLogic.cpp:815`).
    let (num_players, spots) = match data.map_cache.get(&real_map) {
        Some(meta) => (meta.num_players, map_cache_start_spots(&meta.waypoints)),
        None => (8, terrain_start_spots(&logic.waypoints)),
    };
    let layout = start_spot_layout(num_players, &spots);
    crate::headless::check_seats(&game_info, num_players, &map_name)?;

    let mut players = PlayerList::new(&mut data.name_keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(game_info.seed as u32);
    let recorded_local = (players.local_slot_num >= 0)
        .then_some(players.local_slot_num as usize)
        .filter(|&player| player < players.player_count);
    let scripts = {
        let info = ReplayStartInfo {
            game_info: &mut game_info,
            layout: &layout,
            local_slot: replay.header.local_player_index,
            standard_scripts: standard_scripts.as_deref(),
            multiplayer_scripts: multiplayer_scripts.as_deref(),
            difficulty: replay.header.difficulty,
            templates: &map.script_templates,
            waypoints: &logic.waypoints,
        };
        start_replay_game(
            &mut players,
            &mut teams,
            &mut map.sides,
            &mut data,
            info,
            &mut random,
        )?
    };

    // Retail switches to `ReplayObserver` only at the very end of
    // `startNewGame` (`reference/ea-GameLogic.cpp:2247-2254`). Keep the
    // recorded local player while the map objects, network starts, initial
    // partition update and `PlayerList::newMap` run, so scripts that read
    // `<Local Player>` see what retail saw.
    let observer_key = data.name_keys.name_to_key(b"ReplayObserver");
    let observer = players
        .find_player_with_name_key(observer_key)
        .ok_or_else(|| invalid("the replay observer player is missing"))?;
    if let Some(player) = recorded_local {
        players.local = player;
    }

    // The client's height map, terrain and art, as the skirmish gate sets
    // them up.
    let height_map = WorldHeightMap::load(&map_bytes, 1)?;
    let mut weather = data.global_data.weather;
    if let Some(w) = map.world_info.as_ref().and_then(|w| w.weather) {
        weather = w as usize;
    }
    let mut time_of_day = data.global_data.time_of_day;
    if let Some(lighting) = &height_map.lighting {
        time_of_day = lighting.time_of_day as usize;
    }
    logic.new_map(&height_map);
    let art = std::cell::RefCell::new(ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    }));
    art.borrow_mut().standard_public_bones = data.global_data.standard_public_bones.clone();
    art.borrow_mut().time_and_weather = time_and_weather(
        time_of_day,
        weather,
        data.global_data.force_models_to_follow_time_of_day,
        data.global_data.force_models_to_follow_weather,
    );
    let mut terrain = Terrain::new(
        &height_map,
        &map.polygon_triggers.triggers,
        logic.water_grid_enabled,
    );
    terrain.enable_water_grid(&data.global_data, map_name.as_bytes());
    terrain.load_bridges(&map.objects, &data.roads, &mut art.borrow_mut())?;
    terrain.terrain_types = Some(&data.terrain);
    terrain.waypoints = &logic.waypoints;

    let mut list = ObjectList::default();
    list.group_move_click_to_gather_factor = data.global_data.group_move_click_to_gather_factor;
    list.sell_percentage = data.global_data.sell_percentage;
    list.superweapon_restriction = game_info.superweapon_restriction;
    list.max_beacons_per_player = data.multiplayer.max_beacons_per_player;
    list.partition.init(&data.global_data, Some(&terrain));
    // `startNewGame` reveals the map permanently for `ReplayObserver` after
    // the pathfinder's new map and before the map objects load
    // (`reference/ea-GameLogic.cpp:1727-1728`). `refreshShroudForLocalPlayer`
    // is only a drawing refresh (`reference/ea-PartitionManager.cpp:3030-3046`);
    // it does not reveal cells for logic or for the CRC.
    list.partition.reveal_map_for_player_permanently(observer);
    // `GameLogic::startNewGame`'s slot loop (`reference/ea-GameLogic.cpp:1731-1756`):
    // an occupied observer slot is revealed permanently; with shroud off in
    // multiplayer, every other player gets a one-time reveal that leaves the
    // map fogged rather than shrouded.
    for index in 0..MAX_SLOTS {
        let slot = &game_info.slots[index];
        if !slot.is_occupied() {
            continue;
        }
        let name = format!("player{index}");
        let key = data.name_keys.name_to_key(name.as_bytes());
        let Some(player) = players.find_player_with_name_key(key) else {
            continue;
        };
        if slot.player_template == PLAYERTEMPLATE_OBSERVER {
            list.partition.reveal_map_for_player_permanently(player);
        } else if !data.multiplayer.shroud_in_multiplayer {
            list.partition.reveal_map_for_player(player);
        }
    }
    list.scripts = Some(scripts);
    oxide_hour_logic::script_engine::set_logical_audio(&mut list, &data.audio);
    crate::audio_length::set_audio_lengths(&mut list, paths, &data.audio);

    // The secret unit's stores, if a summon asks for them
    // (`oxide_hour_logic::kaiju`); made before the context, which borrows
    // them from then on.
    let kaiju_cell = oxide_hour_logic::kaiju::KaijuCell::new(&data.damage_fxs);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut data.name_keys,
        random: &mut random,
        enable_repulsors: data
            .ai_data_overrides
            .last()
            .unwrap_or(&data.ai_data)
            .enable_repulsors,
        frame: 0,
        base_regen_health_percent_per_second: data.global_data.base_regen_health_percent_per_second,
        force_idle_frames: data
            .ai_data_overrides
            .last()
            .unwrap_or(&data.ai_data)
            .force_idle_frames_count,
        base_value_per_supply_box: data.global_data.base_value_per_supply_box,
        max_tunnel_capacity: data.global_data.max_tunnel_capacity,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: data.ai_data_overrides.last().unwrap_or(&data.ai_data),
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: Some(&art),
    };

    // `TheRecorder->isMultiplayer()` forces trees on and fluff to props in
    // every recorded game (`reference/ea-GameLogic.cpp:1770-1778`).
    let is_multiplayer = game_info.slots.iter().any(|slot| slot.is_occupied());
    let placement = PlacementOptions {
        use_trees: is_multiplayer || data.global_data.use_trees,
        force_fluff_to_prop: is_multiplayer,
    };
    let placed = place_map_objects(&mut map.objects, &mut list, &mut ctx, placement)?;
    crate::client_map::record(&placed);

    // `startNewGame`'s initial network buildings for every occupied slot,
    // except an observer template (`reference/ea-GameLogic.cpp:1935-2010`).
    for index in 0..MAX_SLOTS {
        let slot = &game_info.slots[index];
        if !slot.is_occupied() || slot.player_template == PLAYERTEMPLATE_OBSERVER {
            continue;
        }
        let name = format!("player{index}");
        let key = ctx.name_keys.name_to_key(name.as_bytes());
        let player = ctx
            .players
            .find_player_with_name_key(key)
            .ok_or_else(|| invalid(format!("the replay has no {name} player")))?;
        if let Some(start) = NetworkStartSlot::from_player(&ctx, index, player) {
            place_network_buildings_for_player(&mut list, &mut ctx, &logic.waypoints, start)?;
        }
    }

    partition::update(&mut list, &mut ctx)?;
    ai_player::new_map(&mut list, &mut ctx)?;
    ctx.players.local = observer;
    // `TheRecorder->isMultiplayer()` block of `GameLogic::startNewGame`
    // (`reference/ea-GameLogic.cpp:2289-2305`): select each active player's
    // first command center, consuming one temporary AIGroup id per player.
    if is_multiplayer {
        oxide_hour_logic::dispatch::selection::select_command_centers_at_start(&mut list, &ctx)?;
    }
    let live_players = match live.as_deref() {
        Some(seat) => {
            let mut player_of = |slot: usize| {
                let key = ctx
                    .name_keys
                    .name_to_key(format!("player{slot}").as_bytes());
                ctx.players
                    .find_player_with_name_key(key)
                    .ok_or_else(|| invalid(format!("the replay has no player{slot}")))
            };
            Some((player_of(seat.human_slot)?, player_of(seat.computer_slot)?))
        }
        None => None,
    };

    let interval = game_info.crc_interval.max(1) as u32;
    let groups = recorded_crc_groups(
        &replay.commands,
        replay.header.local_player_index,
        ctx.players,
    );
    let last_command_frame = replay.commands.last().map_or(0, |command| command.frame);
    let last_expected_frame = interval * groups.len() as u32;
    let frames = options.frames.unwrap_or_else(|| {
        last_command_frame
            .max(last_expected_frame)
            .saturating_add(1)
    });

    if let Some(path) = oxide_hour_core::env::var_os("OXIDE_HOUR_NAME_KEY_LOG_FINAL") {
        ctx.name_keys
            .write_key_sequence(&mut std::fs::File::create(path)?)?;
    }

    misc::reset_crc_info(replay.header.local_player_index);
    let mut command_list = CommandList::default();
    let mut scheduled: VecDeque<ScheduledCommand> =
        replay.commands.iter().map(scheduled_command).collect();
    let round_trip = RoundTrip::from_env()?;
    // `OXIDE_HOUR_REPLAY_LOAD`: carry on from a saved frame in this fresh
    // game. What ran before it is the save's, so its commands and CRC
    // intervals are skipped.
    let mut loaded_frame = 0u32;
    if let Some(path) = &round_trip.load {
        let bytes = std::fs::read(path)?;
        let mut campaign = crate::save_game::CampaignBlock::default();
        oxide_hour_logic::kaiju::prepare_snapshot(Some(&kaiju_cell), &mut ctx, &bytes)?;
        let report = oxide_hour_logic::snapshot::load(
            &mut oxide_hour_logic::snapshot::GameState {
                list: &mut list,
                ctx: &mut ctx,
                triggers: &map.polygon_triggers.triggers,
                waypoints: &logic.waypoints,
                campaign: &mut campaign,
                rank_points_to_add: 0,
            },
            &bytes,
        )?;
        if !report.missing.is_empty() {
            let names: Vec<String> = report
                .missing
                .iter()
                .map(|name| String::from_utf8_lossy(name).into_owned())
                .collect();
            eprintln!(
                "load: {} module classes loaded without their state: {}",
                report.missing.len(),
                names.join(" ")
            );
        }
        loaded_frame = ctx.frame;
        eprintln!("load: carrying on from frame {loaded_frame}");
        scheduled.retain(|command| command.frame >= loaded_frame);
    }
    // Diagnostic: compute the full CRC (and its per-frame object debug
    // lines) on every frame, as a replay whose GameInfo `C=` is 1 makes the
    // retail build do. The recorded CRC groups are still compared on the
    // replay's own interval.
    let every_frame = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CRC_EVERY_FRAME").is_some();
    // Diagnostic: with `OXIDE_HOUR_REPLAY_DUMP_FROM=N` the every-frame CRC
    // and the `--crc-dump` files start at frame N, so a window deep in a
    // long replay costs neither the time nor the disk of the frames before.
    let dump_from: u32 = oxide_hour_core::env::var("OXIDE_HOUR_REPLAY_DUMP_FROM")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    // Diagnostic: print each logic CRC as it is computed ("crc N VALUE" on
    // stderr), to compare with the oracle log's "Appended Playback CRC" lines.
    let print_crcs = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_PRINT_CRCS").is_some();
    // Diagnostic: the wall time of each logic frame ("ft N MICROSECONDS"
    // on stderr), to find the frames a busy game spends over its 33 ms.
    let frame_times = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_FRAME_TIMES").is_some();
    if oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_PRINT_COMMANDS").is_some() {
        // A development aid: every recorded command, in file order.
        for command in &replay.commands {
            eprintln!(
                "command {} player {} type {} {:?}",
                command.frame, command.player_index, command.message_type, command.arguments
            );
        }
    }
    let mut printed = 0usize;
    // Diagnostic: with `OXIDE_HOUR_REPLAY_CRC_STRIDE=N` the full CRC is also
    // sampled between the replay's own CRC frames (see
    // [`logic_crc_interval`]): a crafted-replay sweep needs the first
    // divergence only to within N frames, at a fraction of the cost of
    // every frame. The every-frame diagnostic overrides it.
    let stride: Option<u32> = oxide_hour_core::env::var("OXIDE_HOUR_REPLAY_CRC_STRIDE")
        .ok()
        .and_then(|value| value.parse().ok());
    let mut crc_hook = LogicCrc::new(logic_crc_interval(
        interval,
        every_frame && dump_from == 0,
        stride,
    ));
    if let Some(dir) = &options.crc_dump {
        std::fs::create_dir_all(dir)?;
    }

    let mut summary = ReplaySummary {
        map_name: map_name.clone(),
        command_count: replay.commands.len(),
        frames_run: 0,
        crc_frame_0: None,
        crc_frame_100: None,
        crc_checks: 0,
        crc_mismatch: None,
        fifo_mismatch: None,
        crc_groups_unchecked: groups.len(),
        stop: None,
    };
    let mut next_group = groups
        .iter()
        .enumerate()
        .take_while(|(index, _)| interval * (*index as u32 + 1) < loaded_frame)
        .count();
    let mut frozen_attempts = 0u32;

    for _ in loaded_frame.min(frames)..frames {
        oxide_hour_core::random::set_logic_rng_frame(ctx.frame);
        for (frame, path) in &round_trip.save_at {
            if ctx.frame == *frame {
                let bytes = snapshot_of(
                    &mut list,
                    &mut ctx,
                    &map.polygon_triggers.triggers,
                    &logic.waypoints,
                    &data.ai_data_overrides,
                    &data.ai_data,
                    &kaiju_cell,
                )
                .capture(*frame);
                if bytes.is_empty() {
                    return Err(invalid(format!("the save of frame {frame} failed")));
                }
                std::fs::write(path, bytes)?;
                eprintln!("save: frame {frame} written to {}", path.display());
            }
        }
        if round_trip.reload_at.binary_search(&ctx.frame).is_ok() {
            let frame = ctx.frame;
            let mut snapshot = snapshot_of(
                &mut list,
                &mut ctx,
                &map.polygon_triggers.triggers,
                &logic.waypoints,
                &data.ai_data_overrides,
                &data.ai_data,
                &kaiju_cell,
            );
            let bytes = snapshot.capture(frame);
            if bytes.is_empty() {
                return Err(invalid(format!("the save of frame {frame} failed")));
            }
            snapshot.restore(frame, &bytes)?;
            eprintln!("reload: frame {frame} ({} bytes)", bytes.len());
        }
        if let (Some(seat), Some((human, computer))) = (live.as_deref_mut(), live_players) {
            let mut fresh = CommandList::default();
            let go_on = {
                let mut frame = LiveFrame {
                    list: &mut list,
                    ctx: &mut ctx,
                    height_map: &height_map,
                    commands: &mut fresh,
                    human,
                    computer,
                    map_name: map_name.as_bytes(),
                    map_file: &map_bytes,
                    triggers: &map.polygon_triggers.triggers,
                    waypoints: &logic.waypoints,
                    kaiju: Some(&kaiju_cell),
                };
                (seat.hook)(&mut frame)?
            };
            if !go_on {
                break;
            }
            // Playback queues a frame's records in file order ahead of
            // every later frame's.
            let at = scheduled
                .iter()
                .position(|command| command.frame > ctx.frame)
                .unwrap_or(scheduled.len());
            for (offset, message) in fresh.iter().enumerate() {
                let command = ScheduledCommand::new(ctx.frame, message.clone());
                scheduled.insert(at + offset, command.clone());
                seat.recorded.push(command);
            }
        }
        // Frame 0's CRC is computed so it can be reported, then discarded:
        // retail's `startNewGame` runs inside frame 0 after that frame's CRC
        // point has passed with no game (the first interval the recorder
        // writes is the one computed on `interval`). The retail trace has no
        // CRC lines on frame 0, so the dump starts at the first update.
        //
        // The community build's `CRCDEBUG_LOG` lines are written on every
        // frame, not only on CRC frames (`DebugFrame_*.txt` exists for each
        // frame that logged anything), so the sink stays installed for the
        // whole run and only empty frames are skipped below.
        if every_frame && ctx.frame >= dump_from {
            crc_hook.interval = 1;
        }
        let dump_frame = options.crc_dump.is_some() && ctx.frame != 0 && ctx.frame >= dump_from;
        if dump_frame {
            let mut debug = CrcDebug::new(ctx.frame);
            debug.object_headers = crc_object_headers(&list, &ctx);
            debug.partition_cells = true;
            set_crc_debug(Some(debug));
        }
        // The secret unit's content, before the frame whose commands
        // first summon it.
        oxide_hour_logic::kaiju::before_frame(
            &kaiju_cell,
            &mut list,
            &mut ctx,
            &command_list,
            Some(&scheduled),
        );
        let crc = Some(&mut crc_hook);
        let mut hooks = FrameHooks {
            commands: Some(&mut command_list),
            scheduled: Some(&mut scheduled),
            crc,
            ai_overrides: &data.ai_data_overrides,
            ai_base: Some(&data.ai_data),
        };
        let started = frame_times.then(std::time::Instant::now);
        let result = update_frame(&mut list, &mut ctx, Some(&mut hooks));
        if let Some(started) = started {
            eprintln!("ft {} {}", ctx.frame, started.elapsed().as_micros());
        }
        if dump_frame {
            if let Some(debug) = take_crc_debug() {
                if !debug.lines.is_empty() {
                    if let Some(dir) = &options.crc_dump {
                        write_crc_debug_frame(dir, &debug)?;
                    }
                }
            }
        }
        summary.frames_run += 1;
        if let Err(error) = result {
            summary.stop = Some((ctx.frame, error));
            break;
        }
        if list.scripts.as_ref().is_some_and(|e| e.freeze_by_script) {
            frozen_attempts += 1;
            if frozen_attempts > 10_000 {
                summary.stop = Some((
                    ctx.frame,
                    io::Error::new(
                        io::ErrorKind::Unsupported,
                        "script time stayed frozen for 10000 updates",
                    ),
                ));
                break;
            }
        }

        if summary.crc_frame_0.is_none() && ctx.frame == 1 {
            summary.crc_frame_0 = misc::crc_history()
                .iter()
                .find(|(frame, _)| *frame == 0)
                .map(|(_, value)| *value);
            command_list.reset();
            misc::reset_crc_info(replay.header.local_player_index);
        }

        let history = misc::crc_history();
        if print_crcs {
            for (frame, value) in history.iter().skip(printed) {
                eprintln!("crc {frame} {value:08X}");
            }
            printed = history.len();
        }
        summary.crc_frame_100 = summary.crc_frame_100.or_else(|| {
            history
                .iter()
                .find(|(frame, _)| *frame == interval)
                .map(|(_, value)| *value)
        });
        while next_group < groups.len() {
            let frame = interval * (next_group as u32 + 1);
            let Some(&(_, actual)) = history.iter().find(|(at, _)| *at == frame) else {
                break;
            };
            let expected = groups[next_group];
            summary.crc_checks += 1;
            if actual != expected.value {
                summary.crc_mismatch = Some(CrcCheck {
                    computed_frame: frame,
                    recorded_frame: expected.frame,
                    player: expected.player,
                    expected: expected.value,
                    actual,
                    sections: section_crcs(&list, &ctx, &data.ai_data_overrides, &data.ai_data),
                });
                break;
            }
            next_group += 1;
            summary.crc_groups_unchecked = groups.len() - next_group;
        }
        // A mismatch normally ends the run at the first bad interval. The
        // opt-in environment variable keeps going so a later frame's
        // per-object dumps can be compared while debugging.
        if summary.crc_mismatch.is_some()
            && !options.continue_on_mismatch
            && oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CONTINUE_ON_CRC_MISMATCH").is_none()
        {
            break;
        }
        if !on_frame(&list, &ctx, &height_map)? {
            break;
        }
    }
    summary.fifo_mismatch = misc::crc_mismatch();
    Ok(summary)
}

/// The `MapCache` key a replay map resolves to, for callers that want to
/// check metadata before running. Kept public so the CLI can report it.
/// `ParseAsciiStringToGameInfo` of a replay's options with the loaded
/// `MultiplayerColor` and `PlayerTemplate` store sizes, as retail parses it.
pub fn replay_game_info(options: &[u8], data: &oxide_hour_data::GameData) -> Option<GameInfo> {
    let limits = oxide_hour_formats::game_info::GameInfoLimits {
        num_colors: data.multiplayer.colors.len() as i32,
        player_template_count: data.player_templates.templates.len() as i32,
    };
    oxide_hour_formats::game_info::parse_ascii_string_to_game_info_with(
        options,
        limits,
        &oxide_hour_formats::game_info::GameInfoPaths::default(),
    )
}

pub fn replay_map_key(game_info: &GameInfo) -> Option<Vec<u8>> {
    portable_map_path_to_real_map_path(&game_info.map, USER_MAP_DIR)
}

/// The `Player_<n>_Start` layout of one cache entry, exposed for tests.
pub fn layout_for_meta(
    meta: &oxide_hour_data::map_cache::MapMetaData,
) -> BTreeMap<Vec<u8>, [f32; 2]> {
    map_cache_start_spots(&meta.waypoints)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stock data gives the sizes the header's own parse assumes, so a
    /// stock replay parses the same either way; ShockWave's seventeen
    /// player templates let its Salvage general's slot (16) parse.
    #[test]
    fn game_info_limits_are_the_loaded_store_sizes() {
        let Ok(paths) = InstallPaths::from_env() else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL");
            return;
        };
        let stock = paths
            .clone()
            .with_profile(oxide_hour_formats::vfs::GameProfile::Stock);
        let mut fs = stock.open_file_system().expect("the game");
        let data = load_game_data(&mut fs).expect("the game data");
        assert_eq!(game_info_limits(&data), GameInfoLimits::default());
        let Some(shockwave) =
            oxide_hour_core::env::var_os("OXIDE_HOUR_SHOCKWAVE").filter(|v| !v.is_empty())
        else {
            return;
        };
        let shockwave = paths.with_profile(oxide_hour_formats::vfs::GameProfile::detect(
            std::path::PathBuf::from(shockwave),
        ));
        let mut fs = shockwave.open_file_system().expect("ShockWave");
        let data = load_game_data(&mut fs).expect("ShockWave's data");
        let limits = game_info_limits(&data);
        assert_eq!(limits.player_template_count, 17);
        let options = b"US=1;M=03maps\\death valley [shw];MC=E2D82AC;MS=638486;SD=1;C=100;SR=0;\
SC=10000;O=N;S=HBot,1A000001,8088,TT,0,8,0,-1,1:CH,1,16,1,-1:X:X:X:X:X:X:;";
        assert!(oxide_hour_formats::game_info::parse_ascii_string_to_game_info(options).is_none());
        assert!(
            parse_ascii_string_to_game_info_with(options, limits, &GameInfoPaths::default())
                .is_some()
        );
    }

    #[test]
    fn the_every_frame_diagnostic_uses_a_one_frame_crc_interval() {
        assert_eq!(logic_crc_interval(100, false, None), 100);
        assert_eq!(logic_crc_interval(100, true, None), 1);
        assert_eq!(logic_crc_interval(100, true, Some(25)), 1);
    }

    #[test]
    fn a_crc_stride_keeps_the_replay_interval_frames() {
        assert_eq!(logic_crc_interval(100, false, Some(25)), 25);
        assert_eq!(logic_crc_interval(100, false, Some(30)), 10);
        assert_eq!(logic_crc_interval(100, false, Some(0)), 100);
        assert_eq!(logic_crc_interval(0, false, Some(25)), 25);
    }

    #[test]
    fn crc_debug_frame_uses_the_community_line_prefix() {
        let mut debug = CrcDebug::new(7);
        debug.log("first".to_string());
        debug.log("second\nline".to_string());
        let dir = std::env::temp_dir().join(format!(
            "oxide-hour-crc-dump-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).expect("create the dump directory");
        write_crc_debug_frame(&dir, &debug).expect("write the frame");
        let text =
            std::fs::read_to_string(dir.join("DebugFrame_000007.txt")).expect("read the frame");
        assert_eq!(text, "7:00000 first\n7:00001 second line\n");
        std::fs::remove_dir_all(&dir).expect("remove the dump directory");
    }

    /// Opt-in corpus run: `OXIDE_HOUR_INSTALL` (and the corpus checkout)
    /// must exist, otherwise this is a skip. The first target is the small
    /// Kana 2v2 replay.
    #[test]
    fn retail_kana_replay_crcs_match() {
        let Some(install) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
            eprintln!("skipped: OXIDE_HOUR_INSTALL is not set");
            return;
        };
        let root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(concat!(
                    "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/",
                    "GeneralsReplays-src/GeneralsZH/1.04"
                ))
            });
        let replay = root
            .join("Replays")
            .join("11-25-57_2v2_Kana_HardAI_Erbolat_Hulk.rep");
        if !replay.is_file() {
            eprintln!("skipped: the replay corpus is not present");
            return;
        }
        let paths = InstallPaths::new(PathBuf::from(install), None);
        let summary = run_replay(
            &paths,
            &replay,
            &ReplayOptions {
                frames: None,
                user_data_root: Some(root),
                crc_dump: None,
                rng_log: None,
                continue_on_mismatch: false,
            },
        )
        .expect("run the Kana replay");
        if let Some((frame, error)) = &summary.stop {
            panic!(
                "replay stopped on frame {frame}: {error:?}; crc checks {} of {}",
                summary.crc_checks,
                summary.crc_checks + summary.crc_groups_unchecked
            );
        }
        assert!(
            summary.crc_mismatch.is_none(),
            "first CRC mismatch: {:?}",
            summary.crc_mismatch
        );
        assert_eq!(summary.crc_groups_unchecked, 0, "not every CRC was checked");
    }
}
